//! Resolve the actual window's display on startup and after display changes.
//! Never infer variable refresh from a high refresh rate or DXGI tearing alone.
use crate::host::SHOWN_IN;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    DEVMODEW, DISPLAY_DEVICE_ACTIVE, DISPLAY_DEVICEW, ENUM_CURRENT_SETTINGS, EnumDisplayDevicesW,
    EnumDisplaySettingsW, GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONULL, MONITORINFOEXW,
    MonitorFromWindow,
};
use windows::Win32::UI::WindowsAndMessaging::EDD_GET_DEVICE_INTERFACE_NAME;
use windows::core::PCWSTR;

static OUTPUT: AtomicUsize = AtomicUsize::new(0);
static DIRTY: AtomicBool = AtomicBool::new(false);

pub(in crate::host) fn display_changed(window: HWND, mode_changed: bool) {
    // SAFETY: the window procedure supplies the live presentation window.
    let output = unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONULL) };
    if OUTPUT.load(Ordering::Relaxed) != output.0 as usize || mode_changed {
        DIRTY.store(true, Ordering::Release);
    }
}

pub(super) fn changed() -> bool {
    DIRTY.load(Ordering::Acquire)
}

pub(super) fn ceiling() -> Option<f64> {
    DIRTY.store(false, Ordering::Release);
    let hwnd = HWND(SHOWN_IN.load(Ordering::Acquire) as *mut _);
    // SAFETY: MonitorFromWindow returns null if the window is gone.
    let output = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL) };
    OUTPUT.store(output.0 as usize, Ordering::Relaxed);
    monitor_ceiling(output).map(f64::from)
}

fn monitor_ceiling(output: HMONITOR) -> Option<u32> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let mut mode = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    let mut node = None;
    // SAFETY: the OS validates the monitor handle. All outputs have their
    // declared sizes and the GDI device name is checked for termination.
    unsafe {
        if output.0.is_null()
            || !GetMonitorInfoW(output, &mut info.monitorInfo).as_bool()
            || info.szDevice[0] == 0
            || !info.szDevice.contains(&0)
        {
            return None;
        }
        let name = PCWSTR(info.szDevice.as_ptr());
        if !EnumDisplaySettingsW(name, ENUM_CURRENT_SETTINGS, &mut mode).as_bool() {
            return None;
        }
        for index in 0.. {
            let mut device = DISPLAY_DEVICEW {
                cb: size_of::<DISPLAY_DEVICEW>() as u32,
                ..Default::default()
            };
            if !EnumDisplayDevicesW(name, index, &mut device, EDD_GET_DEVICE_INTERFACE_NAME)
                .as_bool()
            {
                break;
            }
            if device.StateFlags.0 & DISPLAY_DEVICE_ACTIVE.0 != 0 {
                // A cloned desktop can have incompatible ranges.
                if node.is_some() {
                    return None;
                }
                node = Some(crate::overlay::interface_node(&device.DeviceID)?);
            }
        }
    }
    let mut bytes = [0u8; 4096];
    let edid = monitor_data(node?, &mut bytes)?;
    advertised(edid, mode.dmDisplayFrequency)
}

fn monitor_data(node: u32, bytes: &mut [u8]) -> Option<&[u8]> {
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        CM_Open_DevNode_Key, CM_REGISTRY_HARDWARE, CR_SUCCESS, RegDisposition_OpenExisting,
    };
    use windows_sys::Win32::System::Registry::{
        KEY_QUERY_VALUE, RRF_RT_REG_BINARY, RegCloseKey, RegGetValueW,
    };
    let mut key = std::ptr::null_mut();
    let mut len = bytes.len() as u32;
    // SAFETY: query only the existing monitor hardware key. The output
    // length bounds the binary value and we close the key on either result.
    unsafe {
        if CM_Open_DevNode_Key(
            node,
            KEY_QUERY_VALUE,
            0,
            RegDisposition_OpenExisting,
            &mut key,
            CM_REGISTRY_HARDWARE,
        ) != CR_SUCCESS
        {
            return None;
        }
        let result = RegGetValueW(
            key,
            std::ptr::null(),
            windows_sys::core::w!("EDID"),
            RRF_RT_REG_BINARY,
            std::ptr::null_mut(),
            bytes.as_mut_ptr().cast(),
            &mut len,
        );
        RegCloseKey(key);
        if result != 0 {
            return None;
        }
    }
    bytes.get(..len as usize)
}

