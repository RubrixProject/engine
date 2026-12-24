//! Is the device behind wgpu still there? On DX12, only Windows knows for sure.
//!
//! When a driver crashes, Windows reports all work as finished. wgpu believes it and goes on, and the picture stands
//! still without any error. In one of eight attempts it never noticed.
//!
//! The device is borrowed from wgpu for each call. Keeping a reference would outlive the library it comes from.

#[cfg(windows)]
#[allow(unsafe_code)] // Calls of the operating system.
mod on_windows {
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_MESSAGE, D3D12_MESSAGE_ID, D3D12_MESSAGE_ID_CLEARDEPTHSTENCILVIEW_MISMATCHINGCLEARVALUE,
        D3D12_MESSAGE_ID_CLEARRENDERTARGETVIEW_MISMATCHINGCLEARVALUE, D3D12_MESSAGE_SEVERITY_WARNING, ID3D12Device5,
        ID3D12InfoQueue,
    };
    use windows::core::Interface;

    /// wgpu never says in advance to which colour a texture will be cleared. Nothing that we could change.
    const KNOWN: [D3D12_MESSAGE_ID; 2] = [
        D3D12_MESSAGE_ID_CLEARRENDERTARGETVIEW_MISMATCHINGCLEARVALUE,
        D3D12_MESSAGE_ID_CLEARDEPTHSTENCILVIEW_MISMATCHINGCLEARVALUE,
    ];

    /// Why the device is gone. `None` while it works, and for other backends.
    pub(crate) fn failed(device: &wgpu::Device) -> Option<String> {
        // SAFETY: the device is only borrowed, and this is a question without conditions.
        let answer = unsafe { device.as_hal::<wgpu::hal::api::Dx12>()?.raw_device().GetDeviceRemovedReason() };
        answer.err().map(|e| e.message().trim().to_owned())
    }

    /// Makes the device fail, as a crashed driver would. For tests. False for other backends.
    pub(crate) fn remove(device: &wgpu::Device) -> bool {
        // SAFETY: the device is only borrowed. Losing it is an ordinary event that every user must expect.
        unsafe {
            let Some(raw) = device.as_hal::<wgpu::hal::api::Dx12>() else { return false };
            let Ok(newer) = raw.raw_device().cast::<ID3D12Device5>() else { return false };
            newer.RemoveDevice();
        }
        true
    }

    /// Warnings and errors of the debug layer since the last call. `None` if there is no such layer.
    pub(crate) fn complaints(device: &wgpu::Device) -> Option<Vec<String>> {
        let mut all = Vec::new();
        // SAFETY: the device is only borrowed. Windows is asked for the size of each message first, and writes it into
        // memory of that size, aligned for the pointers in it. The text lies in the same memory.
        unsafe {
            let queue = device.as_hal::<wgpu::hal::api::Dx12>()?.raw_device().cast::<ID3D12InfoQueue>().ok()?;
            for n in 0..queue.GetNumStoredMessages() {
                let mut size = 0;
                queue.GetMessage(n, None, &mut size).ok()?;
                let mut memory = vec![0u64; size.div_ceil(8)];
                let message = memory.as_mut_ptr().cast::<D3D12_MESSAGE>();
                queue.GetMessage(n, Some(message), &mut size).ok()?;
                let message = &*message;
                // The worst ones have the smallest numbers.
                if message.Severity.0 <= D3D12_MESSAGE_SEVERITY_WARNING.0 && !KNOWN.contains(&message.ID) {
                    let text = std::slice::from_raw_parts(message.pDescription, message.DescriptionByteLength);
                    all.push(String::from_utf8_lossy(text).trim_end_matches('\0').to_owned());
                }
            }
            queue.ClearStoredMessages();
        }
        Some(all)
    }
}

#[cfg(windows)]
pub(crate) use on_windows::{complaints, failed, remove};

#[cfg(not(windows))]
pub(crate) fn failed(_: &wgpu::Device) -> Option<String> {
    None
}

#[cfg(not(windows))]
pub(crate) fn remove(_: &wgpu::Device) -> bool {
    false
}

#[cfg(not(windows))]
pub(crate) fn complaints(_: &wgpu::Device) -> Option<Vec<String>> {
    None
}
