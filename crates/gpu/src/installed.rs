//! Which cards are in this computer, also those that are too old to draw with us. Asked from Windows.

/// A card as Windows knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub name: String,
    /// Version of its driver, as Windows shows it. Empty if it does not say.
    pub driver: String,
    /// Bytes that belong to the card alone. Small for graphics in a processor.
    pub memory: u64,
}

/// All graphics hardware of this computer. Empty on systems other than Windows.
pub fn installed() -> Vec<Installed> {
    #[cfg(windows)]
    return on_windows::installed();
    #[cfg(not(windows))]
    Vec::new()
}

#[cfg(windows)]
#[allow(unsafe_code)] // Calls of the operating system.
mod on_windows {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory2, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_CREATE_FACTORY_FLAGS, IDXGIAdapter1, IDXGIDevice,
        IDXGIFactory4,
    };
    use windows::core::Interface;

    use super::Installed;

    pub(super) fn installed() -> Vec<Installed> {
        // SAFETY: plain calls without pointers of ours. Every result is checked.
        unsafe {
            let Ok(factory) = CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0)) else {
                return Vec::new();
            };
            (0..).map_while(|n| factory.EnumAdapters1(n).ok()).filter_map(|card| read(&card)).collect()
        }
    }

    fn read(card: &IDXGIAdapter1) -> Option<Installed> {
        // SAFETY: questions without conditions. The name is an array of 128 characters that ends with zeros.
        let (about, driver) = unsafe { (card.GetDesc1().ok()?, card.CheckInterfaceSupport(&IDXGIDevice::IID)) };
        if about.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
            return None;
        }
        let name = String::from_utf16_lossy(&about.Description);
        // Four numbers in one.
        let driver = driver.map(|v| [48, 32, 16, 0].map(|shift| (v >> shift & 0xFFFF).to_string()).join("."));
        Some(Installed {
            name: name.trim_end_matches('\0').trim().to_owned(),
            driver: driver.unwrap_or_default(),
            memory: about.DedicatedVideoMemory as u64,
        })
    }
}
