//! The outside of a model file: its container, its text, and the buffers it refers to.

use std::borrow::Cow;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use gltf::json::{self, Root};

use crate::{Error, error, shown};

/// Bytes of a file, and of all buffers of a model together.
const MAX_BYTES: u64 = 512 << 20;
/// The describing text. It takes up to a hundred times its size in memory, so it has limits of its own.
const MAX_TEXT: usize = 32 << 20;
const MAX_OBJECTS: usize = 250_000;
/// Extensions a file may demand, because we understand them or because they need nothing special.
const KNOWN: [&str; 3] = ["KHR_materials_emissive_strength", "KHR_mesh_quantization", "KHR_texture_transform"];

pub(crate) type Beside<'a> = dyn FnMut(&Path) -> Result<Vec<u8>, Error> + 'a;

/// Reads a file that is not enormous.
pub(crate) fn read(path: &Path) -> Result<Vec<u8>, Error> {
    let what = |e: std::io::Error| Error(format!("cannot read {}: {e}", path.display()));
    let file = fs::File::open(path).map_err(what)?;
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes).map_err(what)?;
    if bytes.len() as u64 > MAX_BYTES {
        return error(format!("{} has more than {} MB", path.display(), MAX_BYTES >> 20));
    }
    Ok(bytes)
}

/// A model file whose buffers are loaded.
pub(crate) struct File<'a> {
    pub root: Root,
    buffers: Vec<Cow<'a, [u8]>>,
    /// Images that are files of their own, by their place in the text.
    pub images: Vec<Option<Vec<u8>>>,
}

impl<'a> File<'a> {
    pub fn open(bytes: &'a [u8], beside: &mut Beside<'_>) -> Result<File<'a>, Error> {
        let (text, own) = if bytes.starts_with(b"glTF") { split(bytes)? } else { (bytes, None) };
        let objects = text.iter().filter(|b| **b == b'{').count();
        if text.len() > MAX_TEXT || objects > MAX_OBJECTS {
            return error(format!(
                "the text of the model has {} MB and {objects} objects, allowed are {} MB and {MAX_OBJECTS}",
                text.len() >> 20,
                MAX_TEXT >> 20
            ));
        }
        let root: Root = json::deserialize::from_slice(text)
            .map_err(|e| Error(format!("not a glTF file, or damaged: {}", shown(&e.to_string()))))?;
        if !root.asset.version.starts_with("2.") {
            return error(format!("glTF version {}, we read version 2", shown(&root.asset.version)));
        }
        if let Some(name) = root.extensions_required.iter().find(|name| !KNOWN.contains(&name.as_str())) {
            return error(format!("the model needs the extension {}, which we do not know", shown(name)));
        }

        let mut file = File { root, buffers: Vec::new(), images: Vec::new() };
        let mut left = MAX_BYTES;
        for (n, buffer) in file.root.buffers.iter().enumerate() {
            let content = match (&buffer.uri, own) {
                (Some(uri), _) => Cow::Owned(fetch(uri, beside)?),
                (None, Some(own)) if n == 0 => Cow::Borrowed(own),
                (None, _) => return error(format!("buffer {n} is nowhere")),
            };
            if buffer.byte_length.0 > content.len() as u64 {
                return error(format!("buffer {n} has {} bytes instead of {}", content.len(), buffer.byte_length.0));
            }
            left = left.checked_sub(content.len() as u64).ok_or_else(|| too_much("buffers"))?;
            file.buffers.push(content);
        }
        // Only images that a texture uses.
        file.images = vec![None; file.root.images.len()];
        for texture in &file.root.textures {
            let n = texture.source.value();
            let Some(uri) = file.root.images.get(n).and_then(|image| image.uri.as_ref()) else { continue };
            if file.images[n].is_none() {
                let content = fetch(uri, beside)?;
                left = left.checked_sub(content.len() as u64).ok_or_else(|| too_much("images"))?;
                file.images[n] = Some(content);
            }
        }
        Ok(file)
    }

    /// Part of a buffer, and the distance between two things in it if they do not lie close together.
    pub fn view(&self, n: usize) -> Result<(&[u8], Option<usize>), Error> {
        let Some(view) = self.root.buffer_views.get(n) else {
            return error(format!(
                "the model uses part {n} of its buffers and has only {}",
                self.root.buffer_views.len()
            ));
        };
        let (start, length) = (view.byte_offset.unwrap_or_default().0, view.byte_length.0);
        let bytes = self
            .buffers
            .get(view.buffer.value())
            .and_then(|b| b.get(usize::try_from(start).ok()?..usize::try_from(start.checked_add(length)?).ok()?));
        match bytes {
            Some(bytes) => Ok((bytes, view.byte_stride.map(|s| s.0))),
            None => error(format!("part {n} of the buffers lies outside of them")),
        }
    }
}

