//! Движок состояния станций, антишумовая фильтрация, TTL 90 сек и гистерезис
//! критического заряда для EcoFlow Controller v1.0 (Linux).

use crate::config::{AppConfig, CriticalAction};
use crate::log;
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub const STATION_TTL: Duration = Duration::from_secs(90);
pub const CRIT_CONFIRM_WINDOW: Duration = Duration::from_secs(25);
pub const CRIT_MIN_PACKETS: u32 = 5;
pub const MAX_SINGLE_DROP_PCT: u8 = 15;
pub const HYSTERESIS_RISE_PCT: u8 = 3;
pub const HYSTERESIS_DROP_PCT: u8 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BleHardwareState {
    Available,
    Disabled,
    NotFound,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BleStatus {
    Ok,
    Searching,
    BtDisabled,
    BtNotFound,
}

#[derive(Debug, Clone)]
struct StationRuntime {
    soc: u8,
    rssi: i16,
    last_seen: Instant,
    pending_drop: Option<(u8, u8)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CriticalTrigger {
    pub station_name: String,
    pub soc: u8,
    pub timer_sec: u16,
    pub action: CriticalAction,
}

pub struct Engine {
    hw_state: BleHardwareState,
    stations: HashMap<String, StationRuntime>,
    last_any_packet: Option<Instant>,
    crit_window_start: Option<Instant>,
    crit_packet_count: u32,
    suppressed_soc: Option<u8>,
    pub critical_alert_active: bool,
}

impl Engine {
    pub fn new() -> Self {
        Self {
            hw_state: BleHardwareState::Available,
            stations: HashMap::new(),
            last_any_packet: None,
            crit_window_start: None,
            crit_packet_count: 0,
            suppressed_soc: None,
            critical_alert_active: false,
        }
    }

    pub fn set_hardware_state(&mut self, hw: BleHardwareState) {
        self.hw_state = hw;
        if hw != BleHardwareState::Available {
            self.crit_window_start = None;
            self.crit_packet_count = 0;
        }
    }

    pub fn hardware_state(&self) -> BleHardwareState {
        self.hw_state
    }

    pub fn ble_status(&self, now: Instant) -> BleStatus {
        match self.hw_state {
            BleHardwareState::NotFound => BleStatus::BtNotFound,
            BleHardwareState::Disabled => BleStatus::BtDisabled,
            BleHardwareState::Available => match self.last_any_packet {
                Some(ts) if now.duration_since(ts) <= STATION_TTL => BleStatus::Ok,
                _ => BleStatus::Searching,
            },
        }
    }

    pub fn station_soc_rssi(&self, sn: &str, now: Instant) -> Option<(u8, i16)> {
        self.stations.get(sn).and_then(|rt| {
            if now.duration_since(rt.last_seen) <= STATION_TTL {
                Some((rt.soc, rt.rssi))
            } else {
                None
            }
        })
    }

    pub fn station_soc(&self, sn: &str, now: Instant) -> Option<u8> {
        self.station_soc_rssi(sn, now).map(|(soc, _)| soc)
    }

    /// Обрабатывает входящий BLE-пакет с фильтрацией одиночных провалов >15%.
    pub fn on_beacon(&mut self, sn: &str, soc: u8, rssi: i16, cfg: &AppConfig, now: Instant) {
        if soc > 100 {
            return;
        }
        self.last_any_packet = Some(now);

        let accepted_soc = match self.stations.get_mut(sn) {
            Some(rt) => {
                rt.rssi = rssi;
                let stale = now.duration_since(rt.last_seen) > STATION_TTL;
                if !stale && rt.soc.saturating_sub(soc) > MAX_SINGLE_DROP_PCT {
                    let confirmed = match rt.pending_drop {
                        Some((prev_val, count)) if prev_val.abs_diff(soc) <= 3 => {
                            let next = count.saturating_add(1);
                            rt.pending_drop = Some((soc, next));
                            next >= 3
                        }
                        _ => {
                            rt.pending_drop = Some((soc, 1));
                            false
                        }
                    };
                    if confirmed {
                        rt.soc = soc;
                        rt.last_seen = now;
                        rt.pending_drop = None;
                        Some(soc)
                    } else {
                        log::warn(&format!(
                            "Anti-noise: ignored sudden drop on {} ({}% -> {}%)",
                            sn, rt.soc, soc
                        ));
                        None
                    }
                } else {
                    rt.soc = soc;
                    rt.last_seen = now;
                    rt.pending_drop = None;
                    Some(soc)
                }
            }
            None => {
                self.stations.insert(
                    sn.to_string(),
                    StationRuntime {
                        soc,
                        rssi,
                        last_seen: now,
                        pending_drop: None,
                    },
                );
                Some(soc)
            }
        };

        if let Some(valid_soc) = accepted_soc {
            if !cfg.ups_sn.is_empty() && sn == cfg.ups_sn {
                self.update_ups_critical_state(valid_soc, cfg, now);
            }
        }
    }

    fn update_ups_critical_state(&mut self, soc: u8, cfg: &AppConfig, now: Instant) {
        if soc > cfg.critical_threshold {
            self.crit_window_start = None;
            self.crit_packet_count = 0;
            if self.suppressed_soc.is_some()
                && soc > cfg.critical_threshold.saturating_add(HYSTERESIS_RISE_PCT)
            {
                self.suppressed_soc = None;
            }
            return;
        }

        if let Some(supp) = self.suppressed_soc {
            if soc <= supp.saturating_sub(HYSTERESIS_DROP_PCT) {
                self.suppressed_soc = None;
            } else {
                self.crit_window_start = None;
                self.crit_packet_count = 0;
                return;
            }
        }

        if self.crit_window_start.is_none() {
            self.crit_window_start = Some(now);
            self.crit_packet_count = 1;
        } else {
            self.crit_packet_count = self.crit_packet_count.saturating_add(1);
        }
    }

    pub fn tick(&mut self, cfg: &AppConfig, now: Instant) -> Option<CriticalTrigger> {
        if cfg.ups_sn.is_empty() || self.critical_alert_active {
            return None;
        }

        let Some(ups_soc) = self.station_soc(&cfg.ups_sn, now) else {
            self.crit_window_start = None;
            self.crit_packet_count = 0;
            return None;
        };

        if self.suppressed_soc.is_some() {
            return None;
        }

        if ups_soc <= cfg.critical_threshold
            && self.crit_packet_count >= CRIT_MIN_PACKETS
            && self
                .crit_window_start
                .map(|t| now.duration_since(t) >= CRIT_CONFIRM_WINDOW)
                .unwrap_or(false)
        {
            self.critical_alert_active = true;
            let name = cfg
                .stations
                .iter()
                .find(|s| s.sn == cfg.ups_sn)
                .map(|s| s.name.clone())
                .unwrap_or_else(|| cfg.ups_sn.clone());
            log::warn(&format!(
                "Critical battery confirmed on {} ({}% <= {}%, {} pkts)",
                name, ups_soc, cfg.critical_threshold, self.crit_packet_count
            ));
            return Some(CriticalTrigger {
                station_name: name,
                soc: ups_soc,
                timer_sec: cfg.critical_timer_sec,
                action: cfg.critical_action,
            });
        }

        None
    }

    pub fn on_critical_cancelled(&mut self, cfg: &AppConfig, now: Instant) {
        let cur = self
            .station_soc(&cfg.ups_sn, now)
            .unwrap_or(cfg.critical_threshold);
        self.suppressed_soc = Some(cur);
        self.crit_window_start = None;
        self.crit_packet_count = 0;
        self.critical_alert_active = false;
        log::info(&format!(
            "Critical action cancelled; hysteresis armed at {}%",
            cur
        ));
    }

    pub fn on_system_resume(&mut self, cfg: &AppConfig, now: Instant) {
        let cur = self
            .station_soc(&cfg.ups_sn, now)
            .unwrap_or(cfg.critical_threshold);
        self.suppressed_soc = Some(cur);
        self.crit_window_start = None;
        self.crit_packet_count = 0;
        self.critical_alert_active = false;
        log::info(&format!(
            "PrepareForSleep resume: hysteresis armed at {}%",
            cur
        ));
    }

    pub fn on_config_updated(&mut self, cfg: &AppConfig) {
        if cfg.ups_sn.is_empty() {
            self.crit_window_start = None;
            self.crit_packet_count = 0;
            self.suppressed_soc = None;
            self.critical_alert_active = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::StationConfig;

    fn test_cfg() -> AppConfig {
        AppConfig {
            stations: vec![StationConfig {
                sn: "D3TEST0000000001".into(),
                name: "DELTA 3".into(),
            }],
            ups_sn: "D3TEST0000000001".into(),
            critical_threshold: 10,
            critical_timer_sec: 60,
            critical_action: CriticalAction::Suspend,
            ..Default::default()
        }
    }

    #[test]
    fn ignores_single_corrupt_zero_packet() {
        let mut eng = Engine::new();
        let cfg = test_cfg();
        let t0 = Instant::now();
        eng.on_beacon("D3TEST0000000001", 85, -50, &cfg, t0);
        eng.on_beacon(
            "D3TEST0000000001",
            0,
            -50,
            &cfg,
            t0 + Duration::from_secs(2),
        );
        assert_eq!(
            eng.station_soc("D3TEST0000000001", t0 + Duration::from_secs(3)),
            Some(85)
        );
        assert!(eng.tick(&cfg, t0 + Duration::from_secs(30)).is_none());
    }

    #[test]
    fn triggers_only_after_25s_and_5_packets() {
        let mut eng = Engine::new();
        let cfg = test_cfg();
        let t0 = Instant::now();
        eng.on_beacon("D3TEST0000000001", 12, -55, &cfg, t0);
        for i in 1..=4 {
            eng.on_beacon(
                "D3TEST0000000001",
                9,
                -55,
                &cfg,
                t0 + Duration::from_secs(i * 6),
            );
        }
        assert!(eng.tick(&cfg, t0 + Duration::from_secs(32)).is_none());
        eng.on_beacon(
            "D3TEST0000000001",
            9,
            -55,
            &cfg,
            t0 + Duration::from_secs(33),
        );
        assert!(eng.tick(&cfg, t0 + Duration::from_secs(33)).is_some());
    }

    #[test]
    fn ttl_90s_marks_offline() {
        let mut eng = Engine::new();
        let cfg = test_cfg();
        let t0 = Instant::now();
        for i in 0..6 {
            eng.on_beacon(
                "D3TEST0000000001",
                8,
                -60,
                &cfg,
                t0 + Duration::from_secs(i * 2),
            );
        }
        let t_stale = t0 + Duration::from_secs(106);
        assert_eq!(eng.station_soc("D3TEST0000000001", t_stale), None);
        assert!(eng.tick(&cfg, t_stale).is_none());
    }

    #[test]
    fn cancel_hysteresis_suppresses_until_further_drop() {
        let mut eng = Engine::new();
        let cfg = test_cfg();
        let t0 = Instant::now();
        for i in 0..6 {
            eng.on_beacon(
                "D3TEST0000000001",
                9,
                -50,
                &cfg,
                t0 + Duration::from_secs(i * 5),
            );
        }
        assert!(eng.tick(&cfg, t0 + Duration::from_secs(26)).is_some());
        eng.on_critical_cancelled(&cfg, t0 + Duration::from_secs(26));

        for i in 0..6 {
            eng.on_beacon(
                "D3TEST0000000001",
                8,
                -50,
                &cfg,
                t0 + Duration::from_secs(30 + i * 5),
            );
        }
        assert!(eng.tick(&cfg, t0 + Duration::from_secs(60)).is_none());

        for i in 0..6 {
            eng.on_beacon(
                "D3TEST0000000001",
                7,
                -50,
                &cfg,
                t0 + Duration::from_secs(65 + i * 5),
            );
        }
        assert!(eng.tick(&cfg, t0 + Duration::from_secs(91)).is_some());
    }
}
