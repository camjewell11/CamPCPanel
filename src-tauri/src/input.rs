//! Synthesised key presses: media keys and shortcuts like "Ctrl+Shift+M".

use crate::config::MediaKey;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP,
    VIRTUAL_KEY,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    pub vk: u16,
    pub extended: bool,
}

const fn k(vk: u16) -> Key {
    Key { vk, extended: false }
}
const fn ext(vk: u16) -> Key {
    Key { vk, extended: true }
}

fn key_named(name: &str) -> Option<Key> {
    let n = name.trim().to_lowercase();
    let c = n.chars().next()?;
    if n.chars().count() == 1 && (c.is_ascii_alphabetic() || c.is_ascii_digit()) {
        return Some(k(c.to_ascii_uppercase() as u16));
    }
    if let Some(num) = n.strip_prefix('f').and_then(|r| r.parse::<u16>().ok()) {
        if (1..=24).contains(&num) {
            return Some(k(0x70 + num - 1));
        }
    }
    if let Some(num) = n.strip_prefix("num").and_then(|r| r.parse::<u16>().ok()) {
        if num <= 9 {
            return Some(k(0x60 + num));
        }
    }
    Some(match n.as_str() {
        "ctrl" | "control" => k(0x11),
        "shift" => k(0x10),
        "alt" => k(0x12),
        "win" | "windows" | "meta" | "super" | "cmd" => ext(0x5B),
        "enter" | "return" => k(0x0D),
        "esc" | "escape" => k(0x1B),
        "space" => k(0x20),
        "tab" => k(0x09),
        "backspace" => k(0x08),
        "delete" | "del" => ext(0x2E),
        "insert" | "ins" => ext(0x2D),
        "home" => ext(0x24),
        "end" => ext(0x23),
        "pageup" | "pgup" => ext(0x21),
        "pagedown" | "pgdn" => ext(0x22),
        "up" => ext(0x26),
        "down" => ext(0x28),
        "left" => ext(0x25),
        "right" => ext(0x27),
        "printscreen" | "prtsc" => ext(0x2C),
        "pause" => k(0x13),
        "capslock" => k(0x14),
        "numlock" => ext(0x90),
        "scrolllock" => k(0x91),
        "volumeup" => ext(0xAF),
        "volumedown" => ext(0xAE),
        "volumemute" => ext(0xAD),
        "playpause" => ext(0xB3),
        "nexttrack" => ext(0xB0),
        "prevtrack" => ext(0xB1),
        "stop" => ext(0xB2),
        "plus" | "=" => k(0xBB),
        "minus" | "-" => k(0xBD),
        "," | "comma" => k(0xBC),
        "." | "period" => k(0xBE),
        "/" => k(0xBF),
        ";" => k(0xBA),
        "'" => k(0xDE),
        "[" => k(0xDB),
        "]" => k(0xDD),
        "\\" => k(0xDC),
        "`" => k(0xC0),
        _ => return None,
    })
}

/// "Ctrl+Shift+M" → the keys in press order.
pub fn parse_combo(combo: &str) -> Result<Vec<Key>, String> {
    let parts: Vec<&str> = combo.split('+').map(str::trim).collect();
    // "Ctrl++" means Ctrl and the plus key.
    let mut keys = vec![];
    let mut i = 0;
    while i < parts.len() {
        let p = parts[i];
        if p.is_empty() {
            if i + 1 < parts.len() && parts[i + 1].is_empty() {
                keys.push(k(0xBB));
                i += 2;
                continue;
            }
            return Err(format!("\"{combo}\" has an empty key"));
        }
        keys.push(key_named(p).ok_or_else(|| format!("Unknown key \"{p}\""))?);
        i += 1;
    }
    if keys.is_empty() {
        return Err("No keys given".into());
    }
    Ok(keys)
}

fn event(key: Key, up: bool) -> INPUT {
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if key.extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(key.vk), wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    }
}

/// Presses the keys in order, then releases them in reverse.
pub fn send_keys(keys: &[Key]) {
    let mut events: Vec<INPUT> = keys.iter().map(|&k| event(k, false)).collect();
    events.extend(keys.iter().rev().map(|&k| event(k, true)));
    unsafe {
        SendInput(&events, std::mem::size_of::<INPUT>() as i32);
    }
}

pub fn send_combo(combo: &str) {
    match parse_combo(combo) {
        Ok(keys) => send_keys(&keys),
        Err(e) => crate::log!("shortcut not sent: {e}"),
    }
}

pub fn media(key: MediaKey) {
    let vk = match key {
        MediaKey::PlayPause => 0xB3,
        MediaKey::Next => 0xB0,
        MediaKey::Previous => 0xB1,
        MediaKey::Stop => 0xB2,
    };
    send_keys(&[ext(vk)]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_shortcuts() {
        assert_eq!(parse_combo("Ctrl+Shift+M").unwrap(), vec![k(0x11), k(0x10), k(b'M' as u16)]);
        assert_eq!(parse_combo("win + d").unwrap(), vec![ext(0x5B), k(b'D' as u16)]);
        assert_eq!(parse_combo("Alt+F4").unwrap(), vec![k(0x12), k(0x73)]);
        assert_eq!(parse_combo("Ctrl++").unwrap(), vec![k(0x11), k(0xBB)]);
        assert_eq!(parse_combo("num5").unwrap(), vec![k(0x65)]);
        assert!(parse_combo("Ctrl+Banana").is_err());
        assert!(parse_combo("").is_err());
    }
}
