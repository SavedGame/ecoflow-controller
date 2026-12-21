//! Мультистанционная модель системного трея поверх StatusNotifierItem (`ksni` по D-Bus):
//! - 1 основная иконка (несущая / Active UPS): показывает % основной станции (или `E`) и полное ПКМ-меню
//! - Отдельная компактная иконка для каждой дополнительной станции (2-й, 3-й и т.д.): только % и мини-меню
//! - Если станций 0 или 1 — в трее строго 1 иконка.

use crate::ble_parsers::{sort_devices_double, DeviceTier, ParsedBleDevice};
use crate::config::{AppConfig, CriticalAction, THRESHOLD_PRESETS, TIMER_PRESETS};
use crate::engine::BleStatus;
use crate::i18n::{tr, Lang};
use crate::icons::{render_tray_argb32, ICON_SIZE};
use crate::log;
use ksni::menu::{CheckmarkItem, RadioGroup, RadioItem, StandardItem, SubMenu};
use ksni::{Handle, Icon, MenuItem, ToolTip, Tray, TrayService};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

#[derive(Debug, Clone)]
pub enum TrayCommand {
    RefreshScan,
    AddStation { sn: String, name: String },
    RemoveStation(String),
    SetUps(String),
    SetThreshold(u8),
    SetTimer(u16),
    SetAction(CriticalAction),
    TestAlert,
    ToggleAutostart,
    ToggleDumpRaw,
    ToggleLogging,
    SetLang(Lang),
    OpenLog,
    TrayUnavailableAtStartup,
    Quit,
}

#[derive(Debug, Clone)]
pub struct StationView {
    pub sn: String,
    pub name: String,
    pub soc: Option<u8>,
    pub rssi: Option<i16>,
    pub is_ups: bool,
}

#[derive(Debug, Clone)]
pub struct TraySnapshot {
    pub cfg: AppConfig,
    pub ble_status: BleStatus,
    pub hibernate_allowed: bool,
    pub stations: Vec<StationView>,
    pub scanned: Vec<ParsedBleDevice>,
}

impl TraySnapshot {
    /// Возвращает станцию для основной иконки трея:
    /// выбранную контрольную (UPS), либо первую добавленную (если UPS не выбран).
    pub fn primary_station(&self) -> Option<&StationView> {
        if !self.cfg.ups_sn.is_empty() {
            if let Some(st) = self.stations.iter().find(|s| s.sn == self.cfg.ups_sn) {
                return Some(st);
            }
        }
        self.stations.first()
    }

    /// Дополнительные станции (2-я, 3-я и далее) для отдельных компактных иконок трея.
    pub fn secondary_stations(&self) -> Vec<StationView> {
        let primary_sn = self.primary_station().map(|s| s.sn.as_str());
        self.stations
            .iter()
            .filter(|s| Some(s.sn.as_str()) != primary_sn)
            .cloned()
            .collect()
    }
}

// ============================================================================
// Основная несущая иконка трея (полное ПКМ-меню)
// ============================================================================

pub struct MainTray {
    pub snap: TraySnapshot,
    pub tx: mpsc::UnboundedSender<TrayCommand>,
    pub tray_ever_online: Arc<AtomicBool>,
}

impl Tray for MainTray {
    fn id(&self) -> String {
        "ecoflow-controller-main".into()
    }

    fn title(&self) -> String {
        "EcoFlow Controller".into()
    }

    fn watcher_online(&self) {
        self.tray_ever_online.store(true, Ordering::Release);
        log::info("Tray: org.kde.StatusNotifierWatcher online — icon registered");
    }

    fn watcher_offine(&self) -> bool {
        if self.tray_ever_online.load(Ordering::Acquire) {
            log::warn(
                "Tray: org.kde.StatusNotifierWatcher went offline (panel restarted/crashed); continuing in background",
            );
        } else {
            log::warn(
                "Tray: org.kde.StatusNotifierWatcher unavailable at startup (on stock GNOME install/enable AppIndicator extension)",
            );
            let _ = self.tx.send(TrayCommand::TrayUnavailableAtStartup);
        }
        true
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        let soc = self.snap.primary_station().and_then(|s| s.soc);
        vec![Icon {
            width: ICON_SIZE,
            height: ICON_SIZE,
            data: render_tray_argb32(soc),
        }]
    }

