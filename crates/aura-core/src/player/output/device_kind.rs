//! What an output device is, as far as the system tells: a USB DAC, the
//! motherboard's own sound, a monitor, Bluetooth, a virtual cable. The first
//! start ranks the outputs by it (the page's first-output.js): a monitor or a
//! virtual cable may claim rates as high as a DAC's.

use serde::Serialize;

use super::DeviceInfo;

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DeviceKind {
    Usb,
    Builtin,
    Display,
    Bluetooth,
    Virtual,
    Other,
}

/// USB vendors whose audio devices sit on the motherboard: ASUS, MSI,
/// Gigabyte, ASRock (a Realtek codec on the board's own USB).
const BOARD_VENDORS: [&str; 4] = ["VID_0B05", "VID_0DB0", "VID_0414", "VID_26CE"];

/// Windows: by the bus that lists the endpoint's device (`enumerator`), the
/// endpoint's form factor (9: a display's audio), its device instance and name.
#[cfg_attr(not(windows), allow(dead_code))]
fn windows_kind(enumerator: &str, form: Option<u32>, instance: &str, name: &str) -> DeviceKind {
    let bus = enumerator.to_ascii_uppercase();
    let inst = instance.to_ascii_uppercase();
    if form == Some(9) {
        return DeviceKind::Display;
    }
    if bus.starts_with("BTH") {
        return DeviceKind::Bluetooth;
    }
    if name.to_ascii_lowercase().contains("realtek") || BOARD_VENDORS.iter().any(|v| inst.contains(v)) {
        return DeviceKind::Builtin;
    }
    // "USB", and the makers' own buses on it ("TUSBAUDIO_ENUM").
    if bus.contains("USB") {
        return DeviceKind::Usb;
    }
    match bus.as_str() {
        "HDAUDIO" | "INTELAUDIO" | "PCI" => DeviceKind::Builtin,
        "ROOT" | "SWD" => DeviceKind::Virtual,
        _ => DeviceKind::Other,
    }
}

/// macOS: by the device's UID and name.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn mac_kind(uid: &str, name: &str) -> DeviceKind {
    let (u, n) = (uid.to_ascii_lowercase(), name.to_ascii_lowercase());
    // "AA-BB-CC-DD-EE-FF:output"
    let mac_address = u.split(':').next().is_some_and(|a| {
        a.len() == 17 && a.split('-').count() == 6 && a.chars().all(|c| c == '-' || c.is_ascii_hexdigit())
    });
    if mac_address {
        DeviceKind::Bluetooth
    } else if u.contains("usb") {
        DeviceKind::Usb
    } else if u.starts_with("builtin") || u.starts_with("applehda") {
        DeviceKind::Builtin
    } else if n.contains("hdmi") || n.contains("displayport") {
        DeviceKind::Display
    } else if ["blackhole", "soundflower", "loopback", "vb-", "aggregate"].iter().any(|w| u.contains(w) || n.contains(w)) {
        DeviceKind::Virtual
    } else {
        DeviceKind::Other
    }
}

/// ALSA: `usb`, whether the card is a USB one; `hw:CARD=Loopback` is virtual.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn alsa_kind(usb: bool, id: &str, name: &str) -> DeviceKind {
    let (i, n) = (id.to_ascii_lowercase(), name.to_ascii_lowercase());
    if usb {
        DeviceKind::Usb
    } else if n.contains("hdmi") || n.contains("displayport") || i.contains("hdmi") {
        DeviceKind::Display
    } else if i.contains("loopback") || i.contains("dummy") {
        DeviceKind::Virtual
    } else {
        // A DAC board on the GPIO pins reads as the computer's own: nothing
        // tells it apart, and its rates are ranked all the same.
        DeviceKind::Other
    }
}

/// The card of "hw:CARD=Mojo2,DEV=0" ("hw:Mojo2,0").
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn alsa_card(id: &str) -> Option<&str> {
    let c = id.split_once(':')?.1.split(',').next()?;
    let c = c.strip_prefix("CARD=").unwrap_or(c);
    (!c.is_empty() && !c.contains(['/', '.'])).then_some(c)
}

