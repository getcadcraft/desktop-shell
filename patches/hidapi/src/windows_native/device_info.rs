use crate::windows_native::dev_node::DevNode;
use crate::windows_native::error::WinResult;
use crate::windows_native::hid::{get_hid_attributes, PreparsedData};
use crate::windows_native::interfaces::Interface;
use crate::windows_native::string::{U16Str, U16String, U16StringList};
use crate::windows_native::types::{Handle, InternalBusType};
use crate::{BusType, DeviceInfo, WcharString};
use std::ffi::{c_void, CString};
use std::mem::{size_of, zeroed};
use windows_sys::core::GUID;
use windows_sys::Win32::Devices::HumanInterfaceDevice::{
    HidD_GetManufacturerString, HidD_GetProductString, HidD_GetSerialNumberString,
};
use windows_sys::Win32::Devices::Properties::{
    DEVPKEY_Device_CompatibleIds, DEVPKEY_Device_HardwareIds, DEVPKEY_Device_InstanceId,
    DEVPKEY_Device_Manufacturer, DEVPKEY_NAME,
};
use windows_sys::Win32::Foundation::{HANDLE, PROPERTYKEY};

// These constants are only part of the heavyweight `windows` and not `windows-sys`,
// so we manually define them here.
#[allow(nonstandard_style)]
const PKEY_DeviceInterface_Bluetooth_DeviceAddress: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x2bd67d8b_8beb_48d5_87e0_6cda3428040a),
    pid: 1,
};
#[allow(nonstandard_style)]
const PKEY_DeviceInterface_Bluetooth_Manufacturer: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x2bd67d8b_8beb_48d5_87e0_6cda3428040a),
    pid: 4,
};
#[allow(nonstandard_style)]
const PKEY_DeviceInterface_Bluetooth_ModelNumber: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x2bd67d8b_8beb_48d5_87e0_6cda3428040a),
    pid: 5,
};

fn read_string(
    func: unsafe extern "system" fn(HANDLE, *mut c_void, u32) -> bool,
    handle: &Handle,
) -> WcharString {
    // Return empty string on failure to match the c implementation
    let mut string = [0u16; 256];
    if unsafe {
        func(
            handle.as_raw(),
            string.as_mut_ptr() as _,
            (size_of::<u16>() * string.len()) as u32,
        )
    } {
        // CadCraft patch: a string that fills the whole buffer comes back without its null; cut it at the last place (as the
        // C library does) instead of panicking in from_slice ("Slice is not null terminated").
        if let Some(last) = string.last_mut() {
            *last = 0;
        }
        U16Str::from_slice_list(&string)
            .map(WcharString::from)
            .next()
            .unwrap_or_else(|| WcharString::String(String::new()))
    } else {
        // WcharString::None
        WcharString::String(String::new())
    }
}

pub fn get_device_info(path: &U16Str, handle: &Handle) -> DeviceInfo {
    let attrib = get_hid_attributes(handle);
    let caps = PreparsedData::load(handle)
        .and_then(|data| data.get_caps())
        .unwrap_or(unsafe { zeroed() });
    let mut dev = DeviceInfo {
        path: CString::new(path.to_string()).unwrap(),
        vendor_id: attrib.VendorID,
        product_id: attrib.ProductID,
        serial_number: read_string(HidD_GetSerialNumberString, handle),
        release_number: attrib.VersionNumber,
        manufacturer_string: read_string(HidD_GetManufacturerString, handle),
        product_string: read_string(HidD_GetProductString, handle),
        usage_page: caps.UsagePage,
        usage: caps.Usage,
        interface_number: -1,
        bus_type: BusType::Unknown,
    };

    // If this fails just ignore it. The data might be incomplete but at least there is something
    let _ = get_internal_info(path, &mut dev);
    dev
}

fn get_internal_info(interface_path: &U16Str, dev: &mut DeviceInfo) -> WinResult<()> {
    let device_id: U16String = Interface::get_property(interface_path, DEVPKEY_Device_InstanceId)?;

    let dev_node = DevNode::from_device_id(&device_id)?.parent()?;

    let compatible_ids: U16StringList = dev_node.get_property(DEVPKEY_Device_CompatibleIds)?;

    let bus_type = compatible_ids
        .iter()
        .filter_map(|compatible_id| match compatible_id {
            // The hidapi c library uses `contains` instead of `starts_with`,
            // but as far as I can tell `starts_with` is a better choice
            // USB devices
            // https://docs.microsoft.com/windows-hardware/drivers/hid/plug-and-play-support
            // https://docs.microsoft.com/windows-hardware/drivers/install/standard-usb-identifiers
            id if id.starts_with_ignore_case("USB") => Some(InternalBusType::Usb),
            // Bluetooth devices
            // https://docs.microsoft.com/windows-hardware/drivers/bluetooth/installing-a-bluetooth-device
            id if id.starts_with_ignore_case("BTHENUM") => Some(InternalBusType::Bluetooth),
            id if id.starts_with_ignore_case("BTHLEDEVICE") => Some(InternalBusType::BluetoothLE),
            // I2C devices
            // https://docs.microsoft.com/windows-hardware/drivers/hid/plug-and-play-support-and-power-management
            id if id.starts_with_ignore_case("PNP0C50") => Some(InternalBusType::I2c),
            // SPI devices
            // https://docs.microsoft.com/windows-hardware/drivers/hid/plug-and-play-for-spi
            id if id.starts_with_ignore_case("PNP0C51") => Some(InternalBusType::Spi),
            _ => None,
        })
        .next()
        .unwrap_or(InternalBusType::Unknown);
    dev.bus_type = bus_type.into();
    match bus_type {
        InternalBusType::Usb => get_usb_info(dev, dev_node)?,
        InternalBusType::BluetoothLE => get_ble_info(dev, dev_node)?,
        _ => (),
    };

    Ok(())
}

