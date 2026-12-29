use std::io;
use std::path::{Path, PathBuf};

use chrono::{DateTime, FixedOffset};
use serde::{Deserialize, Serialize};

pub const DEFAULT_INTERVAL_MINUTES: u32 = 30;
pub const INTERVAL_MIN: u32 = 1;
pub const INTERVAL_MAX: u32 = 1440;
/// Границы масштаба мордашки и окна новостей.
pub const SCALE_MIN: f32 = 0.6;
pub const SCALE_MAX: f32 = 2.0;

/// Всё, что приложение помнит между запусками.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub interval_minutes: u32,
    pub position: Option<Position>,
    /// Куда пользователь перетащил окно новостей (сбрасывается при переезде мордашки).
    pub bubble_position: Option<Position>,
    /// Куда пользователь перетащил окно настроек.
    pub settings_position: Option<Position>,
    pub autostart: bool,
    /// Стеклянная тема: подложки просвечивают. Выключено — сплошная чёрная.
    pub glass: bool,
    /// Небольшие орочьи клыки у рта.
    pub tusks: bool,
    pub mascot_scale: f32,
    pub bubble_scale: f32,
    /// Через сколько секунд без новостей скрыть мордашку (0 — никогда).
    pub hide_after_seconds: u32,
    /// Через сколько секунд скрывать окно новостей (0 — не скрывать).
    pub bubble_seconds: u32,
    pub last_shown: Option<LastShown>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            interval_minutes: DEFAULT_INTERVAL_MINUTES,
            position: None,
            bubble_position: None,
            settings_position: None,
            autostart: false,
            glass: true,
            tusks: false,
            mascot_scale: 1.0,
            bubble_scale: 1.0,
            hide_after_seconds: 0,
            bubble_seconds: 20,
            last_shown: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuietHours {
    pub enabled: bool,
    #[serde(with = "hhmm")]
    pub from_minutes: u16,
    #[serde(with = "hhmm")]
    pub to_minutes: u16,
}

impl Default for QuietHours {
    fn default() -> Self {
        Self {
            enabled: true,
            from_minutes: 23 * 60,
            to_minutes: 9 * 60,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Position {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LastShown {
    pub guid: String,
    pub published: DateTime<FixedOffset>,
}

impl Config {
    /// Каталог данных: `MORDA_WOW_DATA_DIR` (для тестов и отладки), иначе `%APPDATA%\MordaWow`,
    /// а если запись туда недоступна — папка рядом с exe.
    pub fn dir() -> PathBuf {
        if let Some(custom) = std::env::var_os("MORDA_WOW_DATA_DIR") {
            return PathBuf::from(custom);
        }
        let mut candidates = Vec::new();
        if let Some(appdata) = std::env::var_os("APPDATA") {
            let appdata = PathBuf::from(appdata);
            migrate_legacy_dir(&appdata);
            candidates.push(appdata.join("MordaWow"));
        }
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            candidates.push(PathBuf::from(profile).join(".morda-wow").join("MordaWow"));
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(folder) = exe.parent() {
                candidates.push(folder.to_path_buf());
            }
        }
        match candidates.into_iter().find(|path| is_writable(path)) {
            Some(path) => path,
            None => std::env::temp_dir().join("MordaWow"),
        }
    }

    /// `%APPDATA%\MordaWow\config.json`, с запасным путём, если переменной нет.
    pub fn path() -> PathBuf {
        Config::dir().join("config.json")
    }

    /// Никогда не паникует: любая проблема — значения по умолчанию.
    pub fn load(path: &Path) -> Config {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str::<Config>(text.trim_start_matches('\u{feff}'))
                .map(Config::normalized)
                .unwrap_or_default(),
            Err(_) => Config::default(),
        }
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, path)
    }

    pub fn normalized(mut self) -> Config {
        self.interval_minutes = self.interval_minutes.clamp(INTERVAL_MIN, INTERVAL_MAX);
        self.hide_after_seconds = self.hide_after_seconds.min(86_400);
        self.bubble_seconds = self.bubble_seconds.min(600);
        self.mascot_scale = clamp_scale(self.mascot_scale);
        self.bubble_scale = clamp_scale(self.bubble_scale);
        self
    }
}

fn clamp_scale(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(SCALE_MIN, SCALE_MAX)
    } else {
        1.0
    }
}

/// Переносит настройки прежней версии (`%APPDATA%\Morda`) в `MordaWow`.
/// Если перенести папку целиком не вышло — хотя бы копирует конфиг.
fn migrate_legacy_dir(appdata: &Path) {
    let old = appdata.join("Morda");
    let new = appdata.join("MordaWow");
    if new.exists() || !old.exists() {
        return;
    }
    if std::fs::rename(&old, &new).is_ok() {
        return;
    }
    if let Ok(config) = std::fs::read(old.join("config.json")) {
        let _ = std::fs::create_dir_all(&new);
        let _ = std::fs::write(new.join("config.json"), config);
    }
}