#[cfg(windows)]
pub fn kind_of(d: &DeviceInfo) -> DeviceKind {
    // "{0.0.0.00000000}.{guid}": the endpoint's own properties, under its guid.
    let Some(guid) = d.id.rsplit_once('.').map(|(_, g)| g).filter(|g| g.starts_with('{')) else {
        return DeviceKind::Other;
    };
    let key = format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Render\{guid}\Properties");
    let text = |v: &str| reg::text(&key, v).unwrap_or_default();
    windows_kind(
        &text("{a45c254e-df1c-4efd-8020-67d146a850e0},24"),
        reg::dword(&key, "{1da5d803-d492-4edd-8c23-e0c0ffee7f0e},0"),
        &text("{b3f8fa53-0004-438e-9003-51a46e139bfc},2"),
        &d.name,
    )
}

#[cfg(target_os = "macos")]
pub fn kind_of(d: &DeviceInfo) -> DeviceKind {
    mac_kind(&d.id, &d.name)
}

#[cfg(all(not(windows), not(target_os = "macos")))]
pub fn kind_of(d: &DeviceInfo) -> DeviceKind {
    let usb = alsa_card(&d.id).is_some_and(|c| std::path::Path::new("/proc/asound").join(c).join("usbid").exists());
    alsa_kind(usb, &d.id, &d.name)
}

#[cfg(windows)]
mod reg {
    use std::ffi::c_void;
    use std::ptr::null_mut;

    use winapi::um::winreg::{RegGetValueW, HKEY_LOCAL_MACHINE};

    const RRF_RT_REG_SZ: u32 = 0x0000_0002;
    const RRF_RT_REG_DWORD: u32 = 0x0000_0010;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    pub fn text(key: &str, value: &str) -> Option<String> {
        let (k, v) = (wide(key), wide(value));
        let mut buf = [0u16; 512];
        let mut len = std::mem::size_of_val(&buf) as u32;
        // SAFETY: null-terminated strings, the buffer with its size in bytes.
        let r = unsafe {
            RegGetValueW(HKEY_LOCAL_MACHINE, k.as_ptr(), v.as_ptr(), RRF_RT_REG_SZ, null_mut(), buf.as_mut_ptr() as *mut c_void as *mut _, &mut len)
        };
        (r == 0).then(|| String::from_utf16_lossy(&buf).split('\0').next().unwrap_or("").to_string())
    }

    pub fn dword(key: &str, value: &str) -> Option<u32> {
        let (k, v) = (wide(key), wide(value));
        let mut out = 0u32;
        let mut len = 4u32;
        // SAFETY: as above, a four-byte value.
        let r = unsafe {
            RegGetValueW(HKEY_LOCAL_MACHINE, k.as_ptr(), v.as_ptr(), RRF_RT_REG_DWORD, null_mut(), &mut out as *mut u32 as *mut _, &mut len)
        };
        (r == 0).then_some(out)
    }
}

/// One output with what it is and the PCM rates it takes.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ScannedOutput {
    pub id: String,
    pub name: String,
    pub is_default: bool,
    pub kind: DeviceKind,
    /// Of `family::PROBED`, the rates taken; empty: not known (busy, odd).
    pub rates: Vec<u32>,
}

