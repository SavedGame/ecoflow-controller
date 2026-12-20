//! Движок состояния станций, антишумовая фильтрация, TTL 90 сек и гистерезис
//! критического заряда для EcoFlow Controller v1.0 (Passive BLE).

use crate::ble::BleHardwareState;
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
pub enum BleStatus {
    Ok,
    Searching,
    BtDisabled,
    BtNotFound,
}

#[derive(Debug, Clone)]
struct StationRuntime {
    soc: u8,
    last_seen: Instant,
    /// Для защиты от одиночного битого пакета (резкий провал >15%): (значение, подряд_пакетов)
    pending_drop: Option<(u8, u8)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CriticalTrigger {
    pub station_name: String,
    pub soc: u8,
    pub timer_sec: u16,
    pub action: CriticalAction,
}

#[derive(Debug, Clone)]
pub struct WidgetRow {
    pub name: String,
    pub soc: Option<u8>,
    pub is_ups: bool,
}

pub struct Engine {
    hw_state: BleHardwareState,
    stations: HashMap<String, StationRuntime>,
    last_any_packet: Option<Instant>,
    // Подтверждение критического заряда на UPS
    crit_window_start: Option<Instant>,
    crit_packet_count: u32,
    // Гистерезис после «Скасувати» или пробуждения ПК
    suppressed_soc: Option<u8>,
    // Флаг активного тоста критического заряда
    pub critical_toast_active: bool,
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
            critical_toast_active: false,
        }
    }

    pub fn set_hardware_state(&mut self, hw: BleHardwareState) {
        self.hw_state = hw;
        if hw != BleHardwareState::Available {
            self.crit_window_start = None;
            self.crit_packet_count = 0;
        }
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

    pub fn station_soc(&self, sn: &str, now: Instant) -> Option<u8> {
        self.stations.get(sn).and_then(|rt| {
            if now.duration_since(rt.last_seen) <= STATION_TTL {
                Some(rt.soc)
            } else {
                None
            }
        })
    }

    /// Обрабатывает входящий BLE-пакет с фильтрацией одиночных аномальных провалов >15%.
    pub fn on_beacon(&mut self, sn: &str, soc: u8, cfg: &AppConfig, now: Instant) {
        if soc > 100 {
            return;
        }
        self.last_any_packet = Some(now);

        let accepted_soc = match self.stations.get_mut(sn) {
            Some(rt) => {
                let stale = now.duration_since(rt.last_seen) > STATION_TTL;
                if !stale && rt.soc.saturating_sub(soc) > MAX_SINGLE_DROP_PCT {
                    // Подозрительный резкий провал (например, битый 0% пакет)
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
        if cfg.critical_action == CriticalAction::None {
            self.crit_window_start = None;
            self.crit_packet_count = 0;
            return;
        }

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

        // soc <= critical_threshold
        if let Some(supp) = self.suppressed_soc {
            if soc <= supp.saturating_sub(HYSTERESIS_DROP_PCT) {
                // Заряд упал ещё на >= 2% ниже подавленного значения — снимаем подавление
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

    /// Периодическая проверка (раз в 1 сек): проверяет TTL и подтверждение критического заряда.
    pub fn tick(&mut self, cfg: &AppConfig, now: Instant) -> Option<CriticalTrigger> {
        if cfg.ups_sn.is_empty()
            || cfg.critical_action == CriticalAction::None
            || self.critical_toast_active
        {
            return None;
        }

        let Some(ups_soc) = self.station_soc(&cfg.ups_sn, now) else {
            // Станция оффлайн (>90с) — сбрасываем окно подтверждения, автоматика не срабатывает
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
            self.critical_toast_active = true;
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

    /// Пользователь нажал «Скасувати / Cancel» в критическом тосте.
    pub fn on_critical_cancelled(&mut self, cfg: &AppConfig, now: Instant) {
        let cur = self
            .station_soc(&cfg.ups_sn, now)
            .unwrap_or(cfg.critical_threshold);
        self.suppressed_soc = Some(cur);
        self.crit_window_start = None;
        self.crit_packet_count = 0;
        self.critical_toast_active = false;
        log::info(&format!(
            "Critical action cancelled; hysteresis armed at {}%",
            cur
        ));
    }

    /// Сброс после пробуждения ПК из сна/гибернации: ставит гистерезис, чтобы не усыпить ПК повторно.
    pub fn on_system_resume(&mut self, cfg: &AppConfig, now: Instant) {
        let cur = self
            .station_soc(&cfg.ups_sn, now)
            .unwrap_or(cfg.critical_threshold);
        self.suppressed_soc = Some(cur);
        self.crit_window_start = None;
        self.crit_packet_count = 0;
        self.critical_toast_active = false;
        log::info(&format!(
            "System resume: critical hysteresis armed at {}%",
            cur
        ));
    }

    pub fn on_config_updated(&mut self, cfg: &AppConfig) {
        if cfg.ups_sn.is_empty() || cfg.critical_action == CriticalAction::None {
            self.crit_window_start = None;
            self.crit_packet_count = 0;
            self.suppressed_soc = None;
            self.critical_toast_active = false;
        }
    }

    pub fn widget_rows(&self, cfg: &AppConfig, now: Instant) -> Vec<WidgetRow> {
        cfg.stations
            .iter()
            .filter(|s| s.visible)
            .map(|s| WidgetRow {
                name: s.name.clone(),
                soc: self.station_soc(&s.sn, now),
                is_ups: !cfg.ups_sn.is_empty() && s.sn == cfg.ups_sn,
            })
            .collect()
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
                visible: true,
            }],
            ups_sn: "D3TEST0000000001".into(),
            critical_threshold: 10,
            critical_timer_sec: 60,
            critical_action: CriticalAction::Sleep,
            ..Default::default()
        }
    }

    #[test]
    fn ignores_single_corrupt_zero_packet() {
        let mut eng = Engine::new();
        let cfg = test_cfg();
        let t0 = Instant::now();
        eng.on_beacon("D3TEST0000000001", 85, &cfg, t0);
        // Одиночный битый 0% пакет должен быть отброшен
        eng.on_beacon("D3TEST0000000001", 0, &cfg, t0 + Duration::from_secs(2));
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
        eng.on_beacon("D3TEST0000000001", 12, &cfg, t0);

        // 4 пакета за 26 сек — недостаточно (нужно >= 5)
        for i in 1..=4 {
            eng.on_beacon(
                "D3TEST0000000001",
                9,
                &cfg,
                t0 + Duration::from_secs(i * 6),
            );
        }
        assert!(eng.tick(&cfg, t0 + Duration::from_secs(32)).is_none());

        // 5-й пакет на 33-й секунде -> подтверждено!
        eng.on_beacon("D3TEST0000000001", 9, &cfg, t0 + Duration::from_secs(33));
        let trig = eng.tick(&cfg, t0 + Duration::from_secs(33));
        assert!(trig.is_some());
        assert_eq!(trig.unwrap().soc, 9);
    }

    #[test]
    fn ttl_90s_marks_offline_and_blocks_trigger() {
        let mut eng = Engine::new();
        let cfg = test_cfg();
        let t0 = Instant::now();
        for i in 0..6 {
            eng.on_beacon("D3TEST0000000001", 8, &cfg, t0 + Duration::from_secs(i * 2));
        }
        // Через 95 сек данные протухли -> оффлайн и никакого срабатывания
        let t_stale = t0 + Duration::from_secs(106);
        assert_eq!(eng.station_soc("D3TEST0000000001", t_stale), None);
        assert!(eng.tick(&cfg, t_stale).is_none());
    }

    #[test]
    fn cancel_hysteresis_suppresses_until_rise_or_further_drop() {
        let mut eng = Engine::new();
        let cfg = test_cfg();
        let t0 = Instant::now();
        for i in 0..6 {
            eng.on_beacon("D3TEST0000000001", 9, &cfg, t0 + Duration::from_secs(i * 5));
        }
        assert!(eng.tick(&cfg, t0 + Duration::from_secs(26)).is_some());
        eng.on_critical_cancelled(&cfg, t0 + Duration::from_secs(26));

        // На 9% и 8% подавлено
        for i in 0..6 {
            eng.on_beacon(
                "D3TEST0000000001",
                8,
                &cfg,
                t0 + Duration::from_secs(30 + i * 5),
            );
        }
        assert!(eng.tick(&cfg, t0 + Duration::from_secs(60)).is_none());

        // Падение до 7% (на 2% ниже 9%) снимает подавление и запускает новое окно
        for i in 0..6 {
            eng.on_beacon(
                "D3TEST0000000001",
                7,
                &cfg,
                t0 + Duration::from_secs(65 + i * 5),
            );
        }
        assert!(eng.tick(&cfg, t0 + Duration::from_secs(91)).is_some());
    }
}