/// Можно ли писать в каталог (создав его при необходимости).
fn is_writable(path: &Path) -> bool {
    probe_writable(path).is_ok()
}

fn probe_writable(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(path)?;
    let probe = path.join(".write-probe");
    std::fs::write(&probe, b"1")?;
    let _ = std::fs::remove_file(&probe);
    Ok(())
}

/// Минуты суток в строку «ЧЧ:ММ», минуты суток в JSON — строкой «ЧЧ:ММ»,
/// чтобы файл можно было править руками.
mod hhmm {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn parse(text: &str) -> Option<u16> {
        let (hours, minutes) = text.split_once(':')?;
        let hours: u16 = hours.trim().parse().ok()?;
        let minutes: u16 = minutes.trim().parse().ok()?;
        if hours > 23 || minutes > 59 {
            return None;
        }
        Some(hours * 60 + minutes)
    }

    pub fn format(minutes: u16) -> String {
        format!("{:02}:{:02}", (minutes / 60) % 24, minutes % 60)
    }

    pub fn serialize<S: Serializer>(value: &u16, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&format(*value))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u16, D::Error> {
        let text = String::deserialize(deserializer)?;
        parse(&text).ok_or_else(|| {
            serde::de::Error::custom(format!("ожидалось время ЧЧ:ММ, получено «{text}»"))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test-tmp")
            .join(format!("cfg-{}-{}", std::process::id(), name));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("config.json")
    }

    #[test]
    fn missing_file_gives_defaults() {
        let path = tmp("missing");
        let _ = std::fs::remove_file(&path);
        let config = Config::load(&path);
        assert_eq!(config.interval_minutes, 30);
        assert_eq!(config.hide_after_seconds, 0);
        assert!(config.position.is_none());
        assert!(config.last_shown.is_none());
    }

    #[test]
    fn corrupt_json_gives_defaults_and_does_not_panic() {
        let path = tmp("corrupt");
        std::fs::write(&path, "{ nope").unwrap();
        assert_eq!(Config::load(&path).interval_minutes, 30);
    }

    #[test]
    fn roundtrip_keeps_settings() {
        let path = tmp("roundtrip");
        let config = Config {
            interval_minutes: 45,
            hide_after_seconds: 900,
            last_shown: Some(LastShown {
                guid: "g1".into(),
                published: DateTime::parse_from_rfc3339("2026-11-29T23:32:04+03:00").unwrap(),
            }),
            ..Default::default()
        };
        config.save(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("\"hide_after_seconds\": 900"),
            "текст: {text}"
        );
        assert_eq!(Config::load(&path), config);
    }

    #[test]
    fn interval_is_clamped() {
        let zero = Config {
            interval_minutes: 0,
            ..Default::default()
        };
        assert_eq!(zero.normalized().interval_minutes, 1);
        let huge = Config {
            interval_minutes: 99999,
            ..Default::default()
        };
        assert_eq!(huge.normalized().interval_minutes, 1440);
    }

    #[test]
    fn save_creates_missing_directory() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test-tmp")
            .join(format!("newdir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("nested").join("config.json");
        Config::default().save(&path).unwrap();
        assert!(path.exists());
    }

    #[test]
    fn bom_in_config_does_not_reset_settings() {
        let path = tmp("bom");
        std::fs::write(&path, "\u{feff}{\"mascot_scale\":1.5}").unwrap();
        let parsed = Config::load(&path);
        assert_eq!(parsed.mascot_scale, 1.5, "BOM не должен обнулять настройки");
        assert_eq!(parsed.interval_minutes, 30);
    }

    #[test]
    fn scales_parse_from_partial_json() {
        let parsed: Config = serde_json::from_str(r#"{"mascot_scale":1.5,"bubble_scale":1.3}"#)
            .expect("частичный JSON должен разбираться");
        assert_eq!(parsed.mascot_scale, 1.5);
        assert_eq!(parsed.bubble_scale, 1.3);
        assert_eq!(parsed.interval_minutes, 30);
    }

    #[test]
    fn hhmm_parses_and_formats() {
        assert_eq!(hhmm::parse("09:00"), Some(540));
        assert_eq!(hhmm::parse("23:59"), Some(1439));
        assert_eq!(hhmm::parse(" 7:05 "), Some(425));
        assert_eq!(hhmm::parse("24:00"), None);
        assert_eq!(hhmm::parse("мусор"), None);
        assert_eq!(hhmm::format(540), "09:00");
        assert_eq!(hhmm::format(1439), "23:59");
    }
}
