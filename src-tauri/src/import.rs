//! Reads the official PCPanel app's save.json into CamPanel profiles.

use crate::config::{default_knobs, Action, Curve, Knob, MediaKey, Profile, Target, KNOBS};
use serde_json::Value;
use std::path::PathBuf;

pub fn pcpanel_save_path() -> Option<PathBuf> {
    let p = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("PCPanel Software").join("save.json");
    p.exists().then_some(p)
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect())
        .unwrap_or_default()
}

fn dial_target(entry: &[String]) -> Target {
    let kind = entry.first().map(String::as_str).unwrap_or("");
    let args = &entry[entry.len().min(1)..];
    match kind {
        "app_volume" => Target::Apps {
            apps: args.iter().filter(|a| a.to_lowercase().ends_with(".exe")).map(|a| a.to_lowercase()).collect(),
        },
        "focus_volume" => Target::Focused,
        "device" | "device_volume" => {
            let id = args.first().filter(|a| !a.is_empty()).cloned();
            if id.as_deref().is_some_and(|i| i.starts_with("{0.0.1.")) {
                Target::Mic { device: id }
            } else {
                Target::Master { device: id }
            }
        }
        _ => Target::None,
    }
}

fn button_action(entry: &[String], profiles: &[(String, String)]) -> Action {
    let kind = entry.first().map(String::as_str).unwrap_or("");
    let arg = entry.get(1).cloned().unwrap_or_default();
    match kind {
        "media" => Action::Media {
            key: match arg.as_str() {
                "media2" => MediaKey::Stop,
                "media3" => MediaKey::Previous,
                "media4" => MediaKey::Next,
                _ => MediaKey::PlayPause,
            },
        },
        "mute_app" | "mute_device" | "mute" => Action::Mute,
        "keystroke" if !arg.is_empty() => Action::Keys { combo: arg },
        "shortcut" if !arg.is_empty() => Action::Launch { path: arg, args: String::new() },
        "profile" => match profiles.iter().find(|(_, name)| *name == arg) {
            Some((id, _)) => Action::Profile { id: id.clone() },
            None => Action::NextProfile,
        },
        _ => Action::None,
    }
}

fn slug(name: &str) -> String {
    let s: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    s.trim_matches('-').to_string()
}

/// Converts every profile of the first device in a PCPanel save.json, and returns which one was active.
pub fn import(text: &str) -> Result<(Vec<Profile>, Option<String>), String> {
    let root: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| format!("Not a PCPanel save file: {e}"))?;
    let device = root
        .get("devices")
        .and_then(Value::as_object)
        .and_then(|d| d.values().next())
        .ok_or("The save file has no devices")?;
    let raw = device.get("profiles").and_then(Value::as_array).cloned().unwrap_or_default();
    let names: Vec<(String, String)> = raw
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let name = p.get("name").and_then(Value::as_str).unwrap_or("Profile").to_string();
            (format!("pcpanel-{}-{}", slug(&name), i + 1), name)
        })
        .collect();
    let defaults = default_knobs();
    let mut out = vec![];
    for (p, (id, name)) in raw.iter().zip(&names) {
        let dials: Vec<Vec<String>> = p.get("dialData").and_then(Value::as_array).map(|a| a.iter().map(strs).collect()).unwrap_or_default();
        let buttons: Vec<Vec<String>> = p.get("buttonData").and_then(Value::as_array).map(|a| a.iter().map(strs).collect()).unwrap_or_default();
        let settings = p.get("knobSettings").and_then(Value::as_array).cloned().unwrap_or_default();
        let lights = p.pointer("/lightingConfig/knobConfigs").and_then(Value::as_array).cloned().unwrap_or_default();
        let mut knobs = vec![];
        for i in 0..KNOBS {
            let mut k = Knob {
                target: dials.get(i).map(|d| dial_target(d)).unwrap_or_default(),
                press: buttons.get(i).map(|b| button_action(b, &names)).unwrap_or_default(),
                color: defaults[i].color.clone(),
                ..Knob::default()
            };
            if let Some(c) = lights.get(i).and_then(|l| l.get("color1")).and_then(Value::as_str) {
                if crate::config::parse_color(c).is_some() {
                    k.color = c.to_lowercase();
                }
            }
            if let Some(s) = settings.get(i) {
                k.min = s.get("minTrim").and_then(Value::as_u64).unwrap_or(0).min(100) as u8;
                k.max = s.get("maxTrim").and_then(Value::as_u64).unwrap_or(100).min(100) as u8;
                if s.get("logarithmic").and_then(Value::as_bool) == Some(true) {
                    k.curve = Curve::Fine;
                }
            }
            knobs.push(k);
        }
        out.push(Profile { id: id.clone(), name: name.clone(), knobs, auto_apps: vec![] });
    }
    if out.is_empty() {
        return Err("The save file has no profiles".into());
    }
    let current = device.get("currentProfile").and_then(Value::as_str);
    let active = current.and_then(|c| names.iter().find(|(_, n)| n == c)).map(|(id, _)| id.clone());
    Ok((out, active))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAVE: &str = r##"{"devices":{"204137424B56":{"displayName":"pcpanel1","profiles":[{"name":"profile1",
      "buttonData":[["media","media1"],["mute_app","","toggle"],["mute_app","","toggle"],["media","media1"]],
      "dialData":[["app_volume","Spotify.exe","","",null],["app_volume","Discord.exe","","",null],
                  ["app_volume","firefox.exe","","",null],["app_volume","Plex.exe","","",null]],
      "knobSettings":[{"minTrim":0,"maxTrim":100,"logarithmic":false},{"minTrim":10,"maxTrim":90,"logarithmic":true},
                      {"minTrim":0,"maxTrim":100,"logarithmic":false},{"minTrim":0,"maxTrim":100,"logarithmic":false}],
      "lightingConfig":{"lightingMode":"CUSTOM","knobConfigs":[{"mode":"STATIC","color1":"#1ca704"},
        {"mode":"STATIC","color1":"#1149f5"},{"mode":"STATIC","color1":"#ff0000"},{"mode":"STATIC","color1":"#ff3d00"}]}}],
      "currentProfile":"profile1"}}}"##;

    #[test]
    fn imports_the_real_save_file_shape() {
        let (profiles, active) = import(SAVE).unwrap();
        assert_eq!(profiles.len(), 1);
        let p = &profiles[0];
        assert_eq!(active.as_deref(), Some(p.id.as_str()));
        assert_eq!(p.name, "profile1");
        assert_eq!(p.knobs[0].target, Target::Apps { apps: vec!["spotify.exe".into()] });
        assert_eq!(p.knobs[3].target, Target::Apps { apps: vec!["plex.exe".into()] });
        assert_eq!(p.knobs[0].press, Action::Media { key: MediaKey::PlayPause });
        assert_eq!(p.knobs[1].press, Action::Mute);
        assert_eq!(p.knobs[0].color, "#1ca704");
        assert_eq!((p.knobs[1].min, p.knobs[1].max, p.knobs[1].curve), (10, 90, Curve::Fine));
    }

    #[test]
    fn rejects_other_json() {
        assert!(import("{}").is_err());
        assert!(import("not json").is_err());
    }
}
