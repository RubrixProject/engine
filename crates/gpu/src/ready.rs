//! Shaders that were translated for DX12 before the program was built.
//!
//! wgpu turns WGSL into HLSL, and Microsoft's compiler (FXC) turns that into code for DX12. It takes 0.3 to 0.5 s for
//! those of the renderer, at every start of a game. So the results are stored in a file that becomes part of the
//! program: a [`Ready`]. Each one is found by everything it was made from. A shader that has changed since then is not
//! found, and is translated at the start as before. That is slower, but never wrong.
//!
//! [`record`] writes down what wgpu would translate, for the test that makes this file and notices when it is old.

use std::cell::RefCell;
use std::sync::{Mutex, PoisonError};

/// Finds a shader by its text, the function in it, and what else has a say in its code.
pub(crate) type Key = [u8; 32];

/// Translated shaders, behind each other: key, hash of the HLSL, number of bytes, bytes.
#[derive(Clone, Copy, Default)]
pub struct Ready(&'static [u8]);

impl Ready {
    pub const fn new(file: &'static [u8]) -> Ready {
        Ready(file)
    }

    fn all(self) -> impl Iterator<Item = (Key, Key, &'static [u8])> {
        let mut rest = self.0;
        std::iter::from_fn(move || {
            let (key, more) = rest.split_first_chunk::<32>()?;
            let (source, more) = more.split_first_chunk::<32>()?;
            let (size, more) = more.split_first_chunk::<4>()?;
            let (code, more) = more.split_at_checked(u32::from_le_bytes(*size) as usize)?;
            rest = more;
            Some((*key, *source, code))
        })
    }

    pub(crate) fn find(self, key: &Key) -> Option<&'static [u8]> {
        self.all().find(|(k, _, _)| k == key).map(|(_, _, code)| code)
    }

    /// Does this file contain exactly what wgpu would translate today?
    pub fn is_made_from(self, sources: &[Source]) -> bool {
        self.all().map(|(key, source, _)| (key, source)).eq(sources.iter().map(|s| (s.key, s.hash())))
    }
}

/// One function that wgpu wanted to have translated.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Source {
    key: Key,
    /// The language of the compiler: `vs`, `ps` or `cs`.
    stage: &'static str,
    entry: String,
    hlsl: String,
}

impl Source {
    fn hash(&self) -> Key {
        *blake3::hash(self.hlsl.as_bytes()).as_bytes()
    }
}

/// `Some` while somebody records.
static RECORD: Mutex<Option<Vec<Source>>> = Mutex::new(None);

