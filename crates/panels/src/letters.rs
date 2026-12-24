//! Letters that our typeface does not have. Somebody may call a lighthouse "Маяк" or "灯台", so the fonts of the system
//! help out. A file is read when the first such letter appears, because some of them are large.

use egui::Context;
use egui::epaint::text::{Blob, FallbackRequest, FontData, FontInsert};
use std::path::Path;
use std::sync::{Arc, OnceLock};

struct Help {
    file: &'static str,
    /// The parts of Unicode for which it is asked, from and to.
    has: &'static [(u32, u32)],
    bytes: OnceLock<Option<Blob>>,
}

const fn help(file: &'static str, has: &'static [(u32, u32)]) -> Help {
    Help { file, has, bytes: OnceLock::new() }
}

/// Every Windows has these, in all languages. Who comes first is asked first.
static HELP: [Help; 7] = [
    // Greek, Cyrillic, Hebrew, Arabic, Armenian and Georgian.
    help("segoeui.ttf", &[(0x180, 0x8ff), (0x10a0, 0x10ff), (0x1c80, 0x1fff)]),
    // Arrows, signs, and small pictures in one colour.
    help("seguisym.ttf", &[(0x2000, 0x2bff), (0x1f000, 0x1fbff)]),
    help("YuGothM.ttc", &[(0x3040, 0x30ff), (0x31f0, 0x31ff), (0xff61, 0xff9f)]),
    help("malgun.ttf", &[(0x1100, 0x11ff), (0x3130, 0x318f), (0xac00, 0xd7ff)]),
    help("msyh.ttc", &[(0x2e80, 0x9fff), (0xf900, 0xfaff), (0xfe30, 0xfe4f), (0xff00, 0xffef), (0x20000, 0x323af)]),
    // Devanagari, Bengali, Tamil and their neighbours. Then Thai, Lao and Khmer.
    help("Nirmala.ttc", &[(0x900, 0xdff)]),
    help("LeelawUI.ttf", &[(0xe00, 0xeff), (0x1780, 0x17ff)]),
];

impl Help {
    fn find(&self, request: &FallbackRequest<'_>) -> Option<FontInsert> {
        let letter = u32::from(request.cluster.chars().next()?);
        if !self.has.iter().any(|(from, to)| (*from..=*to).contains(&letter)) {
            return None;
        }
        let read = || {
            let system = std::env::var_os("SystemRoot")?;
            let bytes = std::fs::read(Path::new(&system).join("Fonts").join(self.file)).ok()?;
            Some(Arc::new(bytes) as Blob)
        };
        let bytes = self.bytes.get_or_init(read).clone()?;
        Some(FontInsert::new(self.file, FontData::from_blob(bytes, 0), Vec::new()))
    }
}

/// From now on, the panels can write in most languages.
pub fn install(ctx: &Context) {
    for help in &HELP {
        ctx.add_font_provider(Arc::new(|request: &FallbackRequest<'_>| help.find(request)));
    }
}
