//! EcoFlow Controller v1.0 (Linux AppImage — Passive BLE, Tray-Only).
//! Чистый D-Bus: org.bluez + StatusNotifierItem (ksni) + org.freedesktop.Notifications + org.freedesktop.login1.

mod ble_parsers;
mod bluez;
mod config;
mod engine;
mod i18n;
mod icons;
mod log;
mod notify;
mod power;
mod tray;

use crate::ble_parsers::ParsedBleDevice;
use crate::bluez::BleEvent;
use crate::config::{load_config, save_config, AppConfig, CriticalAction};
use crate::engine::{BleHardwareState, Engine};
use crate::i18n::tr;
use crate::notify::{NotifClient, NotifEvent};
use crate::power::InstanceLock;
use crate::tray::{MultiTrayManager, StationView, TrayCommand, TraySnapshot};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, Notify};

struct ActiveAlert {
    is_test: bool,
    station_name: String,
    soc: u8,
    remaining_sec: u16,
    action: CriticalAction,
    notif_id: u32,
}

fn build_snapshot(
    cfg: &AppConfig,
    engine: &Engine,
    hibernate_allowed: bool,
    scanned_map: &Arc<Mutex<HashMap<String, ParsedBleDevice>>>,
    now: Instant,
) -> TraySnapshot {
    let stations: Vec<StationView> = cfg
        .stations
        .iter()
        .map(|s| {
            let sr = engine.station_soc_rssi(&s.sn, now);
            StationView {
                sn: s.sn.clone(),
                name: s.name.clone(),
                soc: sr.map(|(soc, _)| soc),
                rssi: sr.map(|(_, rssi)| rssi),
                is_ups: !cfg.ups_sn.is_empty() && s.sn == cfg.ups_sn,
            }
        })
        .collect();
    let scanned: Vec<ParsedBleDevice> = scanned_map
        .lock()
        .map(|m| m.values().cloned().collect())
        .unwrap_or_default();

    TraySnapshot {
        cfg: cfg.clone(),
        ble_status: engine.ble_status(now),
        hibernate_allowed,
        stations,
        scanned,
    }
}

fn format_alert_body(alert: &ActiveAlert, lang: i18n::Lang) -> String {
    let s = tr(lang);
    let act_txt = match alert.action {
        CriticalAction::Suspend => s.notif_sub_suspend,
        CriticalAction::Hibernate => s.notif_sub_hibernate,
        CriticalAction::PowerOff => s.notif_sub_poweroff,
        CriticalAction::NotifyOnly => s.notif_sub_notify_only,
    };
    format!(
        "{} — {}%\n{} {}{}",
        alert.station_name, alert.soc, act_txt, alert.remaining_sec, s.notif_sec_suffix
    )
}