thread_local! {
    /// The functions of the pipeline that this thread is making.
    static MAKING: RefCell<Vec<(&'static str, Key)>> = const { RefCell::new(Vec::new()) };
}

/// Is somebody recording? Then nothing that is ready is used. Remembers what this thread is about to make.
pub(crate) fn recording(making: &[(&'static str, Key)]) -> bool {
    let on = RECORD.lock().unwrap_or_else(PoisonError::into_inner).is_some();
    if on {
        MAKING.set(making.to_vec());
    }
    on
}

/// Listens to wgpu, which says in its log what it gives to the compiler. There is no other way to learn it.
struct Listener;

impl log::Log for Listener {
    fn enabled(&self, about: &log::Metadata<'_>) -> bool {
        about.target().starts_with("wgpu_hal::dx12")
    }

    fn log(&self, record: &log::Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        // Naga generated shader for "main" at Vertex:
        let text = record.args().to_string();
        let Some((head, hlsl)) = text.split_once(":\n") else { return };
        let Some(rest) = head.strip_prefix("Naga generated shader for \"") else { return };
        let Some((entry, stage)) = rest.split_once("\" at ") else { return };
        let stage = match stage {
            "Vertex" => "vs",
            "Fragment" => "ps",
            _ => "cs",
        };
        let Some(key) = MAKING.with_borrow(|m| m.iter().find(|(s, _)| *s == stage).map(|(_, key)| *key)) else {
            return;
        };
        if let Some(all) = &mut *RECORD.lock().unwrap_or_else(PoisonError::into_inner) {
            all.push(Source { key, stage, entry: entry.to_owned(), hlsl: hlsl.to_owned() });
        }
    }

    fn flush(&self) {}
}

/// Everything that wgpu gives to Microsoft's compiler during `work`, on any thread, in an order that is always the same.
/// For the only thing that this process does.
#[doc(hidden)]
pub fn record(work: impl FnOnce()) -> Vec<Source> {
    let _ = log::set_logger(&Listener); // fails if it is there already
    log::set_max_level(log::LevelFilter::Debug);
    *RECORD.lock().unwrap_or_else(PoisonError::into_inner) = Some(Vec::new());
    work();
    log::set_max_level(log::LevelFilter::Off);
    let mut all = RECORD.lock().unwrap_or_else(PoisonError::into_inner).take().unwrap_or_default();
    all.sort();
    all.dedup();
    all
}

/// The content of a file for [`Ready::new`].
#[doc(hidden)]
#[cfg(windows)]
pub fn translate(sources: &[Source]) -> Result<Vec<u8>, String> {
    let mut file = Vec::new();
    for source in sources {
        let code = compiler::translate(source)?;
        file.extend_from_slice(&source.key);
        file.extend_from_slice(&source.hash());
        file.extend_from_slice(&(code.len() as u32).to_le_bytes());
        file.extend_from_slice(&code);
    }
    Ok(file)
}

#[cfg(windows)]
#[allow(unsafe_code)] // Microsoft's compiler.
mod compiler {
    use std::ffi::CString;

    use windows::Win32::Graphics::Direct3D::Fxc::{
        D3DCOMPILE_ENABLE_STRICTNESS, D3DCOMPILER_STRIP_DEBUG_INFO, D3DCOMPILER_STRIP_REFLECTION_DATA, D3DCompile,
        D3DStripShader,
    };
    use windows::Win32::Graphics::Direct3D::ID3DBlob;
    use windows::core::PCSTR;

    use super::Source;

    fn bytes(blob: Option<&ID3DBlob>) -> &[u8] {
        let Some(blob) = blob else { return &[] };
        // SAFETY: the memory belongs to `blob`, never changes, and lives as long as the borrow of it.
        unsafe { std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize()) }
    }

    /// The same settings as in wgpu, without what only tools read.
    pub(super) fn translate(source: &Source) -> Result<Vec<u8>, String> {
        let entry = CString::new(source.entry.as_str()).map_err(|e| e.to_string())?;
        let target = CString::new(format!("{}_5_1", source.stage)).map_err(|e| e.to_string())?;
        let (mut code, mut said) = (None, None);
        // SAFETY: pointer and length describe the text, both names end with a zero, and all of them outlive the call.
        let done = unsafe {
            D3DCompile(
                source.hlsl.as_ptr().cast(),
                source.hlsl.len(),
                PCSTR::null(),
                None,
                None,
                PCSTR(entry.as_ptr().cast()),
                PCSTR(target.as_ptr().cast()),
                D3DCOMPILE_ENABLE_STRICTNESS,
                0,
                &mut code,
                Some(&mut said),
            )
        };
        let why = |e| format!("{}: {e} {}", source.entry, String::from_utf8_lossy(bytes(said.as_ref())));
        done.map_err(why)?;
        let whole = bytes(code.as_ref());
        let unused = (D3DCOMPILER_STRIP_DEBUG_INFO.0 | D3DCOMPILER_STRIP_REFLECTION_DATA.0) as u32;
        // SAFETY: pointer and length describe the code that the compiler has just made.
        let small = unsafe { D3DStripShader(whole.as_ptr().cast(), whole.len(), unused) }.map_err(why)?;
        Ok(bytes(Some(&small)).to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_file_only_has_less_in_it() {
        let mut file = Vec::new();
        for n in 1..=2u8 {
            file.extend([n; 32]);
            file.extend([n + 10; 32]);
            file.extend(3u32.to_le_bytes());
            file.extend([n; 3]);
        }
        let file: &'static [u8] = file.leak();
        assert_eq!(Ready::new(file).find(&[2; 32]), Some([2u8; 3].as_slice()));
        assert_eq!(Ready::new(file).find(&[3; 32]), None);
        for end in 0..file.len() {
            let short = Ready::new(&file[..end]);
            assert_eq!(short.find(&[2; 32]), None);
            assert_eq!(short.find(&[1; 32]).is_some(), end >= file.len() / 2);
        }
    }
}