fn get_usb_info(dev: &mut DeviceInfo, mut dev_node: DevNode) -> WinResult<()> {
    let mut device_id: U16String = dev_node.get_property(DEVPKEY_Device_InstanceId)?;

    device_id.make_uppercase_ascii();
    // Check for Xbox Common Controller class (XUSB) device.
    // https://docs.microsoft.com/windows/win32/xinput/directinput-and-xusb-devices
    // https://docs.microsoft.com/windows/win32/xinput/xinput-and-directinput
    //
    if extract_int_token_value(&device_id, "IG_").is_some() {
        dev_node = dev_node.parent()?;
    }

    let mut hardware_ids: U16StringList = dev_node.get_property(DEVPKEY_Device_HardwareIds)?;

    // Get additional information from USB device's Hardware ID
    // https://docs.microsoft.com/windows-hardware/drivers/install/standard-usb-identifiers
    // https://docs.microsoft.com/windows-hardware/drivers/usbcon/enumeration-of-interfaces-not-grouped-in-collections
    //
    for hardware_id in hardware_ids.iter_mut() {
        hardware_id.make_uppercase_ascii();

        if dev.release_number == 0 {
            if let Some(release_number) = extract_int_token_value(hardware_id, "REV_") {
                dev.release_number = release_number as u16;
            }
        }
        if dev.interface_number == -1 {
            if let Some(interface_number) = extract_int_token_value(hardware_id, "MI_") {
                dev.interface_number = interface_number as i32;
            }
        }
    }

    // Try to get USB device manufacturer string if not provided by HidD_GetManufacturerString.
    if dev.manufacturer_string().map_or(true, str::is_empty) {
        if let Ok(manufacturer_string) =
            dev_node.get_property::<U16String>(DEVPKEY_Device_Manufacturer)
        {
            dev.manufacturer_string = (&*manufacturer_string).into();
        }
    }

    // Try to get USB device serial number if not provided by HidD_GetSerialNumberString.
    if dev.serial_number().map_or(true, str::is_empty) {
        let mut usb_dev_node = dev_node;
        if dev.interface_number != -1 {
            // Get devnode parent to reach out composite parent USB device.
            // https://docs.microsoft.com/windows-hardware/drivers/usbcon/enumeration-of-the-composite-parent-device
            usb_dev_node = dev_node.parent()?;
        }

        let device_id: U16String = usb_dev_node.get_property(DEVPKEY_Device_InstanceId)?;

        if let Some(serial) = usb_serial_from_instance_id(&device_id) {
            dev.serial_number = serial.into();
        }
    }

    if dev.interface_number == -1 {
        dev.interface_number = 0;
    }

    Ok(())
}

// CadCraft patch (the same fix as upstream pull request ruabmbua/hidapi-rs#189): 2.6.7 handed `from_slice` a piece of the
// Instance ID whose null had already been cut off, so any USB device that reached this fallback panicked ("Slice is not null
// terminated") and took the whole program with it. The part after the last '\\' of the Instance ID may be the device's
// serial number (https://docs.microsoft.com/windows-hardware/drivers/install/instance-ids); a part with '&' in it is an id
// Windows made up for the bus, not a serial (as in the C library).
fn usb_serial_from_instance_id(device_id: &U16Str) -> Option<&U16Str> {
    let units = device_id.as_slice_with_nul();
    let separator = units.iter().rposition(|&unit| unit == u16::from(b'\\'))?;
    let serial = &units[separator + 1..];
    if serial.len() <= 1 || serial.contains(&u16::from(b'&')) {
        return None;
    }
    U16Str::try_from_slice(serial)
}

/// CadCraft patch: the first string in a buffer a HidD_Get*String call filled (the C library's reading of it).
#[cfg(test)]
fn first_string(mut string: [u16; 256]) -> WcharString {
    if let Some(last) = string.last_mut() {
        *last = 0;
    }
    U16Str::from_slice_list(&string)
        .map(WcharString::from)
        .next()
        .unwrap_or_else(|| WcharString::String(String::new()))
}