#[tokio::main]
async fn main() {
    // CLI-режим `--dump-ble` для быстрого снятия сырых пакетов (Delta Pro и отладка)
    if std::env::args().any(|a| a == "--dump-ble") {
        bluez::run_cli_dump_ble().await;
        return;
    }

    let is_autostart = std::env::args().any(|a| a == "--autostart");

    // 1. Single-instance lock (`flock`)
    let Some(_lock) = InstanceLock::acquire() else {
        return;
    };

    // 2. Загрузка XDG-конфига и проверка Hibernate
    let mut cfg = load_config();
    log::set_enabled(cfg.logging_enabled);
    log::info(&format!(
        "EcoFlow Controller Linux v{} starting (autostart={})",
        env!("CARGO_PKG_VERSION"),
        is_autostart
    ));
    cfg.autostart = power::is_autostart_enabled();
    if cfg.autostart {
        power::refresh_autostart_exec_if_needed();
    }
    let hibernate_allowed = power::can_hibernate().await;
    let mut engine = Engine::new();

    // 3. Каналы событий
    let (ble_tx, mut ble_rx) = mpsc::unbounded_channel::<BleEvent>();
    let (tray_tx, mut tray_rx) = mpsc::unbounded_channel::<TrayCommand>();
    let (notif_tx, mut notif_rx) = mpsc::unbounded_channel::<NotifEvent>();
    let (wake_tx, mut wake_rx) = mpsc::unbounded_channel::<()>();

    let stop_flag = Arc::new(AtomicBool::new(false));
    let ble_stop_flag = Arc::new(AtomicBool::new(false));
    let tray_ever_online = Arc::new(AtomicBool::new(false));
    let ble_restart = Arc::new(Notify::new());
    let dump_raw = Arc::new(AtomicBool::new(cfg.dump_raw_ble));
    let scanned_map: Arc<Mutex<HashMap<String, ParsedBleDevice>>> =
        Arc::new(Mutex::new(HashMap::new()));

    // 4. Фоновые задачи: BlueZ BLE, logind PrepareForSleep, Notifications ActionInvoked
    let ble_task = tokio::spawn(bluez::run_bluez_watcher(
        ble_stop_flag.clone(),
        ble_restart.clone(),
        dump_raw.clone(),
        scanned_map.clone(),
        ble_tx,
    ));

    tokio::spawn(power::run_sleep_monitor(stop_flag.clone(), move || {
        let _ = wake_tx.send(());
    }));

    let notif_client = NotifClient::spawn(stop_flag.clone(), notif_tx);

    // 5. Запуск мультистанционного трея (1 несущая + доп. иконки при 2+ станциях)
    let init_snap = build_snapshot(
        &cfg,
        &engine,
        hibernate_allowed,
        &scanned_map,
        Instant::now(),
    );
    let mut tray_mgr = MultiTrayManager::start(
        init_snap,
        tray_tx,
        tray_ever_online.clone(),
        stop_flag.clone(),
        is_autostart,
    );

    let startup_at = Instant::now();
    // Some((notif_id, sent_at)) когда отправлено уведомление об отсутствии трея (ручной запуск)
    let mut no_tray_alert: Option<(u32, Instant)> = None;
    let mut active_alert: Option<ActiveAlert> = None;
    // Умный однократный watchdog после сна: Some(wake_time) -> через 25с делает ОДИН переконнект BlueZ и сбрасывается
    let mut wake_watchdog: Option<Instant> = None;

    let mut tick_1s = tokio::time::interval(Duration::from_secs(1));
    let mut ui_dirty = false;
    let mut last_ble_status = engine.ble_status(Instant::now());
    let mut last_station_socs: Vec<(String, Option<u8>)> = cfg
        .stations
        .iter()
        .map(|s| (s.sn.clone(), None))
        .collect();

    let mut sigterm =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
    let mut sigint =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt()).ok();

    loop {
        tokio::select! {
            _ = async {
                match sigterm.as_mut() {
                    Some(s) => { s.recv().await; }
                    None => std::future::pending::<()>().await,
                }
            } => {
                log::info("Received SIGTERM — exiting cleanly");
                break;
            }

            _ = async {
                match sigint.as_mut() {
                    Some(s) => { s.recv().await; }
                    None => std::future::pending::<()>().await,
                }
            } => {
                log::info("Received SIGINT — exiting cleanly");
                break;
            }

            Some(ev) = ble_rx.recv() => {
                let now = Instant::now();
                match ev {
                    BleEvent::Hardware(hw) => {
                        engine.set_hardware_state(hw);
                        ui_dirty = true;
                    }
                    BleEvent::Beacon { sn, soc, rssi } => {
                        wake_watchdog = None;
                        engine.on_beacon(&sn, soc, rssi, &cfg, now);
                        ui_dirty = true;
                    }
                    BleEvent::ScannerUpdated => {
                        ui_dirty = true;
                    }
                }
            }

            Some(()) = wake_rx.recv() => {
                // PrepareForSleep(false): гистерезис + перезапуск BlueZ через 4с + однократный watchdog 25с
                let now = Instant::now();
                engine.on_system_resume(&cfg, now);
                if let Some(a) = active_alert.take() {
                    notif_client.close_notification(a.notif_id);
                }
                wake_watchdog = Some(now);
                let br = ble_restart.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(4)).await;
                    br.notify_one();
                });
                ui_dirty = true;
            }

            Some(ev) = notif_rx.recv() => {
                let now = Instant::now();
                match ev {
                    NotifEvent::ActionInvoked { id, action_key } => {
                        if let Some(ref a) = active_alert {
                            if id == a.notif_id && action_key == "cancel" {
                                let is_test = a.is_test;
                                let nid = a.notif_id;
                                active_alert = None;
                                notif_client.close_notification(nid);
                                if !is_test {
                                    engine.on_critical_cancelled(&cfg, now);
                                }
                            }
                        }
                        if let Some((nid, _)) = no_tray_alert {
                            if id == nid && action_key == "open_github" {
                                notif_client.close_notification(nid);
                                power::open_with_xdg(notify::LINUX_HELP_URL);
                                log::info("No-tray notification: opened GitHub instructions — exiting");
                                break;
                            }
                        }
                    }
                    NotifEvent::Closed { id, reason } => {
                        if let Some((nid, _)) = no_tray_alert {
                            if id == nid {
                                log::info(&format!(
                                    "No-tray notification closed (id={}, reason={}) — exiting",
                                    id, reason
                                ));
                                break;
                            }
                        }
                    }
                }
            }

            Some(cmd) = tray_rx.recv() => {
                let now = Instant::now();
                match cmd {
                    TrayCommand::RefreshScan => {
                        if let Ok(mut m) = scanned_map.lock() {
                            m.clear();
                        }
                        ble_restart.notify_one();
                        ui_dirty = true;
                    }
                    TrayCommand::AddStation { sn, name } => {
                        if cfg.add_station(&sn, &name) {
                            log::info(&format!("Added station '{}' ({})", name, sn));
                            save_config(&cfg);
                            ui_dirty = true;
                        }
                    }
                    TrayCommand::RemoveStation(sn) => {
                        log::info(&format!("Removed station {}", sn));
                        cfg.remove_stations(&[sn]);
                        engine.on_config_updated(&cfg);
                        save_config(&cfg);
                        ui_dirty = true;
                    }
                    TrayCommand::SetUps(sn) => {
                        cfg.ups_sn = sn;
                        engine.on_config_updated(&cfg);
                        save_config(&cfg);
                        ui_dirty = true;
                    }
                    TrayCommand::SetThreshold(v) => {
                        cfg.critical_threshold = v;
                        save_config(&cfg);
                        ui_dirty = true;
                    }
                    TrayCommand::SetTimer(sec) => {
                        cfg.critical_timer_sec = sec;
                        save_config(&cfg);
                        ui_dirty = true;
                    }
                    TrayCommand::SetAction(mut act) => {
                        if act == CriticalAction::Hibernate && !hibernate_allowed {
                            act = CriticalAction::Suspend;
                        }
                        cfg.critical_action = act;
                        save_config(&cfg);
                        ui_dirty = true;
                    }
                    TrayCommand::TestAlert => {
                        let lang = cfg.effective_lang();
                        let s = tr(lang);
                        let name = cfg
                            .stations
                            .iter()
                            .find(|x| x.sn == cfg.ups_sn)
                            .map(|x| x.name.clone())
                            .unwrap_or_else(|| "EcoFlow UPS".into());
                        let soc = engine
                            .station_soc(&cfg.ups_sn, now)
                            .unwrap_or(cfg.critical_threshold);
                        let mut alert = ActiveAlert {
                            is_test: true,
                            station_name: name,
                            soc,
                            remaining_sec: cfg.critical_timer_sec,
                            action: cfg.critical_action,
                            notif_id: 0,
                        };
                        let body = format_alert_body(&alert, lang);
                        if let Some(id) = notif_client
                            .send_critical_alert(s.notif_test_title, &body, s.notif_cancel, 0)
                            .await
                        {
                            alert.notif_id = id;
                        }
                        active_alert = Some(alert);
                    }
                    TrayCommand::ToggleAutostart => {
                        let next = !cfg.autostart;
                        if power::set_autostart(next).is_ok() {
                            cfg.autostart = next;
                            save_config(&cfg);
                            ui_dirty = true;
                        }
                    }
                    TrayCommand::ToggleDumpRaw => {
                        cfg.dump_raw_ble = !cfg.dump_raw_ble;
                        dump_raw.store(cfg.dump_raw_ble, Ordering::Relaxed);
                        save_config(&cfg);
                        ui_dirty = true;
                    }
                    TrayCommand::ToggleLogging => {
                        cfg.logging_enabled = !cfg.logging_enabled;
                        log::set_enabled(cfg.logging_enabled);
                        save_config(&cfg);
                        ui_dirty = true;
                    }
                    TrayCommand::SetLang(lang) => {
                        cfg.language = Some(lang);
                        save_config(&cfg);
                        ui_dirty = true;
                    }
                    TrayCommand::OpenLog => {
                        let path = log::ensure_log_exists();
                        power::open_with_xdg(&path.to_string_lossy());
                    }
                    TrayCommand::TrayUnavailableAtStartup => {
                        if !is_autostart
                            && !tray_ever_online.load(Ordering::Acquire)
                            && no_tray_alert.is_none()
                        {
                            // Сразу останавливаем BLE discovery, чтобы не тратить CPU/Bluetooth во время 60с ожидания
                            ble_stop_flag.store(true, Ordering::Relaxed);
                            ble_restart.notify_one();
                            log::info("No tray at startup: stopped BLE discovery, sending warning notification");
                            let s = tr(cfg.effective_lang());
                            if let Some(id) = notif_client
                                .send_no_tray_warning(
                                    s.app_title,
                                    s.notif_no_tray_body,
                                    s.notif_no_tray_open_github,
                                )
                                .await
                            {
                                no_tray_alert = Some((id, Instant::now()));
                            } else {
                                log::warn("System tray and desktop notifications unavailable — exiting");
                                break;
                            }
                        }
                    }
                    TrayCommand::Quit => {
                        break;
                    }
                }
            }

            _ = tick_1s.tick() => {
                let now = Instant::now();

                // 0. Контроль доступности системного трея на старте (отключается навсегда после первого online)
                if tray_ever_online.load(Ordering::Acquire) {
                    if let Some((nid, _)) = no_tray_alert.take() {
                        notif_client.close_notification(nid);
                    }
                } else if is_autostart {
                    if startup_at.elapsed() >= Duration::from_secs(10) {
                        log::warn("Autostart: system tray still unavailable after 10s — exiting quietly");
                        break;
                    }
                } else {
                    if no_tray_alert.is_none() && startup_at.elapsed() >= Duration::from_secs(2) {
                        ble_stop_flag.store(true, Ordering::Relaxed);
                        ble_restart.notify_one();
                        log::info("No tray after 2s: stopped BLE discovery, sending warning notification");
                        let s = tr(cfg.effective_lang());
                        if let Some(id) = notif_client
                            .send_no_tray_warning(
                                s.app_title,
                                s.notif_no_tray_body,
                                s.notif_no_tray_open_github,
                            )
                            .await
                        {
                            no_tray_alert = Some((id, Instant::now()));
                        } else {
                            log::warn("System tray and desktop notifications unavailable after 2s — exiting");
                            break;
                        }
                    } else if let Some((nid, sent_at)) = no_tray_alert {
                        if sent_at.elapsed() >= Duration::from_secs(60) {
                            let s = tr(cfg.effective_lang());
                            let _ = notif_client
                                .replace_no_tray_closed(nid, s.app_title, s.notif_no_tray_closed_body)
                                .await;
                            log::info("No-tray notification timed out (60s), replaced without buttons — exiting");
                            break;
                        }
                    }
                }

                // 1. Обработка активного таймера критического/тестового уведомления
                if let Some(mut alert) = active_alert.take() {
                    if alert.remaining_sec <= 1 {
                        notif_client.close_notification(alert.notif_id);
                        if !alert.is_test {
                            engine.critical_alert_active = false;
                            power::execute_critical_action(alert.action).await;
                        }
                    } else {
                        alert.remaining_sec -= 1;
                        // Обновляем текст уведомления раз в 5 сек (или последние 5 сек)
                        if alert.remaining_sec % 5 == 0 || alert.remaining_sec <= 5 {
                            let lang = cfg.effective_lang();
                            let s = tr(lang);
                            let title = if alert.is_test { s.notif_test_title } else { s.notif_crit_title };
                            let body = format_alert_body(&alert, lang);
                            if let Some(id) = notif_client
                                .send_critical_alert(title, &body, s.notif_cancel, alert.notif_id)
                                .await
                            {
                                alert.notif_id = id;
                            }
                        }
                        active_alert = Some(alert);
                    }
                }

                // 2. Проверка подтверждённого критического заряда в движке
                if active_alert.is_none() {
                    if let Some(trig) = engine.tick(&cfg, now) {
                        let lang = cfg.effective_lang();
                        let s = tr(lang);
                        let mut alert = ActiveAlert {
                            is_test: false,
                            station_name: trig.station_name,
                            soc: trig.soc,
                            remaining_sec: trig.timer_sec,
                            action: trig.action,
                            notif_id: 0,
                        };
                        let body = format_alert_body(&alert, lang);
                        if let Some(id) = notif_client
                            .send_critical_alert(s.notif_crit_title, &body, s.notif_cancel, 0)
                            .await
                        {
                            alert.notif_id = id;
                        }
                        active_alert = Some(alert);
                    }
                }

                // 3. Однократный умный watchdog после сна (через 25с делает 1 переконнект и больше не циклит)
                if let Some(since) = wake_watchdog {
                    if now.duration_since(since) >= Duration::from_secs(25) {
                        wake_watchdog = None;
                        if !cfg.stations.is_empty() && engine.hardware_state() == BleHardwareState::Available {
                            log::warn("Wake watchdog: no BLE events 25s after PrepareForSleep — single BlueZ reconnect");
                            ble_restart.notify_one();
                        }
                    }
                }

                // 4. Отслеживание TTL станций (90с -> оффлайн) и изменения BLE-статуса для сброса иконки трея на «E»
                let cur_ble_status = engine.ble_status(now);
                let cur_station_socs: Vec<(String, Option<u8>)> = cfg
                    .stations
                    .iter()
                    .map(|s| (s.sn.clone(), engine.station_soc_rssi(&s.sn, now).map(|(soc, _)| soc)))
                    .collect();
                if cur_ble_status != last_ble_status || cur_station_socs != last_station_socs {
                    last_ble_status = cur_ble_status;
                    last_station_socs = cur_station_socs;
                    ui_dirty = true;
                }

                // 5. Обновляем иконки/меню трея
                if ui_dirty {
                    ui_dirty = false;
                    let snap = build_snapshot(&cfg, &engine, hibernate_allowed, &scanned_map, now);
                    tray_mgr.sync(snap);
                }
            }
        }
    }

    ble_stop_flag.store(true, Ordering::Relaxed);
    stop_flag.store(true, Ordering::Relaxed);
    ble_restart.notify_one();
    let _ = tokio::time::timeout(Duration::from_secs(2), ble_task).await;
    tray_mgr.shutdown();
    log::info("EcoFlow Controller Linux exited cleanly");
}
