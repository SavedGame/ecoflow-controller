//! Конфигурация в %LOCALAPPDATA%\Temp\ecoflow_v1.toml (без внешних крейтов).
//! При старте обновляется mtime файла; запись атомарная (.tmp -> rename).

use crate::i18n::Lang;
use crate::log;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CriticalAction {
    None,
    Sleep,
    Hibernate,
    Shutdown,
}

impl CriticalAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Sleep => "sleep",
            Self::Hibernate => "hibernate",
            Self::Shutdown => "shutdown",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "sleep" => Self::Sleep,
            "hibernate" => Self::Hibernate,
            "shutdown" => Self::Shutdown,
            _ => Self::None,
        }
    }

    pub fn to_index(self) -> usize {
        match self {
            Self::None => 0,
            Self::Sleep => 1,
            Self::Hibernate => 2,
            Self::Shutdown => 3,
        }
    }

    pub fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Sleep,
            2 => Self::Hibernate,
            3 => Self::Shutdown,
            _ => Self::None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StationConfig {
    pub sn: String,
    pub name: String,
    pub visible: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppConfig {
    pub language: Option<Lang>,
    pub stations: Vec<StationConfig>,
    pub ups_sn: String,
    pub widget_visible: bool,
    pub widget_x: i32,
    pub widget_y: i32,
    pub widget_opacity: u8,
    pub show_clock: bool,
    pub clock_win_accent: bool,
    pub critical_threshold: u8,
    pub critical_timer_sec: u16,
    pub critical_action: CriticalAction,
    pub autostart: bool,
    pub check_updates: bool,
    pub logging_enabled: bool,
    pub skipped_version: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            language: None,
            stations: Vec::new(),
            ups_sn: String::new(),
            widget_visible: false,
            widget_x: 24,
            widget_y: 24,
            widget_opacity: 100,
            show_clock: false,
            clock_win_accent: false,
            critical_threshold: 10,
            critical_timer_sec: 60,
            critical_action: CriticalAction::None,
            autostart: false,
            check_updates: true,
            logging_enabled: true,
            skipped_version: String::new(),
        }
    }
}

impl AppConfig {
    pub fn effective_lang(&self) -> Lang {
        self.language.unwrap_or_else(Lang::detect_system)
    }

    pub fn sanitize(&mut self) {
        self.widget_opacity = ((self.widget_opacity.clamp(30, 100) + 2) / 5) * 5;
        self.critical_threshold = self.critical_threshold.clamp(1, 50);
        self.critical_timer_sec = self.critical_timer_sec.clamp(5, 600);
        // Убрать дубликаты SN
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

    /// Удаляет устройства по списку SN. Если удалён активный UPS — сбрасывает `ups_sn` в пустую строку.
    pub fn remove_stations(&mut self, sns: &[String]) {
        if sns.is_empty() {
            return;
        }
        self.stations.retain(|s| !sns.iter().any(|r| r == &s.sn));
        self.sanitize();
    }
}

pub fn config_path() -> PathBuf {
    log::temp_dir().join("ecoflow_v1.toml")
}

/// Обновляет mtime файла конфигурации, чтобы Storage Sense / очистка Temp его не трогала.
pub fn touch_config(path: &Path) {
    if let Ok(f) = OpenOptions::new().write(true).open(path) {
        let _ = f.set_modified(SystemTime::now());
    }
}

pub fn load_config() -> AppConfig {
    let path = config_path();
    load_config_from(&path)
}

pub fn load_config_from(path: &Path) -> AppConfig {
    if !path.exists() {
        return AppConfig::default();
    }
    touch_config(path);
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
    let text = serialize_toml(cfg);
    let tmp = path.with_extension("toml.tmp");
    {
        let mut f = fs::File::create(&tmp).map_err(|e| format!("create tmp: {}", e))?;
        f.write_all(text.as_bytes())
            .map_err(|e| format!("write tmp: {}", e))?;
        let _ = f.sync_all();
    }
    if fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(path);
        fs::rename(&tmp, path).map_err(|e| format!("rename tmp: {}", e))?;
    }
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
    out.push_str("# EcoFlow Controller v1.0\n");
    if let Some(lang) = cfg.language {
        out.push_str(&format!("language = {}\n", escape_str(lang.code())));
    }
    out.push_str(&format!("ups_sn = {}\n", escape_str(&cfg.ups_sn)));
    out.push_str(&format!("widget_visible = {}\n", cfg.widget_visible));
    out.push_str(&format!("widget_x = {}\n", cfg.widget_x));
    out.push_str(&format!("widget_y = {}\n", cfg.widget_y));
    out.push_str(&format!("widget_opacity = {}\n", cfg.widget_opacity));
    out.push_str(&format!("show_clock = {}\n", cfg.show_clock));
    out.push_str(&format!("clock_win_accent = {}\n", cfg.clock_win_accent));
    out.push_str(&format!("critical_threshold = {}\n", cfg.critical_threshold));
    out.push_str(&format!("critical_timer_sec = {}\n", cfg.critical_timer_sec));
    out.push_str(&format!(
        "critical_action = {}\n",
        escape_str(cfg.critical_action.as_str())
    ));
    out.push_str(&format!("autostart = {}\n", cfg.autostart));
    out.push_str(&format!("check_updates = {}\n", cfg.check_updates));
    out.push_str(&format!("logging_enabled = {}\n", cfg.logging_enabled));
    out.push_str(&format!(
        "skipped_version = {}\n",
        escape_str(&cfg.skipped_version)
    ));