fn too_much(what: &str) -> Error {
    Error(format!("the {what} of the model have more than {} MB together", MAX_BYTES >> 20))
}

/// Text and own buffer of a binary file. We do this ourselves, because the crate `gltf` panics here if the file says
/// that it is shorter than its own beginning.
fn split(bytes: &[u8]) -> Result<(&[u8], Option<&[u8]>), Error> {
    let damaged = || Error("the binary glTF file is damaged or incomplete".into());
    let number = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?));
    let part = |at: usize| {
        let (start, length) = (at.checked_add(8)?, number(at)? as usize);
        let end = start.checked_add(length)?;
        Some((bytes.get(start..end)?, bytes.get(at + 4..start)?, end.next_multiple_of(4)))
    };
    if number(4) != Some(2) {
        return error("the binary glTF file has a version that we do not know");
    }
    // The length in the file has to agree with what arrived.
    if number(8).is_none_or(|length| length as usize > bytes.len()) {
        return Err(damaged());
    }
    let (text, kind, next) = part(12).ok_or_else(damaged)?;
    if kind != b"JSON" {
        return Err(damaged());
    }
    if next + 8 > bytes.len() {
        return Ok((text, None));
    }
    let (own, kind, _) = part(next).ok_or_else(damaged)?;
    Ok((text, (kind == b"BIN\0").then_some(own)))
}

/// The content behind an address in the text: either it is in the address itself, or it is a file next to the model.
fn fetch(uri: &str, beside: &mut Beside<'_>) -> Result<Vec<u8>, Error> {
    if let Some(data) = uri.strip_prefix("data:") {
        let packed = data.split_once(',').filter(|(kind, _)| kind.ends_with(";base64")).map(|(_, packed)| packed);
        return packed.and_then(unpack).ok_or_else(|| Error(format!("cannot read the data in {}", shown(uri))));
    }
    match inside(uri) {
        Some(path) => beside(&path),
        None => error(format!("the model wants to read {}, which is not a file in its folder", shown(uri))),
    }
}

/// The path of a file next to the model or in a folder below it. A model from a stranger reaches nothing else: no other
/// folder, no other computer, no device.
fn inside(uri: &str) -> Option<PathBuf> {
    let mut bytes = Vec::with_capacity(uri.len());
    let mut rest = uri.as_bytes();
    while let [first, more @ ..] = rest {
        rest = more;
        bytes.push(if *first == b'%' {
            let (code, more) = rest.split_at_checked(2)?;
            rest = more;
            u8::from_str_radix(std::str::from_utf8(code).ok()?, 16).ok()?
        } else {
            *first
        });
    }
    let name = String::from_utf8(bytes).ok()?;
    let good = |part: &str| {
        // Windows gives these names to devices, whatever follows after the dot.
        let stem = part.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
        let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
            || ["COM", "LPT"].iter().any(|port| stem.strip_prefix(port).is_some_and(|n| n.chars().count() == 1));
        !device
            && !part.is_empty()
            && !part.ends_with(['.', ' '])
            && !part.contains(|c: char| c.is_control() || "\\:*?\"<>|".contains(c))
    };
    name.split('/').all(good).then(|| name.split('/').collect())
}