// HidD_GetProductString/HidD_GetManufacturerString/HidD_GetSerialNumberString is not working for BLE HID devices
// Request this info via dev node properties instead.
// https://docs.microsoft.com/answers/questions/401236/hidd-getproductstring-with-ble-hid-device.html
fn get_ble_info(dev: &mut DeviceInfo, dev_node: DevNode) -> WinResult<()> {
    if dev.manufacturer_string().map_or(true, str::is_empty) {
        if let Ok(manufacturer_string) =
            dev_node.get_property::<U16String>(PKEY_DeviceInterface_Bluetooth_Manufacturer)
        {
            dev.manufacturer_string = manufacturer_string.into();
        }
    }

    if dev.serial_number().map_or(true, str::is_empty) {
        if let Ok(serial_number) =
            dev_node.get_property::<U16String>(PKEY_DeviceInterface_Bluetooth_DeviceAddress)
        {
            dev.serial_number = serial_number.into();
        }
    }

    if dev.product_string().map_or(true, str::is_empty) {
        let product_string = dev_node
            .get_property::<U16String>(PKEY_DeviceInterface_Bluetooth_ModelNumber)
            .or_else(|_| {
                // Fallback: Get devnode grandparent to reach out Bluetooth LE device node
                dev_node
                    .parent()
                    .and_then(|parent_dev_node| parent_dev_node.get_property(DEVPKEY_NAME))
            });
        if let Ok(product_string) = product_string {
            dev.product_string = product_string.into();
        }
    }

    Ok(())
}

fn extract_int_token_value(u16str: &U16Str, token: &str) -> Option<u32> {
    let start = u16str.find_index(token)? + token.encode_utf16().count();
    char::decode_utf16(u16str.as_slice()[start..].iter().copied())
        .map_while(|c| c.ok().and_then(|c| c.to_digit(16)))
        .reduce(|l, r| l * 16 + r)
}

// CadCraft patch: tests for the two places 2.6.7 panicked while listing devices (suggestion #2170).
#[cfg(test)]
mod cadcraft_tests {
    use super::*;

    fn wide(s: &str) -> U16String {
        U16String::try_from(CString::new(s).unwrap().as_c_str()).unwrap()
    }

    #[test]
    fn usb_serial_after_the_last_backslash() {
        let id = wide(r"USB\VID_1234&PID_5678\Serial123");
        assert_eq!(
            usb_serial_from_instance_id(&id).map(|s| s.to_string()),
            Some("Serial123".to_owned())
        );
    }

    #[test]
    fn bus_made_ids_and_odd_ids_give_no_serial_and_never_panic() {
        for id in [
            r"USB\VID_1234&PID_5678\5&12345678&0&2",
            r"USB\VID_1234&PID_5678\3&12345678&0&",
            r"HID\CONVERTEDDEVICE&COL01\5&2E1B9C4&0&0000&",
            r"USB\VID_1234&PID_5678\",
            "no-instance-component",
            "",
        ] {
            assert!(usb_serial_from_instance_id(&wide(id)).is_none(), "{id}");
        }
    }

    #[test]
    fn a_device_string_that_fills_the_buffer_is_cut_not_a_panic() {
        let full = [u16::from(b'A'); 256];
        match first_string(full) {
            WcharString::String(s) => assert_eq!(s, "A".repeat(255)),
            _ => panic!("expected text"),
        }
        let mut short = [0u16; 256];
        short[..3].copy_from_slice(&[u16::from(b'S'), u16::from(b'y'), u16::from(b'n')]);
        assert!(matches!(first_string(short), WcharString::String(s) if s == "Syn"));
        // not UTF-16 (a lone surrogate): kept raw, as before
        let mut bad = [0u16; 256];
        bad[0] = 0xD800;
        assert!(matches!(first_string(bad), WcharString::Raw(_)));
    }

    #[test]
    fn unterminated_pieces_are_skipped_and_properties_fail_softly() {
        assert!(U16Str::try_from_slice(&[65, 66]).is_none());
        assert!(U16Str::try_from_slice(&[]).is_none());
        assert_eq!(U16Str::try_from_slice(&[65, 0]).map(|s| s.to_string()), Some("A".into()));
        assert_eq!(U16Str::from_slice_list(&[65, 0, 66, 67]).count(), 1);
        use crate::windows_native::types::DeviceProperty;
        let mut p = U16String::create_sized(5); // odd byte count: room for it (3 units), no panic
        assert!(p.validate());
        for i in 0..3 {
            unsafe { *p.as_ptr_mut().cast::<u16>().add(i) = 65 };
        }
        assert!(!p.validate()); // filled to the end, no null: an error for this device, not a panic
        assert!(wide("ok").validate());
        assert!(!U16StringList(vec![65, 0, 66]).validate());
        // not UTF-16: replacement characters, not a panic
        assert_eq!(U16Str::try_from_slice(&[0xD800, 0]).unwrap().to_string(), "\u{FFFD}");
    }
}
