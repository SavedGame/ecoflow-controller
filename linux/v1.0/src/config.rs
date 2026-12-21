//! Конфигурация по стандарту XDG: $XDG_CONFIG_HOME/ecoflow-controller/config.toml
//! (по умолчанию ~/.config/ecoflow-controller/config.toml — НЕ /tmp!).
//! Атомарная запись (.tmp -> rename), без внешних крейтов.

use crate::i18n::Lang;
use crate::log;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

pub const THRESHOLD_PRESETS: &[u8] = &[5, 10, 15, 20, 25, 30];
pub const TIMER_PRESETS: &[u16] = &[15, 30, 60, 120];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CriticalAction {
    NotifyOnly,
    Suspend,
    Hibernate,
    PowerOff,
}

impl CriticalAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotifyOnly => "notify_only",
            Self::Suspend => "suspend",
            Self::Hibernate => "hibernate",
            Self::PowerOff => "poweroff",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "suspend" | "sleep" => Self::Suspend,
            "hibernate" => Self::Hibernate,
            "poweroff" | "shutdown" => Self::PowerOff,
            _ => Self::NotifyOnly,
        }
    }

    pub fn to_index(self) -> usize {
        match self {
            Self::Suspend => 0,
            Self::Hibernate => 1,
            Self::PowerOff => 2,
            Self::NotifyOnly => 3,
        }
    }

    pub fn from_index(idx: usize) -> Self {
        match idx {
            0 => Self::Suspend,
            1 => Self::Hibernate,
            2 => Self::PowerOff,
            _ => Self::NotifyOnly,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StationConfig {
    pub sn: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppConfig {
    pub language: Option<Lang>,
    pub stations: Vec<StationConfig>,
    pub ups_sn: String,
    pub critical_threshold: u8,
    pub critical_timer_sec: u16,
    pub critical_action: CriticalAction,
    pub autostart: bool,
    pub dump_raw_ble: bool,
    pub logging_enabled: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            language: None,
            stations: Vec::new(),
            ups_sn: String::new(),
            critical_threshold: 10,
            critical_timer_sec: 60,
            critical_action: CriticalAction::NotifyOnly,
            autostart: false,
            dump_raw_ble: false,
            logging_enabled: true,
        }
    }
}

impl AppConfig {
    pub fn effective_lang(&self) -> Lang {
        self.language.unwrap_or_else(Lang::detect_system)
    }

    pub fn sanitize(&mut self) {
        self.critical_threshold = self.critical_threshold.clamp(1, 50);
        self.critical_timer_sec = self.critical_timer_sec.clamp(5, 600);
        let mut seen = Vec::new();
        self.stations.retain(|s| {
            let ok = !s.sn.is_empty() && !seen.iter().any(|x: &String| x == &s.sn);
            if ok {
                seen.push(s.sn.clone());
            }
            ok
        });
        if !self.ups_sn.is_empty() && !self.stations.iter().any(|s| s.sn == self.ups_sn) {
            self.ups_sn.clear();
        }
    }

    pub fn add_station(&mut self, sn: &str, name: &str) -> bool {
        if sn.is_empty() || self.stations.iter().any(|s| s.sn == sn) {
            return false;
        }
        self.stations.push(StationConfig {
            sn: sn.to_string(),
            name: if name.trim().is_empty() {
                sn.to_string()
            } else {
                name.trim().to_string()
            },
        });
        true
    }

    /// Удаляет станции по списку SN. Если удалена основная (ДБЖ) — автоматически сбрасывает `ups_sn`.
    pub fn remove_stations(&mut self, sns: &[String]) {
        if sns.is_empty() {
            return;
        }
        self.stations.retain(|s| !sns.iter().any(|r| r == &s.sn));
        self.sanitize();
    }
}

pub fn config_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.trim().is_empty() {
            return PathBuf::from(xdg).join("ecoflow-controller");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        if !home.trim().is_empty() {
            return PathBuf::from(home)
                .join(".config")
                .join("ecoflow-controller");
        }
    }
    PathBuf::from(".config/ecoflow-controller")
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.toml")
}

pub fn load_config() -> AppConfig {
    load_config_from(&config_path())
}

pub fn load_config_from(path: &Path) -> AppConfig {
    if !path.exists() {
        return AppConfig::default();
    }
    match fs::read_to_string(path) {
        Ok(content) => match parse_toml(&content) {
            Ok(mut cfg) => {
                cfg.sanitize();
                cfg
            }
            Err(e) => {
                log::warn(&format!("Config parse failed ({}), using defaults", e));
                AppConfig::default()
            }
        },
        Err(e) => {
            log::warn(&format!("Config read failed ({}), using defaults", e));
            AppConfig::default()
        }
    }
}

pub fn save_config(cfg: &AppConfig) {
    let path = config_path();
    if let Err(e) = save_config_to(&path, cfg) {
        log::err(&format!("Config save failed: {}", e));
    }
}

pub fn save_config_to(path: &Path, cfg: &AppConfig) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create_dir_all: {}", e))?;
    }
    let text = serialize_toml(cfg);
    let tmp = path.with_extension("toml.tmp");
    {
        let mut f = fs::File::create(&tmp).map_err(|e| format!("create tmp: {}", e))?;
        f.write_all(text.as_bytes())
            .map_err(|e| format!("write tmp: {}", e))?;
        let _ = f.sync_all();
    }
    fs::rename(&tmp, path).map_err(|e| format!("rename tmp: {}", e))?;
    Ok(())
}