fn advertised(edid: &[u8], hz: u32) -> Option<u32> {
    let checksum = |b: &[u8]| b.iter().copied().fold(0u8, u8::wrapping_add) == 0;
    let base = edid.get(..128)?;
    if !base.starts_with(&[0, 255, 255, 255, 255, 255, 255, 0])
        || !checksum(base)
        || !(48..=1000).contains(&hz)
    {
        return None;
    }
    let extensions = edid.get(128..128 * (1 + usize::from(base[126])))?;
    for cta in extensions.chunks_exact(128) {
        if cta[0] != 2 || cta[1] < 3 || !checksum(cta) {
            continue;
        }
        let mut blocks = cta[..127].get(4..usize::from(cta[2]))?;
        while let Some((&header, data)) = blocks.split_first() {
            let (body, rest) = data.split_at_checked(usize::from(header & 31))?;
            blocks = rest;
            let (min, max) = match (header >> 5, body) {
                // Require the FreeSync capability bit. Version 3 has a
                // separate maximum for modes beyond the legacy byte.
                (3, [0x1a, 0, 0, version, flags, lo, hi, ..]) if flags & 1 != 0 => {
                    let max = match *version {
                        1 if body.len() >= 8 => u32::from(*hi),
                        2 if body.len() >= 13 => u32::from(*hi),
                        3 if body.len() >= 15 => {
                            let extra = body.get(20).copied().unwrap_or(0);
                            u32::from(body[13])
                                | (u32::from(body[14] & 3) << 8)
                                | (u32::from(extra & 3) << 10)
                        }
                        _ => continue,
                    };
                    (u32::from(*lo), max)
                }
                // HDMI Forum vendor block or extended sink capability block.
                (3, [0xd8, 0x5d, 0xc4, ..]) | (7, [0x79, ..]) if body.len() >= 10 => (
                    u32::from(body[8] & 63),
                    (u32::from(body[8] & 192) << 2) | u32::from(body[9]),
                ),
                _ => continue,
            };
            if min > 0 && min <= hz - 3 && hz <= max {
                return Some(hz);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires at least one active display with an advertised VRR range"]
    fn live_displays_report_a_supported_ceiling() {
        use windows::Win32::Foundation::{LPARAM, RECT};
        use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC};

        unsafe extern "system" fn collect(
            monitor: HMONITOR,
            _: HDC,
            _: *mut RECT,
            context: LPARAM,
        ) -> windows::core::BOOL {
            // SAFETY: EnumDisplayMonitors invokes this synchronously with our vector.
            unsafe { &mut *(context.0 as *mut Vec<HMONITOR>) }.push(monitor);
            true.into()
        }
        let mut displays: Vec<HMONITOR> = Vec::new();
        let context = LPARAM((&raw mut displays) as isize);
        // SAFETY: the vector lives through the final callback.
        assert!(unsafe { EnumDisplayMonitors(None, None, Some(collect), context) }.as_bool());
        let ceilings: Vec<_> = displays.into_iter().map(monitor_ceiling).collect();
        eprintln!("Detected VRR ceilings in Hz: {ceilings:?}");
        assert!(ceilings.iter().any(Option::is_some));
    }

    fn fixture(block: &[u8]) -> [u8; 256] {
        let mut bytes = [0; 256];
        bytes[..8].copy_from_slice(&[0, 255, 255, 255, 255, 255, 255, 0]);
        bytes[126] = 1;
        bytes[128..131].copy_from_slice(&[2, 3, 4 + block.len() as u8]);
        bytes[132..132 + block.len()].copy_from_slice(block);
        for part in bytes.chunks_exact_mut(128) {
            part[127] = 0u8.wrapping_sub(part.iter().copied().fold(0u8, u8::wrapping_add));
        }
        bytes
    }

    #[test]
    fn auto_pacing_uses_the_active_mode_inside_a_valid_advertised_range() {
        let mut panel = fixture(&[0x6d, 0x1a, 0, 0, 2, 1, 48, 165, 0, 0, 0, 0, 0, 0]);
        assert_eq!(advertised(&panel, 144), Some(144));
        assert_eq!(advertised(&panel, 240), None);
        assert_eq!(advertised(&panel, 50), None);
        assert_eq!(advertised(&panel[..199], 144), None);
        panel[141] ^= 1;
        assert_eq!(advertised(&panel, 144), None);
        assert_eq!(advertised(&fixture(&[0x67, 0x1a]), 144), None);
        assert_eq!(advertised(&fixture(&[]), 144), None);
        let hdmi = fixture(&[0x6a, 0xd8, 0x5d, 0xc4, 1, 0, 0, 0, 0, 48, 120]);
        assert_eq!(advertised(&hdmi, 120), Some(120));
    }

    #[test]
    fn freesync_v3_requires_the_capability_and_uses_the_extended_limit() {
        let mut block = [0x6f, 0x1a, 0, 0, 3, 1, 48, 240, 0, 0, 0, 0, 0, 0, 64, 1];
        assert_eq!(advertised(&fixture(&block), 320), Some(320));
        assert_eq!(advertised(&fixture(&block), 360), None);
        block[5] = 0;
        assert_eq!(advertised(&fixture(&block), 165), None);
        block[5] = 1;
        block[0] = 0x6e;
        assert_eq!(advertised(&fixture(&block[..15]), 165), None);
    }
}
