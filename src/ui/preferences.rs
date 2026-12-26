use super::*;
use serde::{Deserialize, Serialize};

/// Device names and recording preferences belong to the machine, not a song.
/// Never persist microphone monitoring, arming actions or plugin approvals.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub(super) struct Preferences {
    pub devices: Settings,
    pub count_in: bool,
    pub quantize: bool,
    pub latency_ms: u32,
    pub monitor_db: f32,
    #[cfg(not(target_arch = "wasm32"))]
    pub recording_backup: bool,
    #[cfg(target_arch = "wasm32")]
    pub web_autosave: bool,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            devices: Settings::default(),
            count_in: true,
            quantize: false,
            latency_ms: 0,
            monitor_db: 0.,
            #[cfg(not(target_arch = "wasm32"))]
            recording_backup: true,
            #[cfg(target_arch = "wasm32")]
            web_autosave: false,
        }
    }
}
impl Preferences {
    fn validated(mut self) -> Self {
        self.latency_ms = self.latency_ms.min(400);
        self.monitor_db = self.monitor_db.clamp(-60., 0.);
        let s = &mut self.devices;
        if !matches!(s.buffer, 0 | 64 | 128 | 256 | 512 | 1024 | 2048) {
            s.buffer = 0;
        }
        s.channel = s.channel.min(63);
        #[cfg(target_arch = "wasm32")]
        {
            // Browsers need a fresh user gesture to request device access.
            s.midi.clear();
            s.output.clear();
            s.input.clear();
            s.buffer = 0;
            s.channel = s.channel.min(1);
        }
        self
    }
    pub fn load() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let bytes = if cfg!(test) {
            None
        } else {
            crate::storage::data_path("Preferences.json").and_then(|path| {
                (std::fs::metadata(&path).ok()?.len() <= 64 * 1024)
                    .then(|| std::fs::read(path).ok())?
            })
        };
        #[cfg(target_arch = "wasm32")]
        let bytes = web_sys::window()
            .and_then(|w| w.local_storage().ok().flatten())
            .and_then(|s| s.get_item("nowdaw.preferences").ok().flatten())
            .map(String::into_bytes);
        bytes
            .and_then(|data| serde_json::from_slice::<Self>(&data).ok())
            .unwrap_or_default()
            .validated()
    }
    pub fn save(&self) -> Result<()> {
        if cfg!(test) {
            return Ok(());
        }
        let json = serde_json::to_string_pretty(&self.clone().validated())?;
        #[cfg(not(target_arch = "wasm32"))]
        {
            use std::io::Write;
            let file = crate::storage::data_path("Preferences.json")
                .context("preferences folder unavailable")?;
            crate::storage::atomic(&file, true, |out| Ok(out.write_all(json.as_bytes())?))
        }
        #[cfg(target_arch = "wasm32")]
        web_sys::window()
            .and_then(|w| w.local_storage().ok().flatten())
            .and_then(|s| s.set_item("nowdaw.preferences", &json).ok())
            .context("browser storage unavailable")
    }
    #[cfg(not(test))]
    pub fn open(&self, p: &Project) -> (Audio, Option<Notice>) {
        match Audio::open(p, self.devices.clone()) {
            Ok(audio) => (audio, None),
            Err(error) => {
                if self.devices != Settings::default()
                    && let Ok(audio) = Audio::open(p, Settings::default())
                {
                    return (
                        audio,
                        Some(Notice {
                            message: format!("Using system output · {error:#}"),
                            when: Instant::now(),
                            error: true,
                        }),
                    );
                }
                (Audio::silent(p, format!("{error:#}")), None)
            }
        }
    }
}
impl Studio {
    pub(super) fn preferences(&self) -> Preferences {
        Preferences {
            devices: self.audio.settings.clone(),
            count_in: self.count_in,
            quantize: self.quantize_record,
            latency_ms: self.latency_ms,
            monitor_db: self.monitor.level_db,
            #[cfg(not(target_arch = "wasm32"))]
            recording_backup: self.journal.enabled,
            #[cfg(target_arch = "wasm32")]
            web_autosave: self.web_autosave,
        }
    }
    pub(super) fn save_preferences(&mut self) {
        if let Err(e) = self.preferences().save() {
            self.error(format!("Settings active for this session · {e:#}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_or_invalid_preferences_fall_back_to_supported_settings() {
        let defaults: Preferences = serde_json::from_str("{}").unwrap();
        assert_eq!(defaults, Preferences::default());
        let mut prefs = Preferences {
            latency_ms: 900,
            quantize: true,
            ..defaults
        };
        prefs.devices.buffer = 777777;
        prefs.devices.channel = usize::MAX;
        let json = serde_json::to_string(&prefs).unwrap();
        let recovered = serde_json::from_str::<Preferences>(&json)
            .unwrap()
            .validated();
        assert_eq!(recovered.latency_ms, 400);
        assert!(recovered.quantize);
        assert_eq!(recovered.devices.channel, 63);
        assert_eq!(recovered.devices.buffer, 0);
    }
}
