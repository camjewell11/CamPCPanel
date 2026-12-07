//! The PCPanel Mini over USB HID.
//!
//! Protocol (from the open-source PCPanel software, nvdweem/PCPanel):
//! - reports are 64 bytes; writes carry a leading report id of 0 (65 bytes on the wire)
//! - input `[1, knob, value 0..=255]` is a knob move, `[2, button, 1|0]` a press or release
//! - output `[1]` is the init message sent on connect
//! - output `[6, 2, then 7 bytes per knob: mode 1, r, g, b, 0, 0, 0]` sets each ring to a static colour
//! - the panel can't report what its LEDs show, so lighting is re-sent every few minutes

use crate::engine::Msg;
use hidapi::{HidApi, HidDevice};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub const VID: u16 = 0x0483;
pub const PID_MINI: u16 = 0xA3C4;
const REPORT: usize = 64;
const LIGHTING_REFRESH: Duration = Duration::from_secs(300);
/// Knob values read this soon after connecting are the panel reporting where the knobs sit, not a turn.
const INITIAL_WINDOW: Duration = Duration::from_millis(600);

#[derive(Debug, Clone, PartialEq)]
pub enum HidEvent {
    Connected { serial: String },
    Disconnected,
    Knob { index: usize, value: u8, initial: bool },
    Button { index: usize, pressed: bool },
}

pub fn parse_input(data: &[u8]) -> Option<(u8, usize, u8)> {
    if data.len() < 3 || !(data[0] == 1 || data[0] == 2) || data[1] as usize >= crate::config::KNOBS {
        return None;
    }
    Some((data[0], data[1] as usize, data[2]))
}

/// The per-knob static colour report, with colours scaled by `brightness` (0 to 100).
pub fn lighting_report(colors: &[[u8; 3]], brightness: u8) -> [u8; REPORT] {
    let mut out = [0u8; REPORT];
    out[0] = 6;
    out[1] = 2;
    let scale = |c: u8| ((c as u32 * brightness.min(100) as u32) / 100) as u8;
    for (k, rgb) in colors.iter().take(crate::config::KNOBS).enumerate() {
        let at = 2 + 7 * k;
        out[at] = 1;
        out[at + 1] = scale(rgb[0]);
        out[at + 2] = scale(rgb[1]);
        out[at + 3] = scale(rgb[2]);
    }
    out
}

/// Lighting waiting to go out; the device thread sends the newest one.
#[derive(Default)]
pub struct Lighting {
    frame: Option<[u8; REPORT]>,
    dirty: bool,
}

pub type LightingSlot = Arc<Mutex<Lighting>>;

pub fn set_lighting(slot: &LightingSlot, frame: [u8; REPORT]) {
    let mut l = slot.lock().unwrap();
    if l.frame != Some(frame) {
        l.frame = Some(frame);
        l.dirty = true;
    }
}

pub fn spawn(tx: Sender<Msg>) -> LightingSlot {
    let slot: LightingSlot = Arc::new(Mutex::new(Lighting::default()));
    let lighting = slot.clone();
    thread::Builder::new()
        .name("hid".into())
        .spawn(move || run(tx, lighting))
        .expect("spawn hid thread");
    slot
}

