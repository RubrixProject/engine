//! The arguments of the program. The same for a person, for tests, and for the processes that it starts itself.

use std::path::PathBuf;
use std::time::Duration;

use gpu::Backend;

use crate::sizes::SIZES;

pub const HELP: &str = "graphics-check [options]
Says how fast this computer draws, and writes graphics-check.json next to this program.
It opens no window, uses no network, installs nothing, and takes three minutes at most.

  --backend <names>   only these, separated by commas: dx12, vulkan or warp. Default: dx12,vulkan
  --card <name>       only cards with this in their name
  --size <numbers>    only these scenes: 0 (500 objects), 1 (10,000), 2 (100,000), 3 (a million). Default: 0,1,2,3
  --seconds <n>       for each measurement. There are two for each scene. Default: 3
  --limit <seconds>   end a scene that takes longer. Default: 40
  --out <file>        where the results go
  licences            show the licences of the libraries in this program

For tests:
  --pretend <words>   what goes wrong in the first scenes: crash, hang, panic, noise, wrong or nothing
  one                 measure one scene in this process, and print the result
  --picture <file>    with one: also keep a small picture of the scene";

/// What a process of this program does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    /// The whole program, for a person.
    Everything,
    /// Names all cards. In a process of its own, as everything that touches a driver.
    Cards,
    /// Measures one scene on one card.
    One,
    Licences,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub job: Job,
    pub backends: Vec<Backend>,
    pub card: Option<String>,
    /// Places in [`SIZES`].
    pub sizes: Vec<usize>,
    pub seconds: f32,
    pub limit: Duration,
    pub out: Option<PathBuf>,
    pub pretend: Vec<String>,
    pub picture: Option<PathBuf>,
}

fn list<T>(text: &str, read: impl Fn(&str) -> Option<T>) -> Result<Vec<T>, String> {
    text.split(',').map(|part| read(part.trim()).ok_or_else(|| format!("'{part}' is not possible here"))).collect()
}

impl Options {
    pub fn read(arguments: impl Iterator<Item = String>) -> Result<Options, String> {
        let mut o = Options {
            job: Job::Everything,
            backends: vec![Backend::Dx12, Backend::Vulkan],
            card: None,
            sizes: (0..SIZES.len()).collect(),
            seconds: 3.0,
            limit: Duration::from_secs(40),
            out: None,
            pretend: Vec::new(),
            picture: None,
        };
        let mut arguments = arguments.peekable();
        o.job = match arguments.peek().map(String::as_str) {
            Some("cards") => Job::Cards,
            Some("one") => Job::One,
            Some("licences") => Job::Licences,
            _ => Job::Everything,
        };
        if o.job != Job::Everything {
            arguments.next();
        }
        while let Some(name) = arguments.next() {
            let value = arguments.next().ok_or_else(|| format!("{name} needs a value"));
            let time = |text: &str| text.parse().ok().filter(|s: &f32| (0.0..=60.0).contains(s));
            match name.as_str() {
                "--backend" => o.backends = list(&value?, |name| name.parse().ok())?,
                "--card" => o.card = Some(value?),
                "--size" => o.sizes = list(&value?, |n| n.parse().ok().filter(|n| *n < SIZES.len()))?,
                "--seconds" => o.seconds = time(&value?).ok_or("--seconds takes 0 to 60")?,
                "--limit" => o.limit = Duration::from_secs_f32(time(&value?).ok_or("--limit takes 0 to 60")?),
                "--out" => o.out = Some(value?.into()),
                "--pretend" => o.pretend = list(&value?, |word| Some(word.to_owned()))?,
                "--picture" => o.picture = Some(value?.into()),
                other => return Err(format!("unknown option {other}")),
            }
        }
        Ok(o)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Result<Options, String> {
        Options::read(text.split_whitespace().map(str::to_owned))
    }

    #[test]
    fn arguments_are_understood_or_refused() {
        let plain = read("").unwrap();
        assert_eq!((plain.job, &plain.backends[..]), (Job::Everything, &Backend::ALL[..2]));
        assert_eq!(plain.sizes, [0, 1, 2, 3]);
        let one = read("one --backend warp --card Basic --size 2 --seconds 0.5 --pretend hang,crash").unwrap();
        assert_eq!((one.job, one.backends, one.card.as_deref()), (Job::One, vec![Backend::Warp], Some("Basic")));
        assert_eq!((one.sizes, one.seconds, one.pretend.len()), (vec![2], 0.5, 2));
        for bad in ["two", "--size 9", "--size", "--seconds -1", "--limit 1000", "--backend dx9", "--backend dx12,"] {
            assert!(read(bad).is_err(), "'{bad}' was accepted");
        }
    }
}