/// Base64, with or without `=` at the end.
fn unpack(text: &str) -> Option<Vec<u8>> {
    let text = text.trim_end_matches('=').as_bytes();
    if text.len() % 4 == 1 {
        return None;
    }
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3 + 2);
    for four in text.chunks(4) {
        let mut bits = 0u32;
        for letter in four {
            let value = match letter {
                b'A'..=b'Z' => letter - b'A',
                b'a'..=b'z' => letter - b'a' + 26,
                b'0'..=b'9' => letter - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => return None,
            };
            bits = bits << 6 | u32::from(value);
        }
        // Four letters are three bytes, three are two, and two are one.
        bits <<= 6 * (4 - four.len());
        bytes.extend_from_slice(&bits.to_be_bytes()[1..four.len()]);
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_files_of_the_model_are_read() {
        let path = |uri: &str| inside(uri).map(|p| p.to_string_lossy().replace('\\', "/"));
        assert_eq!(path("wood.png").unwrap(), "wood.png");
        assert_eq!(path("textures/old%20wood.png").unwrap(), "textures/old wood.png");
        assert_eq!(path("caf%C3%A9.bin").unwrap(), "café.bin");
        assert_eq!(path("console.png").unwrap(), "console.png");
        assert_eq!(path("COM12.png").unwrap(), "COM12.png");
        for wrong in [
            "../secret.txt",
            "%2e%2e/secret.txt",
            "a/../../b",
            "a/%2E%2E%2Fb",
            "/etc/passwd",
            "//server/share/file",
            "\\\\server\\share",
            "C:/Windows/win.ini",
            "file:///C:/Windows/win.ini",
            "https://example.com/a.bin",
            "wood.png:stream",
            "..",
            ".",
            "",
            "a//b",
            ".. /b",
            "NUL",
            "con.png",
            "folder/Aux.bin",
            "com1.txt",
            "nul .txt",
            "bad%zz",
            "bad%2",
            "%FF",
            "line\nbreak",
        ] {
            assert_eq!(path(wrong), None, "{wrong:?}");
        }
    }

    #[test]
    fn data_inside_of_the_text_is_unpacked() {
        for (text, bytes) in [
            ("", ""),
            ("TQ==", "M"),
            ("TWE=", "Ma"),
            ("TWFu", "Man"),
            ("TWFuTQ", "ManM"),
            ("bGlnaHQgd29yaw", "light work"),
        ] {
            assert_eq!(unpack(text).unwrap(), bytes.as_bytes());
        }
        assert_eq!(unpack("+/+/").unwrap(), [0xFB, 0xFF, 0xBF]);
        assert!(unpack("A").is_none() && unpack("AB*D").is_none() && unpack("AB D").is_none());
        let mut nothing = |_: &Path| error("no files here");
        assert_eq!(fetch("data:application/octet-stream;base64,TWFu", &mut nothing).unwrap(), b"Man");
        assert!(fetch("data:text/plain,Man", &mut nothing).unwrap_err().0.contains("cannot read the data"));
        assert!(fetch("../x", &mut nothing).unwrap_err().0.contains("not a file in its folder"));
    }

    #[test]
    fn containers_are_checked() {
        let glb = |length: u32, first: &[u8; 4], text: &[u8], size: u32| {
            let mut bytes = b"glTF\x02\0\0\0".to_vec();
            bytes.extend(length.to_le_bytes());
            bytes.extend(size.to_le_bytes());
            bytes.extend(first);
            bytes.extend(text);
            bytes
        };
        let good = glb(24, b"JSON", b"{}  ", 4);
        assert_eq!(split(&good).unwrap(), (&b"{}  "[..], None));
        for wrong in [
            glb(25, b"JSON", b"{}  ", 4),
            glb(24, b"BIN\0", b"{}  ", 4),
            glb(24, b"JSON", b"{}  ", 5),
            glb(24, b"JSON", b"{}  ", u32::MAX),
            good[..19].to_vec(),
            good[..6].to_vec(),
            b"glTF\x01\0\0\0".to_vec(),
        ] {
            assert!(split(&wrong).is_err(), "{wrong:?}");
        }
        // Shorter than its own beginning. The crate gltf panics here.
        assert!(split(&glb(3, b"JSON", b"{}  ", 4)).is_ok());
        let mut nothing = |_: &Path| error("no files here");
        let mut why = |text: &str| File::open(text.as_bytes(), &mut nothing).err().unwrap().0;
        assert!(why("not at all").contains("not a glTF file"));
        assert!(why(r#"{"asset":{"version":"1.0"}}"#).contains("version"));
        assert!(
            why(r#"{"asset":{"version":"2.0"},"extensionsRequired":["KHR_draco_mesh_compression"]}"#).contains("draco")
        );
        assert!(why(r#"{"asset":{"version":"2.0"},"buffers":[{"byteLength":4}]}"#).contains("nowhere"));
        assert!(
            why(r#"{"asset":{"version":"2.0"},"buffers":[{"byteLength":4,"uri":"data:;base64,TWFu"}]}"#)
                .contains("3 bytes instead of 4")
        );
        assert!(why(&"{".repeat(MAX_OBJECTS + 1)).contains("objects"));
        // Deeper than any stack.
        assert!(why(&"[".repeat(1_000_000)).contains("not a glTF file"));
    }
}