fn escape_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn unescape_str(raw: &str) -> Result<String, String> {
    let s = raw.trim();
    if !s.starts_with('"') || !s.ends_with('"') || s.len() < 2 {
        return Err(format!("invalid string: {}", s));
    }
    let inner = &s[1..s.len() - 1];
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('\\') => out.push('\\'),
                Some('"') => out.push('"'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some(other) => out.push(other),
                None => return Err("dangling escape".into()),
            }
        } else {
            out.push(ch);
        }
    }
    Ok(out)
}

pub fn serialize_toml(cfg: &AppConfig) -> String {
    let mut out = String::with_capacity(512);
    out.push_str("# EcoFlow Controller v1.0 (Linux)\n");
    if let Some(lang) = cfg.language {
        out.push_str(&format!("language = {}\n", escape_str(lang.code())));
    }
    out.push_str(&format!("ups_sn = {}\n", escape_str(&cfg.ups_sn)));
    out.push_str(&format!("critical_threshold = {}\n", cfg.critical_threshold));
    out.push_str(&format!("critical_timer_sec = {}\n", cfg.critical_timer_sec));
    out.push_str(&format!(
        "critical_action = {}\n",
        escape_str(cfg.critical_action.as_str())
    ));
    out.push_str(&format!("autostart = {}\n", cfg.autostart));
    out.push_str(&format!("dump_raw_ble = {}\n", cfg.dump_raw_ble));
    out.push_str(&format!("logging_enabled = {}\n", cfg.logging_enabled));

    for st in &cfg.stations {
        out.push_str("\n[[stations]]\n");
        out.push_str(&format!("sn = {}\n", escape_str(&st.sn)));
        out.push_str(&format!("name = {}\n", escape_str(&st.name)));
    }
    out
}

pub fn parse_toml(input: &str) -> Result<AppConfig, String> {
    let mut cfg = AppConfig::default();
    let mut in_station = false;
    let mut cur_station: Option<StationConfig> = None;
    let mut parsed_any = false;

    for (line_no, raw_line) in input.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line == "[[stations]]" {
            if let Some(st) = cur_station.take() {
                if !st.sn.is_empty() {
                    cfg.stations.push(st);
                }
            }
            in_station = true;
            cur_station = Some(StationConfig {
                sn: String::new(),
                name: String::new(),
            });
            parsed_any = true;
            continue;
        }
        if line.starts_with('[') {
            return Err(format!("unknown section at line {}", line_no + 1));
        }
        let Some((k, v)) = line.split_once('=') else {
            return Err(format!("missing '=' at line {}", line_no + 1));
        };
        let key = k.trim();
        let val = v.trim();
        parsed_any = true;

        if in_station {
            if let Some(st) = cur_station.as_mut() {
                match key {
                    "sn" => st.sn = unescape_str(val)?,
                    "name" => st.name = unescape_str(val)?,
                    _ => {}
                }
            }
        } else {
            match key {
                "language" => cfg.language = Lang::from_code(&unescape_str(val)?),
                "ups_sn" => cfg.ups_sn = unescape_str(val)?,
                "critical_threshold" => {
                    cfg.critical_threshold = val
                        .parse::<u8>()
                        .map_err(|_| format!("bad u8 at line {}", line_no + 1))?;
                }
                "critical_timer_sec" => {
                    cfg.critical_timer_sec = val
                        .parse::<u16>()
                        .map_err(|_| format!("bad u16 at line {}", line_no + 1))?;
                }
                "critical_action" => {
                    cfg.critical_action = CriticalAction::from_str(&unescape_str(val)?);
                }
                "autostart" => {
                    cfg.autostart = val
                        .parse::<bool>()
                        .map_err(|_| format!("bad bool at line {}", line_no + 1))?;
                }
                "dump_raw_ble" => {
                    cfg.dump_raw_ble = val
                        .parse::<bool>()
                        .map_err(|_| format!("bad bool at line {}", line_no + 1))?;
                }
                "logging_enabled" => {
                    cfg.logging_enabled = val
                        .parse::<bool>()
                        .map_err(|_| format!("bad bool at line {}", line_no + 1))?;
                }
                _ => {}
            }
        }
    }

    if let Some(st) = cur_station.take() {
        if !st.sn.is_empty() {
            cfg.stations.push(st);
        }
    }

    if !parsed_any && !input.trim().is_empty() {
        return Err("empty or invalid config".into());
    }
    Ok(cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_toml() {
        let mut cfg = AppConfig {
            language: Some(Lang::Uk),
            stations: vec![
                StationConfig {
                    sn: "D3N1ZE1BNJ3G0056".into(),
                    name: "DELTA 3".into(),
                },
                StationConfig {
                    sn: "R611ZEB5XECG1532".into(),
                    name: "RIVER 2".into(),
                },
            ],
            ups_sn: "D3N1ZE1BNJ3G0056".into(),
            critical_threshold: 15,
            critical_timer_sec: 120,
            critical_action: CriticalAction::Hibernate,
            autostart: true,
            dump_raw_ble: true,
            logging_enabled: false,
        };
        cfg.sanitize();
        let text = serialize_toml(&cfg);
        let parsed = parse_toml(&text).expect("parse should succeed");
        assert_eq!(cfg, parsed);
    }

    #[test]
    fn corrupt_toml_returns_err() {
        assert!(parse_toml("broken {{{ toml").is_err());
    }

    #[test]
    fn removing_active_ups_resets_to_none() {
        let mut cfg = AppConfig {
            stations: vec![
                StationConfig {
                    sn: "D3N1".into(),
                    name: "DELTA 3".into(),
                },
                StationConfig {
                    sn: "R611".into(),
                    name: "RIVER 2".into(),
                },
            ],
            ups_sn: "D3N1".into(),
            ..Default::default()
        };
        cfg.remove_stations(&["D3N1".to_string()]);
        assert_eq!(cfg.stations.len(), 1);
        assert!(cfg.ups_sn.is_empty());
    }
}