/// The system's outputs with their kinds and rates. Only asks: no stream is
/// opened, nothing sounds. ASIO drivers are left out, as asking one means
/// loading it, and they are listed with their DAC unplugged too.
pub fn scan() -> Result<Vec<ScannedOutput>, String> {
    let out: Vec<ScannedOutput> = super::list_devices()?
        .into_iter()
        .filter(|d| !d.id.starts_with("asio:"))
        .map(|d| ScannedOutput {
            kind: kind_of(&d),
            rates: crate::player::family::taken_rates(&d.id),
            id: d.id,
            name: d.name,
            is_default: d.is_default,
        })
        .collect();
    for o in &out {
        crate::aelog!(
            "[PLAYER] first start, output {:?}: {:?}{}, up to {} Hz",
            o.name, o.kind, if o.is_default { ", the default" } else { "" }, o.rates.iter().max().copied().unwrap_or(0)
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_tells_a_dac_from_the_board_the_monitor_and_a_cable() {
        let k = windows_kind;
        assert_eq!(k("USB", Some(1), r"{1}.USB\VID_20B1&PID_30A0&MI_00\7", "Speakers (AIRPULSE A100)"), DeviceKind::Usb);
        assert_eq!(k("TUSBAUDIO_ENUM", Some(1), r"{1}.TUSBAUDIO_ENUM\VID_152A&PID_8750", "Speakers (Topping USB)"), DeviceKind::Usb);
        // A Realtek codec on the motherboard's own USB.
        assert_eq!(k("USB", Some(3), r"{1}.USB\VID_0B05&PID_1A53&MI_00\6", "Headphones (Realtek USB2.0 Audio)"), DeviceKind::Builtin);
        assert_eq!(k("USB", Some(1), r"{1}.USB\VID_0DB0&PID_1234", "Speakers (USB Audio)"), DeviceKind::Builtin);
        assert_eq!(k("HDAUDIO", Some(9), r"{1}.HDAUDIO\FUNC_01&VEN_10DE", "38GL950G (NVIDIA High Definition Audio)"), DeviceKind::Display);
        assert_eq!(k("HDAUDIO", Some(1), r"{1}.HDAUDIO\FUNC_01", "Speakers"), DeviceKind::Builtin);
        assert_eq!(k("BTHENUM", Some(3), "", "Headphones"), DeviceKind::Bluetooth);
        assert_eq!(k("ROOT", Some(1), r"{1}.ROOT\MEDIA\0001", "Hi-Fi Cable Input"), DeviceKind::Virtual);
        assert_eq!(k("", None, "", "?"), DeviceKind::Other);
    }

    #[test]
    fn mac_and_linux_tell_them_too() {
        assert_eq!(mac_kind("AppleUSBAudioEngine:Topping:D90:1", "D90"), DeviceKind::Usb);
        assert_eq!(mac_kind("RMEUSBDevice-192-73047261", "ADI-2 DAC"), DeviceKind::Usb);
        assert_eq!(mac_kind("BuiltInSpeakerDevice", "MacBook Pro Speakers"), DeviceKind::Builtin);
        assert_eq!(mac_kind("AA-BB-CC-DD-EE-0F:output", "AirPods"), DeviceKind::Bluetooth);
        assert_eq!(mac_kind("BlackHole2ch_UID", "BlackHole 2ch"), DeviceKind::Virtual);
        assert_eq!(alsa_card("hw:CARD=Mojo2,DEV=0"), Some("Mojo2"));
        assert_eq!(alsa_card("hw:Mojo2,0"), Some("Mojo2"));
        assert_eq!(alsa_card("hw:../etc,0"), None);
        assert_eq!(alsa_kind(true, "hw:CARD=Mojo2,DEV=0", "Mojo2"), DeviceKind::Usb);
        assert_eq!(alsa_kind(false, "hw:CARD=vc4hdmi0,DEV=0", "vc4-hdmi-0"), DeviceKind::Display);
        assert_eq!(alsa_kind(false, "hw:CARD=Loopback,DEV=0", "Loopback"), DeviceKind::Virtual);
    }

    /// What this machine's outputs are (nothing opened; the default is not asked its rates).
    #[test]
    #[ignore = "reads this machine's outputs"]
    fn this_machine() {
        for d in super::super::list_devices().unwrap() {
            if d.id.starts_with("asio:") {
                continue;
            }
            let rates = if d.is_default {
                "the default: not asked".to_string()
            } else {
                format!("{:?}", super::super::probe_formats(Some(&d.id), &crate::player::family::PROBED))
            };
            println!("{} | {:?} | {rates}", d.name, kind_of(&d));
        }
    }
}
