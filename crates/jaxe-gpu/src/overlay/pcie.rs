//! One startup snapshot. Resolve each interface to its own device node and
//! keep device paths and instance IDs out of the log.
use windows_sys::Win32::Devices::{DeviceAndDriverInstallation::*, Display::*, Properties::*};
use windows_sys::Win32::Foundation::{DEVPROPKEY, LUID};
use windows_sys::Win32::NetworkManagement::WiFi::{
    DEVPKEY_PciDevice_CurrentLinkSpeed, DEVPKEY_PciDevice_CurrentLinkWidth,
    DEVPKEY_PciDevice_MaxLinkSpeed, DEVPKEY_PciDevice_MaxLinkWidth,
};

pub(crate) fn interface_node(path: &[u16]) -> Option<u32> {
    if path.first() == Some(&0) || !path.contains(&0) {
        return None;
    }
    let mut id = [0u16; 256];
    let mut size = size_of_val(&id) as u32;
    let (mut ty, mut node) = (0, 0);
    // SAFETY: terminated interface, bounded instance ID and local output words.
    unsafe {
        if CM_Get_Device_Interface_PropertyW(
            path.as_ptr(),
            &DEVPKEY_Device_InstanceId,
            &mut ty,
            id.as_mut_ptr().cast(),
            &mut size,
            0,
        ) != CR_SUCCESS
            || ty != DEVPROP_TYPE_STRING
            || id[0] == 0
            || !id.contains(&0)
            || CM_Locate_DevNodeW(&mut node, id.as_ptr(), 0) != CR_SUCCESS
        {
            return None;
        }
    }
    Some(node)
}

fn property(node: u32, key: &DEVPROPKEY) -> Option<u32> {
    let (mut value, mut ty, mut size) = (0u32, 0, 4);
    // SAFETY: only accept a complete 32-bit property from this node.
    let ok = unsafe {
        CM_Get_DevNode_PropertyW(node, key, &mut ty, (&raw mut value).cast(), &mut size, 0)
    };
    (ok == CR_SUCCESS && ty == DEVPROP_TYPE_UINT32 && size == 4).then_some(value)
}

fn mode(generation: Option<u32>, width: Option<u32>) -> Option<(u32, u32)> {
    Some((
        generation.filter(|g| (1..=7).contains(g))?,
        width.filter(|w| (1..=32).contains(w))?,
    ))
}

pub(super) fn current(node: u32) -> Option<(u32, u32)> {
    mode(
        property(node, &DEVPKEY_PciDevice_CurrentLinkSpeed),
        property(node, &DEVPKEY_PciDevice_CurrentLinkWidth),
    )
}

// A laptop may present on a different adapter. Follow the D3D12 device
// directly, without guessing from a monitor, model or enumeration order.
fn adapter_node(luid: LUID) -> Option<u32> {
    let mut name = DISPLAYCONFIG_ADAPTER_NAME::default();
    name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_ADAPTER_NAME;
    name.header.size = size_of_val(&name) as u32;
    name.header.adapterId = luid;
    // SAFETY: the header starts a writable packet of its declared size and type.
    if unsafe { DisplayConfigGetDeviceInfo((&raw mut name).cast()) } != 0 {
        return None;
    }
    interface_node(&name.adapterDevicePath)
}

fn label(link: Option<(u32, u32)>) -> String {
    match link {
        Some((generation, width)) => format!("Gen{generation}x{width}"),
        None => "unknown".into(),
    }
}

pub(super) fn gpu() -> (String, String) {
    let node = crate::host::host().and_then(|host| {
        // SAFETY: the renderer owns this live D3D12 device.
        let id = unsafe { host.device.GetAdapterLuid() };
        adapter_node(LUID {
            LowPart: id.LowPart,
            HighPart: id.HighPart,
        })
    });
    let maximum = node.and_then(|n| {
        mode(
            property(n, &DEVPKEY_PciDevice_MaxLinkSpeed),
            property(n, &DEVPKEY_PciDevice_MaxLinkWidth),
        )
    });
    (label(node.and_then(current)), label(maximum))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_or_invalid_links_stay_unknown() {
        for pair in [
            (None, Some(16)),
            (Some(4), None),
            (Some(0), Some(8)),
            (Some(5), Some(0)),
            (Some(5), Some(33)),
            (Some(8), Some(16)),
        ] {
            assert_eq!(label(mode(pair.0, pair.1)), "unknown");
        }
        assert_eq!(label(mode(Some(3), Some(8))), "Gen3x8");
        assert_eq!(label(mode(Some(5), Some(16))), "Gen5x16");
    }

    #[test]
    fn invalid_interface_never_selects_a_different_device() {
        assert_eq!(interface_node(&[]), None);
        assert_eq!(interface_node(&[0]), None);
        assert_eq!(interface_node(&[1, 2]), None);
        assert_eq!(
            adapter_node(LUID {
                LowPart: u32::MAX,
                HighPart: -1
            }),
            None
        );
    }
}
