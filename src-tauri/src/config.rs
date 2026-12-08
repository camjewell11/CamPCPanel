//! The saved settings: profiles of four knobs, plus app-wide settings.
//! The UI edits a copy and saves the whole thing back through `save_config`.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

pub const KNOBS: usize = 4;

/// What a knob turns. App ids are lowercase exe names ("spotify.exe");
/// "#system" is the Windows system sounds session.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Target {
    #[default]
    None,
    /// An output device's volume; `device: None` follows the Windows default.
    Master {
        #[serde(default)]
        device: Option<String>,
    },
    /// An input device's volume; `device: None` follows the Windows default.
    Mic {
        #[serde(default)]
        device: Option<String>,
    },
    Apps {
        #[serde(default)]
        apps: Vec<String>,
    },
    /// Whichever app is in the foreground.
    Focused,
    /// Every app with audio except these.
    AllExcept {
        #[serde(default)]
        apps: Vec<String>,
    },
}

impl Target {
    /// The top of a knob's range, in percent: app targets can be boosted to 200%, devices stop at 100%.
    pub fn max_level(&self) -> u8 {
        match self {
            Target::Apps { .. } | Target::Focused | Target::AllExcept { .. } => 200,
            Target::None | Target::Master { .. } | Target::Mic { .. } => 100,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MediaKey {
    #[default]
    PlayPause,
    Next,
    Previous,
    Stop,
}

/// What a knob's button does on a press or a hold.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Action {
    #[default]
    None,
    /// Toggle mute on whatever this knob controls.
    Mute,
    Media {
        #[serde(default)]
        key: MediaKey,
    },
    MuteMic,
    /// Move the Windows default output to the next device in the list (all active devices if empty).
    CycleOutput {
        #[serde(default)]
        devices: Vec<String>,
    },
    SetOutput {
        #[serde(default)]
        device: String,
    },
    NextProfile,
    Profile {
        #[serde(default)]
        id: String,
    },
    Launch {
        #[serde(default)]
        path: String,
        #[serde(default)]
        args: String,
    },
    Keys {
        #[serde(default)]
        combo: String,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Curve {
    #[default]
    Linear,
    /// Finer control near the bottom of the range.
    Fine,
}

/// A knob's range while one output device is the Windows default.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DeviceRange {
    /// The Core Audio endpoint id.
    pub device: String,
    /// The device's name when the range was set, shown while it's unplugged.
    pub name: String,
    pub min: u8,
    pub max: u8,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Knob {
    /// Shown in the UI and overlay; empty means "name it after the target".
    pub label: String,
    pub color: String,
    pub target: Target,
    pub min: u8,
    pub max: u8,
    /// Ranges that replace `min`/`max` while their device is the default output.
    pub ranges: Vec<DeviceRange>,
    pub curve: Curve,
    pub press: Action,
    pub hold: Action,
}

impl Knob {
    /// The (min, max) range in percent while `output` is the default output device.
    pub fn range(&self, output: Option<&str>) -> (u8, u8) {
        output
            .and_then(|o| self.ranges.iter().find(|r| r.device.eq_ignore_ascii_case(o)))
            .map_or((self.min, self.max), |r| (r.min, r.max))
    }
}

impl Default for Knob {
    fn default() -> Self {
        Knob {
            label: String::new(),
            color: "#6c8cff".into(),
            target: Target::None,
            min: 0,
            max: 100,
            ranges: vec![],
            curve: Curve::Linear,
            press: Action::Mute,
            hold: Action::None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub knobs: Vec<Knob>,
    /// Switch to this profile while one of these apps is in the foreground.
    pub auto_apps: Vec<String>,
}

impl Default for Profile {
    fn default() -> Self {
        Profile { id: "default".into(), name: "Default".into(), knobs: default_knobs(), auto_apps: vec![] }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OverlayPosition {
    #[default]
    BottomCenter,
    TopCenter,
    BottomRight,
    TopRight,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub overlay: bool,
    pub overlay_position: OverlayPosition,
    /// Ring brightness, 0 to 100.
    pub brightness: u8,
    /// Set an app's volume to its knob's position when the app starts playing.
    pub sync_new_apps: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { overlay: true, overlay_position: OverlayPosition::BottomCenter, brightness: 100, sync_new_apps: true }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub version: u32,
    pub profiles: Vec<Profile>,
    /// The profile picked by hand; auto-switching returns to it.
    pub active_profile: String,
    pub settings: Settings,
}

impl Default for Config {
    fn default() -> Self {
        Config { version: 1, profiles: vec![Profile::default()], active_profile: "default".into(), settings: Settings::default() }
    }
}

pub fn default_knobs() -> Vec<Knob> {
    vec![
        Knob { color: "#3ddc84".into(), target: Target::Master { device: None }, ..Knob::default() },
        Knob { color: "#5b8cff".into(), target: Target::Focused, ..Knob::default() },
        Knob { color: "#ff5c7a".into(), target: Target::Apps { apps: vec![] }, ..Knob::default() },
        Knob { color: "#ffb020".into(), target: Target::Mic { device: None }, ..Knob::default() },
    ]
}

impl Config {
    /// Repairs anything a hand edit or an older version could leave out.
    pub fn normalize(&mut self) {
        if self.profiles.is_empty() {
            self.profiles.push(Profile::default());
        }
        let mut seen = std::collections::HashSet::new();
        for (i, p) in self.profiles.iter_mut().enumerate() {
            if p.id.is_empty() || !seen.insert(p.id.clone()) {
                p.id = format!("profile-{}", i + 1);
                seen.insert(p.id.clone());
            }
            if p.name.trim().is_empty() {
                p.name = format!("Profile {}", i + 1);
            }
            p.knobs.truncate(KNOBS);
            while p.knobs.len() < KNOBS {
                p.knobs.push(Knob::default());
            }
            for k in &mut p.knobs {
                let cap = k.target.max_level();
                k.max = k.max.min(cap);
                k.min = k.min.min(k.max);
                let mut seen = Vec::<String>::new();
                k.ranges.retain(|r| {
                    let id = r.device.to_lowercase();
                    !id.is_empty() && !seen.contains(&id) && {
                        seen.push(id);
                        true
                    }
                });
                for r in &mut k.ranges {
                    r.max = r.max.min(cap);
                    r.min = r.min.min(r.max);
                }
                if parse_color(&k.color).is_none() {
                    k.color = "#6c8cff".into();
                }
                normalize_apps(&mut k.target);
            }
            p.auto_apps = p.auto_apps.iter().map(|a| a.trim().to_lowercase()).filter(|a| !a.is_empty()).collect();
        }
        if !self.profiles.iter().any(|p| p.id == self.active_profile) {
            self.active_profile = self.profiles[0].id.clone();
        }
        self.settings.brightness = self.settings.brightness.min(100);
    }

    pub fn profile(&self, id: &str) -> &Profile {
        self.profiles.iter().find(|p| p.id == id).unwrap_or(&self.profiles[0])
    }
}

fn normalize_apps(t: &mut Target) {
    if let Target::Apps { apps } | Target::AllExcept { apps } = t {
        let mut out: Vec<String> = Vec::new();
        for a in apps.iter() {
            let a = a.trim().to_lowercase();
            if !a.is_empty() && !out.contains(&a) {
                out.push(a);
            }
        }
        *apps = out;
    }
}

/// "#rrggbb" to its three bytes.
pub fn parse_color(s: &str) -> Option<[u8; 3]> {
    let h = s.strip_prefix('#')?;
    if h.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

/// Loads and saves config.json. Writes go through a temp file so a crash can't leave half a file.
pub struct Store {
    path: PathBuf,
    pub config: RwLock<Config>,
}

impl Store {
    pub fn open(dir: &Path) -> (Store, bool) {
        let path = dir.join("config.json");
        let (mut config, existed) = match fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<Config>(text.trim_start_matches('\u{feff}')) {
                Ok(c) => (c, true),
                Err(e) => {
                    crate::log!("config.json is unreadable ({e}); keeping a copy and starting fresh");
                    let _ = fs::copy(&path, dir.join("config.broken.json"));
                    (Config::default(), true)
                }
            },
            Err(_) => (Config::default(), false),
        };
        config.normalize();
        (Store { path, config: RwLock::new(config) }, existed)
    }

    pub fn get(&self) -> Config {
        self.config.read().unwrap().clone()
    }

    pub fn set(&self, mut config: Config) -> Config {
        config.normalize();
        *self.config.write().unwrap() = config.clone();
        self.save();
        config
    }

    pub fn save(&self) {
        let text = serde_json::to_string_pretty(&*self.config.read().unwrap()).unwrap();
        let tmp = self.path.with_extension("json.tmp");
        if let Err(e) = fs::write(&tmp, text).and_then(|_| fs::rename(&tmp, &self.path)) {
            crate::log!("could not save config: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_json() {
        let mut c = Config::default();
        c.profiles[0].knobs[2].target = Target::AllExcept { apps: vec!["discord.exe".into()] };
        c.profiles[0].knobs[1].press = Action::Media { key: MediaKey::Next };
        c.profiles[0].knobs[3].hold = Action::Keys { combo: "Ctrl+Shift+M".into() };
        let text = serde_json::to_string(&c).unwrap();
        assert!(text.contains(r#""kind":"allExcept""#));
        assert!(text.contains(r#""activeProfile""#));
        let back: Config = serde_json::from_str(&text).unwrap();
        assert_eq!(back, c);
    }

    #[test]
    fn normalize_repairs_partial_config() {
        let mut c: Config = serde_json::from_str(
            r##"{"profiles":[{"name":"","knobs":[{"color":"red","min":80,"max":40,
                "target":{"kind":"apps","apps":[" Spotify.EXE ","spotify.exe",""]}}]}],
              "activeProfile":"missing"}"##,
        )
        .unwrap();
        c.normalize();
        let p = &c.profiles[0];
        assert_eq!(p.knobs.len(), KNOBS);
        assert_eq!(p.name, "Profile 1");
        assert_eq!(c.active_profile, p.id);
        assert_eq!(p.knobs[0].color, "#6c8cff");
        assert_eq!((p.knobs[0].min, p.knobs[0].max), (40, 40));
        assert_eq!(p.knobs[0].target, Target::Apps { apps: vec!["spotify.exe".into()] });
    }

    #[test]
    fn caps_range_by_target() {
        let mut c = Config::default();
        c.normalize();
        let k = &mut c.profiles[0].knobs;
        k[0].target = Target::Apps { apps: vec!["marquee.exe".into()] };
        k[0].max = 250;
        k[1].target = Target::Master { device: None };
        k[1].max = 160;
        c.normalize();
        let k = &c.profiles[0].knobs;
        assert_eq!((k[0].max, k[1].max), (200, 100));
    }

    #[test]
    fn picks_range_by_output_device() {
        let mut c = Config::default();
        let k = &mut c.profiles[0].knobs[2];
        k.target = Target::Apps { apps: vec!["spotify.exe".into()] };
        k.max = 150;
        let r = |device: &str, max| DeviceRange { device: device.into(), name: String::new(), min: 0, max };
        k.ranges = vec![r("{0.0.0}.{AA}", 250), r("{0.0.0}.{aa}", 120), r("", 90), r("{0.0.0}.{bb}", 120)];
        c.normalize();
        let k = &c.profiles[0].knobs[2];
        assert_eq!(k.ranges.len(), 2, "drops duplicates and blank ids");
        assert_eq!(k.range(Some("{0.0.0}.{aa}")), (0, 200), "caps at the target's limit");
        assert_eq!(k.range(Some("{0.0.0}.{BB}")), (0, 120), "matches ids in any case");
        assert_eq!(k.range(Some("{0.0.0}.{cc}")), (0, 150));
        assert_eq!(k.range(None), (0, 150));
    }

    #[test]
    fn parses_colors() {
        assert_eq!(parse_color("#1ca704"), Some([0x1c, 0xa7, 0x04]));
        assert_eq!(parse_color("1ca704"), None);
        assert_eq!(parse_color("#12345"), None);
    }
}