fn run(tx: Sender<Msg>, lighting: LightingSlot) {
    let mut api = loop {
        match HidApi::new() {
            Ok(api) => break api,
            Err(e) => {
                crate::log!("hidapi init failed: {e}");
                thread::sleep(Duration::from_secs(5));
            }
        }
    };
    let mut announced_missing = false;
    loop {
        let _ = api.refresh_devices();
        let found = api
            .device_list()
            .find(|d| d.vendor_id() == VID && d.product_id() == PID_MINI)
            .map(|d| (d.path().to_owned(), d.serial_number().unwrap_or("").to_string()));
        let Some((path, serial)) = found else {
            if !announced_missing {
                crate::log!("no PCPanel Mini found; checking every 2s");
                announced_missing = true;
            }
            thread::sleep(Duration::from_secs(2));
            continue;
        };
        match api.open_path(&path) {
            Ok(dev) => {
                announced_missing = false;
                crate::log!("connected to PCPanel Mini {serial}");
                if tx.send(Msg::Hid(HidEvent::Connected { serial })).is_err() {
                    return;
                }
                session(&dev, &tx, &lighting);
                crate::log!("PCPanel disconnected");
                if tx.send(Msg::Hid(HidEvent::Disconnected)).is_err() {
                    return;
                }
            }
            Err(e) => crate::log!("could not open the PCPanel: {e}"),
        }
        thread::sleep(Duration::from_secs(1));
    }
}

fn write(dev: &HidDevice, payload: &[u8]) -> bool {
    let mut buf = [0u8; REPORT + 1];
    buf[1..1 + payload.len()].copy_from_slice(payload);
    dev.write(&buf).is_ok()
}

/// Talks to one connected panel until it goes away.
fn session(dev: &HidDevice, tx: &Sender<Msg>, lighting: &LightingSlot) {
    if !write(dev, &[1]) {
        return;
    }
    let connected = Instant::now();
    let mut last_light: Option<Instant> = None;
    let mut buf = [0u8; REPORT];
    loop {
        // Lighting: send when changed, after connecting, and every few minutes.
        let frame = {
            let mut l = lighting.lock().unwrap();
            let due = last_light.map_or(true, |t| t.elapsed() >= LIGHTING_REFRESH);
            match l.frame {
                Some(f) if l.dirty || due => {
                    l.dirty = false;
                    Some(f)
                }
                _ => None,
            }
        };
        if let Some(f) = frame {
            if !write(dev, &f) {
                return;
            }
            last_light = Some(Instant::now());
        }

        match dev.read_timeout(&mut buf, 40) {
            Ok(0) => {}
            Ok(n) => {
                let Some((kind, index, value)) = parse_input(&buf[..n]) else { continue };
                let ev = if kind == 1 {
                    HidEvent::Knob { index, value, initial: connected.elapsed() < INITIAL_WINDOW }
                } else {
                    HidEvent::Button { index, pressed: value == 1 }
                };
                if tx.send(Msg::Hid(ev)).is_err() {
                    return;
                }
            }
            Err(_) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_knob_and_button_reports() {
        assert_eq!(parse_input(&[1, 2, 200, 0, 0]), Some((1, 2, 200)));
        assert_eq!(parse_input(&[2, 0, 1]), Some((2, 0, 1)));
        assert_eq!(parse_input(&[1, 4, 10]), None, "knob index out of range");
        assert_eq!(parse_input(&[3, 0, 0]), None, "unknown report type");
        assert_eq!(parse_input(&[1, 0]), None, "short report");
    }

    #[test]
    fn builds_static_lighting_report() {
        let r = lighting_report(&[[0x1c, 0xa7, 0x04], [0x11, 0x49, 0xf5], [255, 0, 0], [255, 0x3d, 0]], 100);
        assert_eq!(&r[..2], &[6, 2]);
        assert_eq!(&r[2..9], &[1, 0x1c, 0xa7, 0x04, 0, 0, 0]);
        assert_eq!(&r[9..16], &[1, 0x11, 0x49, 0xf5, 0, 0, 0]);
        assert_eq!(&r[23..30], &[1, 255, 0x3d, 0, 0, 0, 0]);
        assert!(r[30..].iter().all(|&b| b == 0));
    }

    #[test]
    fn scales_lighting_by_brightness() {
        let r = lighting_report(&[[200, 100, 50]; 4], 50);
        assert_eq!(&r[2..6], &[1, 100, 50, 25]);
        let off = lighting_report(&[[200, 100, 50]; 4], 0);
        assert_eq!(&off[2..6], &[1, 0, 0, 0]);
    }
}