    for st in &cfg.stations {
        out.push_str("\n[[stations]]\n");
        out.push_str(&format!("sn = {}\n", escape_str(&st.sn)));
        out.push_str(&format!("name = {}\n", escape_str(&st.name)));
        out.push_str(&format!("visible = {}\n", st.visible));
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
                visible: true,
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
                    "visible" => {
                        st.visible = val
                            .parse::<bool>()
                            .map_err(|_| format!("bad bool at line {}", line_no + 1))?;
                    }
                    _ => {}
                }
            }
        } else {
            match key {
                "language" => cfg.language = Lang::from_code(&unescape_str(val)?),
                "ups_sn" => cfg.ups_sn = unescape_str(val)?,
                "widget_visible" => {
                    cfg.widget_visible = val
                        .parse::<bool>()
                        .map_err(|_| format!("bad bool at line {}", line_no + 1))?;
                }
                "widget_x" => {
                    cfg.widget_x = val
                        .parse::<i32>()
                        .map_err(|_| format!("bad int at line {}", line_no + 1))?;
                }
                "widget_y" => {
                    cfg.widget_y = val
                        .parse::<i32>()
                        .map_err(|_| format!("bad int at line {}", line_no + 1))?;
                }
                "widget_opacity" => {
                    cfg.widget_opacity = val
                        .parse::<u8>()
                        .map_err(|_| format!("bad u8 at line {}", line_no + 1))?;
                }
                "show_clock" => {
                    cfg.show_clock = val
                        .parse::<bool>()
                        .map_err(|_| format!("bad bool at line {}", line_no + 1))?;
                }
                "clock_win_accent" => {
                    cfg.clock_win_accent = val
                        .parse::<bool>()
                        .map_err(|_| format!("bad bool at line {}", line_no + 1))?;
                }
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
                "check_updates" => {
                    cfg.check_updates = val
                        .parse::<bool>()
                        .map_err(|_| format!("bad bool at line {}", line_no + 1))?;
                }
                "logging_enabled" => {
                    cfg.logging_enabled = val
                        .parse::<bool>()
                        .map_err(|_| format!("bad bool at line {}", line_no + 1))?;
                }
                "skipped_version" => cfg.skipped_version = unescape_str(val)?,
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
                    name: "DELTA 3 Max".into(),
                    visible: true,
                },
                StationConfig {
                    sn: "R611ZEB5XECG1532".into(),
                    name: "RIVER 2 Max".into(),
                    visible: false,
                },
            ],
            ups_sn: "D3N1ZE1BNJ3G0056".into(),
            widget_visible: true,
            widget_x: 120,
            widget_y: 45,
            widget_opacity: 85,
            show_clock: true,
            clock_win_accent: true,
            critical_threshold: 12,
            critical_timer_sec: 90,
            critical_action: CriticalAction::Hibernate,
            autostart: true,
            check_updates: false,
            logging_enabled: false,
            skipped_version: "1.0.1".into(),
        };
        cfg.sanitize();
        let text = serialize_toml(&cfg);
        let parsed = parse_toml(&text).expect("parse should succeed");
        assert_eq!(cfg, parsed);
    }

    #[test]
    fn corrupt_toml_falls_back() {
        let res = parse_toml("not valid toml {{{");
        assert!(res.is_err());
    }

    #[test]
    fn removing_active_ups_resets_to_none() {
        let mut cfg = AppConfig {
            stations: vec![
                StationConfig {
                    sn: "D3N1ZE1BNJ3G0056".into(),
                    name: "DELTA 3".into(),
                    visible: true,
                },
                StationConfig {
                    sn: "R611ZEB5XECG1532".into(),
                    name: "RIVER 2".into(),
                    visible: true,
                },
            ],
            ups_sn: "D3N1ZE1BNJ3G0056".into(),
            ..Default::default()
        };
        cfg.remove_stations(&["D3N1ZE1BNJ3G0056".to_string()]);
        assert_eq!(cfg.stations.len(), 1);
        assert_eq!(cfg.stations[0].sn, "R611ZEB5XECG1532");
        assert!(cfg.ups_sn.is_empty());
    }
}
