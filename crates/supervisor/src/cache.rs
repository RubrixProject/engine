//! Machine code of games that ran here before. Only this computer writes it.
//!
//! This only stores files. Whether one may be used is decided in the game process, by the crate
//! `runtime`, which knows what the code depends on.

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
    time::SystemTime,
};

/// The oldest files go when all together are larger than this.
const ROOM: u64 = 512 << 20;

pub struct Cache(PathBuf);

impl Cache {
    pub fn new(folder: &Path) -> io::Result<Cache> {
        fs::create_dir_all(folder)?;
        Ok(Cache(folder.into()))
    }
    fn path(&self, module: &blake3::Hash, development: bool) -> PathBuf {
        self.0.join(format!("{module}{}.code", if development { "-development" } else { "" }))
    }
    pub fn get(&self, module: &blake3::Hash, development: bool) -> Option<Vec<u8>> {
        fs::read(self.path(module, development)).ok()
    }
    pub fn put(&self, module: &blake3::Hash, development: bool, code: &[u8]) -> io::Result<()> {
        let path = self.path(module, development);
        // Others may use this folder right now, so only a complete file gets the name.
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let part = path.with_extension(format!("{}-{}.part", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let done = fs::write(&part, code).and_then(|()| fs::rename(&part, &path));
        if done.is_err() {
            let _ = fs::remove_file(&part);
        }
        self.make_room(ROOM);
        done
    }
    /// Remembers that something happened. `true` if it was not known yet.
    pub fn first_time(&self, what: &blake3::Hash) -> bool {
        let made = fs::File::create_new(self.0.join(format!("{what}.done")));
        !made.is_err_and(|e| e.kind() == io::ErrorKind::AlreadyExists)
    }
    fn make_room(&self, room: u64) {
        let Ok(entries) = fs::read_dir(&self.0) else { return };
        let mut files: Vec<(SystemTime, u64, PathBuf)> = entries
            .flatten()
            .filter_map(|e| {
                let about = e.metadata().ok()?;
                Some((about.modified().ok()?, about.len(), e.path()))
            })
            .collect();
        files.sort();
        let mut used = 0;
        for (_, bytes, path) in files.iter().rev() {
            used += bytes;
            if used > room {
                let _ = fs::remove_file(path);
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn everything_happens_for_the_first_time_only_once() {
        let folder = std::env::temp_dir().join(format!("game-cache-first-{}", std::process::id()));
        let cache = Cache::new(&folder).unwrap();
        let [one, other] = [blake3::hash(b"one"), blake3::hash(b"other")];
        assert_eq!([&one, &other, &one, &other].map(|what| cache.first_time(what)), [true, true, false, false]);
        assert!(!Cache::new(&folder).unwrap().first_time(&one), "it is still known after a new start");
        fs::remove_dir_all(&folder).unwrap();
        assert!(cache.first_time(&one), "without a folder nothing can be known");
    }

    #[test]
    fn old_files_make_room_for_new_ones() {
        let folder = std::env::temp_dir().join(format!("game-cache-test-{}", std::process::id()));
        let cache = Cache::new(&folder).unwrap();
        let hashes: Vec<_> = (0u8..5).map(|n| blake3::hash(&[n])).collect();
        for (age, hash) in hashes.iter().enumerate() {
            cache.put(hash, false, &[1; 1000]).unwrap();
            let time = SystemTime::now() - std::time::Duration::from_secs(100 - age as u64);
            fs::File::options().write(true).open(cache.path(hash, false)).unwrap().set_modified(time).unwrap();
        }
        cache.make_room(2500);
        let left: Vec<bool> = hashes.iter().map(|h| cache.get(h, false).is_some()).collect();
        assert_eq!(left, [false, false, false, true, true]);
        assert!(cache.get(&hashes[4], true).is_none(), "development code is something else");
        fs::remove_dir_all(&folder).unwrap();
    }
}
