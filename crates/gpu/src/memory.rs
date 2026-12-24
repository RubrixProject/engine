//! How much of the card we use. Asked from Windows, because our own counting would miss what the driver takes.

use crate::Card;

/// Bytes that belong to this process.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    /// In the memory of the card. For integrated graphics, the part of the computer's memory that serves as such.
    pub on_card: u64,
    /// In the memory of the computer, reserved for the card.
    pub shared: u64,
    /// What Windows lets us use on the card at the moment.
    pub budget: u64,
}

#[cfg(windows)]
pub(crate) use on_windows::Counter;

#[cfg(windows)]
#[allow(unsafe_code)] // Calls of the operating system.
mod on_windows {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, DXGI_MEMORY_SEGMENT_GROUP, DXGI_MEMORY_SEGMENT_GROUP_LOCAL,
        DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter3, IDXGIFactory4,
    };
    use windows::core::Interface;

    use super::{Card, Memory};
    use crate::Kind;

    /// Windows counts for a process, whatever it draws with. So this also works for Vulkan.
    pub(crate) struct Counter(IDXGIAdapter3);

    impl Counter {
        pub(crate) fn new(card: &Card) -> Option<Counter> {
            // SAFETY: plain calls without pointers of ours. Every result is checked.
            unsafe {
                let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).ok()?;
                if card.kind == Kind::Software {
                    return factory.EnumWarpAdapter::<IDXGIAdapter3>().ok().map(Counter);
                }
                for index in 0.. {
                    let adapter = factory.EnumAdapters1(index).ok()?;
                    let is = adapter.GetDesc1().ok()?;
                    if (is.VendorId, is.DeviceId) == (card.vendor, card.device) {
                        return adapter.cast().ok().map(Counter);
                    }
                }
                None
            }
        }

        pub(crate) fn read(&self) -> Option<Memory> {
            let ask = |group: DXGI_MEMORY_SEGMENT_GROUP| {
                let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
                // SAFETY: `info` is valid for writing during the call.
                unsafe { self.0.QueryVideoMemoryInfo(0, group, &mut info) }.ok().map(|()| info)
            };
            let card = ask(DXGI_MEMORY_SEGMENT_GROUP_LOCAL)?;
            let shared = ask(DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL).unwrap_or_default();
            Some(Memory { on_card: card.CurrentUsage, shared: shared.CurrentUsage, budget: card.Budget })
        }
    }
}

#[cfg(not(windows))]
pub(crate) struct Counter;

#[cfg(not(windows))]
impl Counter {
    pub(crate) fn new(_: &Card) -> Option<Counter> {
        None
    }
    pub(crate) fn read(&self) -> Option<Memory> {
        None
    }
}