    fn tool_tip(&self) -> ToolTip {
        let s = tr(self.snap.cfg.effective_lang());
        let ble_txt = match self.snap.ble_status {
            BleStatus::Ok => s.ble_ok,
            BleStatus::Searching => s.ble_searching,
            BleStatus::BtDisabled => s.bt_disabled,
            BleStatus::BtNotFound => s.bt_not_found,
        };
        let desc = match self.snap.primary_station() {
            Some(st) => {
                let soc_s = st
                    .soc
                    .map(|v| format!("{}%", v))
                    .unwrap_or_else(|| "—".into());
                let rssi_s = st
                    .rssi
                    .map(|r| format!(" ({} dBm)", r))
                    .unwrap_or_default();
                let star = if st.is_ups { "★ " } else { "" };
                format!("{}{}: {}{} • {}", star, st.name, soc_s, rssi_s, ble_txt)
            }
            None => ble_txt.to_string(),
        };
        ToolTip {
            title: s.app_title.into(),
            description: desc,
            ..Default::default()
        }
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let lang = self.snap.cfg.effective_lang();
        let s = tr(lang);
        let ble_txt = match self.snap.ble_status {
            BleStatus::Ok => s.ble_ok,
            BleStatus::Searching => s.ble_searching,
            BleStatus::BtDisabled => s.bt_disabled,
            BleStatus::BtNotFound => s.bt_not_found,
        };
        let status_label = match self.snap.primary_station() {
            Some(st) => {
                let soc_s = st
                    .soc
                    .map(|v| format!("{}%", v))
                    .unwrap_or_else(|| "—".into());
                let star = if st.is_ups { "★ " } else { "" };
                format!("{} • {}{}: {}", ble_txt, star, st.name, soc_s)
            }
            None => ble_txt.to_string(),
        };

        // 1. Подменю «Додати станцію (BLE)»
        let mut scanned_sorted = self.snap.scanned.clone();
        sort_devices_double(&mut scanned_sorted);

        let mut add_items: Vec<MenuItem<Self>> = vec![
            StandardItem {
                label: s.menu_scan_refresh.into(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.tx.send(TrayCommand::RefreshScan);
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
        ];

        let mut any_gy = false;
        let mut grey_items: Vec<MenuItem<Self>> = Vec::new();

        for dev in &scanned_sorted {
            let soc_s = dev
                .soc
                .map(|v| format!("{}%", v))
                .unwrap_or_else(|| s.menu_passive_unavail.into());
            match dev.tier {
                DeviceTier::Green => {
                    any_gy = true;
                    let sn = dev.id.clone();
                    let name = dev.name.clone();
                    add_items.push(
                        StandardItem {
                            label: format!("🟢 EcoFlow {} ({}) — {} ({} dBm)", dev.name, dev.id, soc_s, dev.rssi),
                            activate: Box::new(move |this: &mut Self| {
                                let _ = this.tx.send(TrayCommand::AddStation {
                                    sn: sn.clone(),
                                    name: name.clone(),
                                });
                            }),
                            ..Default::default()
                        }
                        .into(),
                    );
                }
                DeviceTier::Yellow => {
                    any_gy = true;
                    let sn = dev.id.clone();
                    let name = dev.name.clone();
                    add_items.push(
                        StandardItem {
                            label: format!("🟡 {} {} — {} ({} dBm)", dev.brand, dev.name, soc_s, dev.rssi),
                            activate: Box::new(move |this: &mut Self| {
                                let _ = this.tx.send(TrayCommand::AddStation {
                                    sn: sn.clone(),
                                    name: name.clone(),
                                });
                            }),
                            ..Default::default()
                        }
                        .into(),
                    );
                }
                DeviceTier::Grey => {
                    let sn = dev.id.clone();
                    let name = dev.name.clone();
                    grey_items.push(
                        SubMenu {
                            label: format!("⚪ {} — {} ({} dBm)", dev.name, soc_s, dev.rssi),
                            submenu: vec![StandardItem {
                                label: s.menu_grey_confirm.into(),
                                activate: Box::new(move |this: &mut Self| {
                                    let _ = this.tx.send(TrayCommand::AddStation {
                                        sn: sn.clone(),
                                        name: name.clone(),
                                    });
                                }),
                                ..Default::default()
                            }
                            .into()],
                            ..Default::default()
                        }
                        .into(),
                    );
                }
            }
        }

        if !any_gy {
            add_items.push(
                StandardItem {
                    label: s.menu_scan_empty.into(),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
            );
        }

        if !grey_items.is_empty() {
            add_items.push(MenuItem::Separator);
            add_items.push(
                SubMenu {
                    label: s.menu_grey_other.into(),
                    submenu: grey_items,
                    ..Default::default()
                }
                .into(),
            );
        }

        // 2. Подменю «Мої станції»
        let my_stations_items: Vec<MenuItem<Self>> = if self.snap.stations.is_empty() {
            vec![StandardItem {
                label: s.menu_no_stations.into(),
                enabled: false,
                ..Default::default()
            }
            .into()]
        } else {
            self.snap
                .stations
                .iter()
                .map(|st| {
                    let soc_s = st
                        .soc
                        .map(|v| format!("{}%", v))
                        .unwrap_or_else(|| "—".into());
                    let star = if st.is_ups { "★ " } else { "" };
                    let sn_ups = st.sn.clone();
                    let sn_del = st.sn.clone();
                    SubMenu {
                        label: format!("{}{} ({}) — {}", star, st.name, st.sn, soc_s),
                        submenu: vec![
                            StandardItem {
                                label: s.menu_make_primary.into(),
                                enabled: !st.is_ups,
                                activate: Box::new(move |this: &mut Self| {
                                    let _ = this.tx.send(TrayCommand::SetUps(sn_ups.clone()));
                                }),
                                ..Default::default()
                            }
                            .into(),
                            StandardItem {
                                label: s.menu_remove.into(),
                                activate: Box::new(move |this: &mut Self| {
                                    let _ = this.tx.send(TrayCommand::RemoveStation(sn_del.clone()));
                                }),
                                ..Default::default()
                            }
                            .into(),
                        ],
                        ..Default::default()
                    }
                    .into()
                })
                .collect()
        };

        // 3. Подменю «Критичний заряд (ДБЖ)»
        let has_ups = !self.snap.cfg.ups_sn.is_empty();
        let mut ups_options = vec![RadioItem {
            label: s.menu_ups_none.into(),
            ..Default::default()
        }];
        let mut ups_sel = 0usize;
        let ups_sns: Vec<String> = self.snap.stations.iter().map(|x| x.sn.clone()).collect();
        for (i, st) in self.snap.stations.iter().enumerate() {
            ups_options.push(RadioItem {
                label: format!("{} ({})", st.name, st.sn),
                ..Default::default()
            });
            if st.sn == self.snap.cfg.ups_sn {
                ups_sel = i + 1;
            }
        }

        let thresh_sel = THRESHOLD_PRESETS
            .iter()
            .position(|&p| p == self.snap.cfg.critical_threshold)
            .unwrap_or(1);
        let timer_sel = TIMER_PRESETS
            .iter()
            .position(|&t| t == self.snap.cfg.critical_timer_sec)
            .unwrap_or(2);
        let hib_label = if self.snap.hibernate_allowed {
            s.act_hibernate
        } else {
            s.act_hibernate_disabled
        };

        let critical_menu = SubMenu {
            label: s.menu_critical.into(),
            submenu: vec![
                RadioGroup {
                    selected: ups_sel,
                    select: Box::new(move |this: &mut Self, idx| {
                        let sn = if idx == 0 {
                            String::new()
                        } else {
                            ups_sns.get(idx - 1).cloned().unwrap_or_default()
                        };
                        let _ = this.tx.send(TrayCommand::SetUps(sn));
                    }),
                    options: ups_options,
                }
                .into(),
                MenuItem::Separator,
                SubMenu {
                    label: format!("{}: {}%", s.menu_threshold, self.snap.cfg.critical_threshold),
                    enabled: has_ups,
                    submenu: vec![RadioGroup {
                        selected: thresh_sel,
                        select: Box::new(|this: &mut Self, idx| {
                            if let Some(&v) = THRESHOLD_PRESETS.get(idx) {
                                let _ = this.tx.send(TrayCommand::SetThreshold(v));
                            }
                        }),
                        options: THRESHOLD_PRESETS
                            .iter()
                            .map(|&v| RadioItem {
                                label: format!("{}%", v),
                                ..Default::default()
                            })
                            .collect(),
                    }
                    .into()],
                    ..Default::default()
                }
                .into(),
                SubMenu {
                    label: format!(
                        "{}: {}{}",
                        s.menu_timer, self.snap.cfg.critical_timer_sec, s.notif_sec_suffix
                    ),
                    enabled: has_ups,
                    submenu: vec![RadioGroup {
                        selected: timer_sel,
                        select: Box::new(|this: &mut Self, idx| {
                            if let Some(&v) = TIMER_PRESETS.get(idx) {
                                let _ = this.tx.send(TrayCommand::SetTimer(v));
                            }
                        }),
                        options: TIMER_PRESETS
                            .iter()
                            .map(|&v| RadioItem {
                                label: format!("{}{}", v, s.notif_sec_suffix),
                                ..Default::default()
                            })
                            .collect(),
                    }
                    .into()],
                    ..Default::default()
                }
                .into(),
                SubMenu {
                    label: s.menu_action.into(),
                    enabled: has_ups,
                    submenu: vec![RadioGroup {
                        selected: self.snap.cfg.critical_action.to_index(),
                        select: Box::new(|this: &mut Self, idx| {
                            let _ = this
                                .tx
                                .send(TrayCommand::SetAction(CriticalAction::from_index(idx)));
                        }),
                        options: vec![
                            RadioItem {
                                label: s.act_suspend.into(),
                                ..Default::default()
                            },
                            RadioItem {
                                label: hib_label.into(),
                                ..Default::default()
                            },
                            RadioItem {
                                label: s.act_poweroff.into(),
                                ..Default::default()
                            },
                            RadioItem {
                                label: s.act_notify_only.into(),
                                ..Default::default()
                            },
                        ],
                    }
                    .into()],
                    ..Default::default()
                }
                .into(),
                MenuItem::Separator,
                StandardItem {
                    label: s.menu_test_alert.into(),
                    activate: Box::new(|this: &mut Self| {
                        let _ = this.tx.send(TrayCommand::TestAlert);
                    }),
                    ..Default::default()
                }
                .into(),
            ],
            ..Default::default()
        };

        // 4. Подменю «Налаштування»
        let mut settings_items: Vec<MenuItem<Self>> = vec![
            CheckmarkItem {
                label: s.menu_autostart.into(),
                checked: self.snap.cfg.autostart,
                activate: Box::new(|this: &mut Self| {
                    let _ = this.tx.send(TrayCommand::ToggleAutostart);
                }),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: s.menu_logging.into(),
                checked: self.snap.cfg.logging_enabled,
                activate: Box::new(|this: &mut Self| {
                    let _ = this.tx.send(TrayCommand::ToggleLogging);
                }),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: s.menu_dump_raw_ble.into(),
                checked: self.snap.cfg.dump_raw_ble,
                enabled: self.snap.cfg.logging_enabled,
                activate: Box::new(|this: &mut Self| {
                    let _ = this.tx.send(TrayCommand::ToggleDumpRaw);
                }),
                ..Default::default()
            }
            .into(),
            SubMenu {
                label: s.menu_language.into(),
                submenu: vec![RadioGroup {
                    selected: if lang == Lang::Uk { 0 } else { 1 },
                    select: Box::new(|this: &mut Self, idx| {
                        let new_lang = if idx == 0 { Lang::Uk } else { Lang::En };
                        let _ = this.tx.send(TrayCommand::SetLang(new_lang));
                    }),
                    options: vec![
                        RadioItem {
                            label: "Українська".into(),
                            ..Default::default()
                        },
                        RadioItem {
                            label: "English".into(),
                            ..Default::default()
                        },
                    ],
                }
                .into()],
                ..Default::default()
            }
            .into(),
        ];
        if self.snap.cfg.logging_enabled {
            settings_items.push(
                StandardItem {
                    label: s.menu_open_log.into(),
                    activate: Box::new(|this: &mut Self| {
                        let _ = this.tx.send(TrayCommand::OpenLog);
                    }),
                    ..Default::default()
                }
                .into(),
            );
        }
        let settings_menu = SubMenu {
            label: s.menu_settings.into(),
            submenu: settings_items,
            ..Default::default()
        };

        let mut root_items: Vec<MenuItem<Self>> = vec![
            StandardItem {
                label: status_label,
                enabled: false,
                ..Default::default()
            }
            .into(),
        ];

        // Если на основной иконке есть станция, показываем быстрые действия прямо в корневом меню
        // (как на доп. иконках): «★ Make primary (UPS)» (если ещё не ДБЖ) и «✕ Remove».
        if let Some(st) = self.snap.primary_station() {
            if !st.is_ups {
                let sn_ups = st.sn.clone();
                root_items.push(
                    StandardItem {
                        label: s.menu_make_primary.into(),
                        activate: Box::new(move |this: &mut Self| {
                            let _ = this.tx.send(TrayCommand::SetUps(sn_ups.clone()));
                        }),
                        ..Default::default()
                    }
                    .into(),
                );
            }
            let sn_del = st.sn.clone();
            root_items.push(
                StandardItem {
                    label: s.menu_remove.into(),
                    activate: Box::new(move |this: &mut Self| {
                        let _ = this.tx.send(TrayCommand::RemoveStation(sn_del.clone()));
                    }),
                    ..Default::default()
                }
                .into(),
            );
        }

        root_items.extend([
            MenuItem::Separator,
            SubMenu {
                label: s.menu_add_station.into(),
                submenu: add_items,
                ..Default::default()
            }
            .into(),
            SubMenu {
                label: s.menu_my_stations.into(),
                submenu: my_stations_items,
                ..Default::default()
            }
            .into(),
            critical_menu.into(),
            settings_menu.into(),
            MenuItem::Separator,
            StandardItem {
                label: s.menu_quit.into(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.tx.send(TrayCommand::Quit);
                }),
                ..Default::default()
            }
            .into(),
        ]);

        root_items
    }
}

// ============================================================================
// Дополнительная компактная иконка трея (2-я, 3-я и далее станции)
// ============================================================================

pub struct SecondaryTray {
    pub station: StationView,
    pub lang: Lang,
    pub tx: mpsc::UnboundedSender<TrayCommand>,
}

impl Tray for SecondaryTray {
    fn id(&self) -> String {
        format!("ecoflow-controller-{}", self.station.sn)
    }

    fn title(&self) -> String {
        self.station.name.clone()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        vec![Icon {
            width: ICON_SIZE,
            height: ICON_SIZE,
            data: render_tray_argb32(self.station.soc),
        }]
    }

    fn tool_tip(&self) -> ToolTip {
        let soc_s = self
            .station
            .soc
            .map(|v| format!("{}%", v))
            .unwrap_or_else(|| "—".into());
        let rssi_s = self
            .station
            .rssi
            .map(|r| format!(" ({} dBm)", r))
            .unwrap_or_default();
        ToolTip {
            title: self.station.name.clone(),
            description: format!("{}{}", soc_s, rssi_s),
            ..Default::default()
        }
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let s = tr(self.lang);
        let soc_s = self
            .station
            .soc
            .map(|v| format!("{}%", v))
            .unwrap_or_else(|| "—".into());
        let rssi_s = self
            .station
            .rssi
            .map(|r| format!(" ({} dBm)", r))
            .unwrap_or_default();
        let sn_ups = self.station.sn.clone();
        let sn_del = self.station.sn.clone();

        vec![
            StandardItem {
                label: format!("{} — {}{}", self.station.name, soc_s, rssi_s),
                enabled: false,
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: s.menu_make_primary.into(),
                activate: Box::new(move |this: &mut Self| {
                    let _ = this.tx.send(TrayCommand::SetUps(sn_ups.clone()));
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: s.menu_remove.into(),
                activate: Box::new(move |this: &mut Self| {
                    let _ = this.tx.send(TrayCommand::RemoveStation(sn_del.clone()));
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

// ============================================================================
// Менеджер мультистанционного трея (1 основная + N дополнительных иконок)
// ============================================================================

pub struct MultiTrayManager {
    tx: mpsc::UnboundedSender<TrayCommand>,
    main_handle: Arc<Mutex<Handle<MainTray>>>,
    last_snap: Arc<Mutex<TraySnapshot>>,
    secondary: HashMap<String, Handle<SecondaryTray>>,
}

fn spawn_tray_service<T: Tray + Send + 'static>(svc: TrayService<T>, label: &'static str) {
    std::thread::spawn(move || {
        if let Err(e) = svc.run() {
            log::warn(&format!("Tray ({}) service exited with D-Bus error: {}", label, e));
        }
    });
}

impl MultiTrayManager {
    pub fn start(
        initial: TraySnapshot,
        tx: mpsc::UnboundedSender<TrayCommand>,
        tray_ever_online: Arc<AtomicBool>,
        stop_flag: Arc<AtomicBool>,
        is_autostart: bool,
    ) -> Self {
        let last_snap = Arc::new(Mutex::new(initial.clone()));
        let main_svc = TrayService::new(MainTray {
            snap: initial.clone(),
            tx: tx.clone(),
            tray_ever_online: tray_ever_online.clone(),
        });
        let main_handle = Arc::new(Mutex::new(main_svc.handle()));

        // Запускаем основной трей в потоке без `.unwrap()`; при `--autostart` и ранней ошибке D-Bus
        // повторяем попытку в пределах 10-секундного стартового окна.
        let handle_ref = main_handle.clone();
        let snap_ref = last_snap.clone();
        let tx_ref = tx.clone();
        std::thread::spawn(move || {
            let started_at = Instant::now();
            let mut svc = main_svc;
            loop {
                match svc.run() {
                    Ok(()) => break,
                    Err(e) => {
                        log::warn(&format!("Tray (main) D-Bus error: {}", e));
                        if !is_autostart
                            || stop_flag.load(Ordering::Relaxed)
                            || tray_ever_online.load(Ordering::Acquire)
                            || started_at.elapsed() >= Duration::from_secs(10)
                        {
                            break;
                        }
                        std::thread::sleep(Duration::from_secs(1));
                        if stop_flag.load(Ordering::Relaxed)
                            || tray_ever_online.load(Ordering::Acquire)
                        {
                            break;
                        }
                        let snap = snap_ref
                            .lock()
                            .map(|g| g.clone())
                            .unwrap_or_else(|_| initial.clone());
                        svc = TrayService::new(MainTray {
                            snap,
                            tx: tx_ref.clone(),
                            tray_ever_online: tray_ever_online.clone(),
                        });
                        if let Ok(mut h) = handle_ref.lock() {
                            *h = svc.handle();
                        }
                    }
                }
            }
        });

        let mut mgr = Self {
            tx,
            main_handle,
            last_snap,
            secondary: HashMap::new(),
        };
        let snap_opt = mgr.last_snap.lock().ok().map(|g| g.clone());
        if let Some(snap) = snap_opt {
            mgr.sync(snap);
        }
        mgr
    }

    pub fn sync(&mut self, snap: TraySnapshot) {
        let lang = snap.cfg.effective_lang();
        let sec_list = snap.secondary_stations();

        if let Ok(mut last) = self.last_snap.lock() {
            *last = snap.clone();
        }
        if let Ok(h) = self.main_handle.lock() {
            h.update(|t| {
                t.snap = snap;
            });
        }

        // Убираем лишние доп. иконки
        let keep_sns: Vec<String> = sec_list.iter().map(|s| s.sn.clone()).collect();
        self.secondary.retain(|sn, handle| {
            if keep_sns.contains(sn) {
                true
            } else {
                handle.shutdown();
                false
            }
        });

        // Обновляем существующие и поднимаем новые доп. иконки
        for st in sec_list {
            if let Some(handle) = self.secondary.get(&st.sn) {
                let st_clone = st.clone();
                handle.update(move |t| {
                    t.station = st_clone;
                    t.lang = lang;
                });
            } else {
                let svc = TrayService::new(SecondaryTray {
                    station: st.clone(),
                    lang,
                    tx: self.tx.clone(),
                });
                let h = svc.handle();
                spawn_tray_service(svc, "secondary");
                self.secondary.insert(st.sn, h);
            }
        }
    }

    pub fn shutdown(mut self) {
        for (_, h) in self.secondary.drain() {
            h.shutdown();
        }
        if let Ok(h) = self.main_handle.lock() {
            h.shutdown();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has_root_label(tray: &MainTray, label: &str) -> bool {
        tray.menu().iter().any(|item| match item {
            MenuItem::Standard(st) => st.label == label,
            _ => false,
        })
    }

    #[test]
    fn main_tray_shows_make_primary_and_remove_for_first_station() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let ever_online = Arc::new(AtomicBool::new(false));

        // 0 станций -> ни Make primary, ни Remove нет
        let empty = MainTray {
            snap: TraySnapshot {
                cfg: AppConfig::default(),
                ble_status: BleStatus::Ok,
                hibernate_allowed: false,
                stations: vec![],
                scanned: vec![],
            },
            tx: tx.clone(),
            tray_ever_online: ever_online.clone(),
        };
        let s = tr(empty.snap.cfg.effective_lang());
        assert!(!has_root_label(&empty, s.menu_make_primary));
        assert!(!has_root_label(&empty, s.menu_remove));

        // 1-я станция добавлена, но UPS не выбран -> оба пункта есть в корневом меню
        let mut cfg = AppConfig::default();
        cfg.add_station("D3N1", "DELTA 3");
        let first_not_ups = MainTray {
            snap: TraySnapshot {
                cfg: cfg.clone(),
                ble_status: BleStatus::Ok,
                hibernate_allowed: false,
                stations: vec![StationView {
                    sn: "D3N1".into(),
                    name: "DELTA 3".into(),
                    soc: Some(94),
                    rssi: Some(-68),
                    is_ups: false,
                }],
                scanned: vec![],
            },
            tx: tx.clone(),
            tray_ever_online: ever_online.clone(),
        };
        assert!(has_root_label(&first_not_ups, s.menu_make_primary));
        assert!(has_root_label(&first_not_ups, s.menu_remove));

        // После выбора UPS -> Make primary исчезает, Remove остаётся
        cfg.ups_sn = "D3N1".into();
        let first_is_ups = MainTray {
            snap: TraySnapshot {
                cfg,
                ble_status: BleStatus::Ok,
                hibernate_allowed: false,
                stations: vec![StationView {
                    sn: "D3N1".into(),
                    name: "DELTA 3".into(),
                    soc: Some(94),
                    rssi: Some(-68),
                    is_ups: true,
                }],
                scanned: vec![],
            },
            tx,
            tray_ever_online: ever_online,
        };
        assert!(!has_root_label(&first_is_ups, s.menu_make_primary));
        assert!(has_root_label(&first_is_ups, s.menu_remove));
    }
}
