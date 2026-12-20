#![windows_subsystem = "windows"]

mod ble;
mod ble_parsers;
mod config;
mod engine;
mod i18n;
mod log;
mod power;
mod ui;
mod updater;

use crate::ble::{BleEvent, BleWatcherHandle};
use crate::config::{load_config, save_config, AppConfig};
use crate::engine::{BleStatus, Engine};
use crate::i18n::tr;
use crate::ui::settings::SettingsWindow;
use crate::ui::theme::to_wide;
use crate::ui::toast::{ToastMode, ToastWindow};
use crate::ui::tray::{TrayIcon, ID_MENU_EXIT, ID_MENU_SETTINGS, ID_MENU_WIDGET};
use crate::ui::widget::{WidgetAppearance, WidgetWindow};
use crate::ui::{
    WM_BLE_WAKE, WM_OPEN_LOG, WM_SETTINGS_CHANGED, WM_SETTINGS_CLOSED, WM_TEST_ALERT,
    WM_TOAST_CANCEL, WM_TOAST_NOW, WM_TOAST_UPD_OPEN, WM_TOAST_UPD_SKIP, WM_TRAY,
    WM_UPDATE_AVAIL, WM_WIDGET_MOVED, WM_WIDGET_RCLICK,
};
use crate::updater::UpdateInfo;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetWindowLongPtrW, KillTimer, PostMessageW, PostQuitMessage, RegisterClassW,
    RegisterWindowMessageW, SetTimer, SetWindowLongPtrW, TranslateMessage, GWLP_USERDATA, MSG,
    PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, WINDOW_EX_STYLE, WM_COMMAND, WM_DESTROY,
    WM_DISPLAYCHANGE, WM_LBUTTONUP, WM_POWERBROADCAST, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_TIMER,
    WNDCLASSW, WS_OVERLAPPED,
};

const MAIN_CLASS: &str = "EcoFlowControllerV1Main";
const MUTEX_NAME: &str = "Local\\EcoFlowController_v1";
const TIMER_TICK: usize = 1;
const TIMER_WAKE_BLE: usize = 2;
const RESUME_WATCHDOG_SECS: u64 = 25;

struct AppState {
    hwnd: HWND,
    h_mutex: HANDLE,
    wm_taskbar_created: u32,
    cfg: Arc<Mutex<AppConfig>>,
    last_autostart: bool,
    engine: Engine,
    ble_rx: mpsc::Receiver<BleEvent>,
    ble_handle: BleWatcherHandle,
    resume_watchdog_since: Option<Instant>,
    updates_enabled: Arc<AtomicBool>,
    updater_stop: Arc<AtomicBool>,
    pending_update: Arc<Mutex<Option<UpdateInfo>>>,
    tray: TrayIcon,
    widget: WidgetWindow,
    toast: ToastWindow,
    settings: SettingsWindow,
}

impl AppState {
    fn cfg_snapshot(&self) -> AppConfig {
        self.cfg
            .lock()
            .map(|c| c.clone())
            .unwrap_or_default()
    }

    fn tray_tooltip(&self, cfg: &AppConfig, now: Instant) -> String {
        let lang = cfg.effective_lang();
        let s = tr(lang);
        let status = match self.engine.ble_status(now) {
            BleStatus::Ok => s.tray_ble_ok,
            BleStatus::Searching => s.tray_ble_searching,
            BleStatus::BtDisabled => s.tray_bt_disabled,
            BleStatus::BtNotFound => s.tray_bt_not_found,
        };
        if !cfg.ups_sn.is_empty() {
            if let Some(soc) = self.engine.station_soc(&cfg.ups_sn, now) {
                let name = cfg
                    .stations
                    .iter()
                    .find(|x| x.sn == cfg.ups_sn)
                    .map(|x| x.name.as_str())
                    .unwrap_or("UPS");
                return format!("{} • {}: {}% ({})", s.app_title, name, soc, status);
            }
        }
        format!("{} • {}", s.app_title, status)
    }

    fn refresh_ui(&mut self, now: Instant) {
        let cfg = self.cfg_snapshot();
        let lang = cfg.effective_lang();
        let tip = self.tray_tooltip(&cfg, now);
        self.tray.update_tooltip(&tip);
        if self.widget.is_open() {
            let rows = self.engine.widget_rows(&cfg, now);
            let app = WidgetAppearance {
                opacity: cfg.widget_opacity,
                show_clock: cfg.show_clock,
                clock_win_accent: cfg.clock_win_accent,
                ble_active: self.engine.ble_status(now) == BleStatus::Ok,
            };
            self.widget.update(rows, lang, app);
        }
        if self.settings.is_open() {
            self.settings.update_ble_status(self.engine.ble_status(now));
        }
    }

    fn toggle_widget(&mut self) {
        let now = Instant::now();
        let mut cfg = self.cfg_snapshot();
        if self.widget.is_open() {
            self.widget.hide();
            cfg.widget_visible = false;
        } else {
            let rows = self.engine.widget_rows(&cfg, now);
            let app = WidgetAppearance {
                opacity: cfg.widget_opacity,
                show_clock: cfg.show_clock,
                clock_win_accent: cfg.clock_win_accent,
                ble_active: self.engine.ble_status(now) == BleStatus::Ok,
            };
            self.widget.show(
                self.hwnd,
                cfg.widget_x,
                cfg.widget_y,
                rows,
                cfg.effective_lang(),
                app,
            );
            cfg.widget_visible = true;
        }
        if let Ok(mut guard) = self.cfg.lock() {
            guard.widget_visible = cfg.widget_visible;
        }
        save_config(&cfg);
    }

    fn drain_ble(&mut self) {
        let cfg = self.cfg_snapshot();
        let now = Instant::now();
        let mut any = false;
        while let Ok(ev) = self.ble_rx.try_recv() {
            any = true;
            match ev {
                BleEvent::Hardware(hw) => self.engine.set_hardware_state(hw),
                BleEvent::Beacon { sn, soc } => {
                    self.resume_watchdog_since = None;
                    self.engine.on_beacon(&sn, soc, &cfg, now);
                }
            }
        }
        if any {
            self.refresh_ui(now);
        }
    }

    fn restart_self_process(&mut self) {
        log::warn("Wake watchdog: BLE silent after sleep/hibernate — restarting process");
        self.ble_handle.shutdown();
        self.updater_stop.store(true, Ordering::Relaxed);
        if !self.h_mutex.0.is_null() {
            unsafe {
                let _ = CloseHandle(self.h_mutex);
            }
            self.h_mutex = HANDLE::default();
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Err(e) = std::process::Command::new(&exe).spawn() {
                log::err(&format!("Self-restart spawn failed: {}", e));
                return;
            }
        }
        unsafe {
            PostQuitMessage(0);
        }
    }
}

fn main() {
    // 1. Single-instance named mutex
    let mutex_name = to_wide(MUTEX_NAME);
    let h_mutex = unsafe { CreateMutexW(None, true, PCWSTR(mutex_name.as_ptr())) };
    let Ok(h_mutex) = h_mutex else {
        return;
    };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        unsafe {
            let _ = CloseHandle(h_mutex);
        }
        return;
    }

    // 2. Enable forced dark mode for Win32/uxtheme controls (works on Windows Light Mode)
    ui::theme::init_dark_mode();

    // 3. Load config (touches mtime on startup)
    let mut initial_cfg = load_config();
    log::set_enabled(initial_cfg.logging_enabled);
    log::info(&format!(
        "EcoFlow Controller v{} starting",
        updater::CURRENT_VERSION
    ));
    // Sync autostart state with registry if needed
    initial_cfg.autostart = power::is_autostart_hkcu();
    let cfg = Arc::new(Mutex::new(initial_cfg.clone()));

    // 3. Register hidden main window
    let cls = to_wide(MAIN_CLASS);
    let taskbar_msg_name = to_wide("TaskbarCreated");
    let wm_taskbar_created =
        unsafe { RegisterWindowMessageW(PCWSTR(taskbar_msg_name.as_ptr())) };

    let hwnd = unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(main_wnd_proc),
            hInstance: hinst.into(),
            lpszClassName: PCWSTR(cls.as_ptr()),
            ..Default::default()
        };
        RegisterClassW(&wc);

        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(cls.as_ptr()),
            PCWSTR::null(),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            hinst,
            None,
        )
        .unwrap_or_default()
    };

    if hwnd.0.is_null() {
        log::err("Failed to create main window");
        unsafe {
            let _ = CloseHandle(h_mutex);
        }
        return;
    }

    // 4. Spawn passive BLE watcher
    let (ble_tx, ble_rx) = mpsc::channel::<BleEvent>();
    let hwnd_raw = hwnd.0 as isize;
    let ble_handle = ble::spawn_ble_watcher(ble_tx, move || unsafe {
        let _ = PostMessageW(HWND(hwnd_raw as *mut _), WM_BLE_WAKE, WPARAM(0), LPARAM(0));
    });

    // 5. Spawn GitHub Releases updater (20s delay, then every 24h)
    let updates_enabled = Arc::new(AtomicBool::new(initial_cfg.check_updates));
    let updater_stop = Arc::new(AtomicBool::new(false));
    let pending_update: Arc<Mutex<Option<UpdateInfo>>> = Arc::new(Mutex::new(None));
    updater::spawn_updater(
        hwnd_raw,
        WM_UPDATE_AVAIL,
        updates_enabled.clone(),
        updater_stop.clone(),
        pending_update.clone(),
    );

    // 6. Initialize tray & optional widget
    let mut tray = TrayIcon::new(hwnd);
    let engine = Engine::new();
    let mut widget = WidgetWindow::new_hidden();

    let init_lang = initial_cfg.effective_lang();
    tray.add(tr(init_lang).app_title);

    if initial_cfg.widget_visible {
        let rows = engine.widget_rows(&initial_cfg, Instant::now());
        let app = WidgetAppearance {
            opacity: initial_cfg.widget_opacity,
            show_clock: initial_cfg.show_clock,
            clock_win_accent: initial_cfg.clock_win_accent,
            ble_active: false,
        };
        widget.show(
            hwnd,
            initial_cfg.widget_x,
            initial_cfg.widget_y,
            rows,
            init_lang,
            app,
        );
    }

    let state = Box::new(AppState {
        hwnd,
        h_mutex,
        wm_taskbar_created,
        cfg,
        last_autostart: initial_cfg.autostart,
        engine,
        ble_rx,
        ble_handle,
        resume_watchdog_since: None,
        updates_enabled,
        updater_stop,
        pending_update,
        tray,
        widget,
        toast: ToastWindow::new_hidden(),
        settings: SettingsWindow::new_closed(),
    });
    let state_ptr = Box::into_raw(state);

    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
        let _ = SetTimer(hwnd, TIMER_TICK, 1000, None);

        // 7. Zero-CPU idle GetMessageW loop
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = KillTimer(hwnd, TIMER_TICK);
        let _ = KillTimer(hwnd, TIMER_WAKE_BLE);
        let _ = DestroyWindow(hwnd);
    }

    log::info("EcoFlow Controller exited cleanly");
}

unsafe extern "system" fn main_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let app = &mut *ptr;

    if msg == app.wm_taskbar_created && app.wm_taskbar_created != 0 {
        log::info("TaskbarCreated received: restoring tray icon");
        let cfg = app.cfg_snapshot();
        let tip = app.tray_tooltip(&cfg, Instant::now());
        app.tray.readd(&tip);
        return LRESULT(0);
    }

    match msg {
        WM_POWERBROADCAST => {
            if wparam.0 == PBT_APMRESUMEAUTOMATIC as usize
                || wparam.0 == PBT_APMRESUMESUSPEND as usize
            {
                log::info("System resume (Sleep/Hibernate): scheduling BLE restart & watchdog");
                let now = Instant::now();
                let cfg = app.cfg_snapshot();
                app.engine.on_system_resume(&cfg, now);
                app.toast.close();
                if app.resume_watchdog_since.is_none() {
                    app.resume_watchdog_since = Some(now);
                }
                let _ = SetTimer(hwnd, TIMER_WAKE_BLE, 4000, None);
            }
            LRESULT(1)
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            if let Some((cx, cy)) = app.widget.clamp_on_display_change() {
                if let Ok(mut cfg) = app.cfg.lock() {
                    cfg.widget_x = cx;
                    cfg.widget_y = cy;
                    save_config(&cfg);
                }
            }
            LRESULT(0)
        }
        WM_TRAY => {
            let ev = (lparam.0 & 0xFFFF) as u32;
            match ev {
                WM_LBUTTONUP => app.toggle_widget(),
                WM_RBUTTONUP => {
                    let cfg = app.cfg_snapshot();
                    app.tray.show_context_menu(
                        cfg.effective_lang(),
                        app.engine.ble_status(Instant::now()),
                        app.widget.is_open(),
                    );
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_WIDGET_RCLICK => {
            let cfg = app.cfg_snapshot();
            app.tray.show_context_menu(
                cfg.effective_lang(),
                app.engine.ble_status(Instant::now()),
                app.widget.is_open(),
            );
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = wparam.0 & 0xFFFF;
            match id {
                ID_MENU_WIDGET => app.toggle_widget(),
                ID_MENU_SETTINGS => {
                    let status = app.engine.ble_status(Instant::now());
                    app.settings
                        .open(hwnd, app.tray.icon(), app.cfg.clone(), status);
                }
                ID_MENU_EXIT => {
                    PostQuitMessage(0);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_BLE_WAKE => {
            app.drain_ble();
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_WAKE_BLE {
                let _ = KillTimer(hwnd, TIMER_WAKE_BLE);
                app.ble_handle.request_restart();
                return LRESULT(0);
            }
            if wparam.0 == TIMER_TICK {
                let now = Instant::now();
                app.refresh_ui(now);

                // Tick active toast countdown
                if let Some(execute_real) = app.toast.tick_countdown() {
                    if let Some(ToastMode::Critical { action, is_test, .. }) =
                        app.toast.current_mode()
                    {
                        if execute_real {
                            app.toast.close();
                            app.engine.critical_toast_active = false;
                            power::execute_critical_action(action);
                        } else if is_test {
                            // Если это тест и остался 0 — закрываем
                            if let Some(ToastMode::Critical { remaining_sec, .. }) =
                                app.toast.current_mode()
                            {
                                if remaining_sec <= 1 {
                                    app.toast.close();
                                }
                            }
                        }
                    }
                }

                // Check engine for confirmed critical battery
                let cfg = app.cfg_snapshot();
                if let Some(trig) = app.engine.tick(&cfg, now) {
                    app.toast.show(
                        hwnd,
                        cfg.effective_lang(),
                        ToastMode::Critical {
                            is_test: false,
                            station_name: trig.station_name,
                            soc: trig.soc,
                            remaining_sec: trig.timer_sec,
                            action: trig.action,
                        },
                    );
                }

                // Watchdog после сна/гибернации: если за 25с BLE не ожил при доступном BT — перезапуск процесса
                if let Some(since) = app.resume_watchdog_since {
                    if now.duration_since(since) >= Duration::from_secs(RESUME_WATCHDOG_SECS) {
                        app.resume_watchdog_since = None;
                        let st = app.engine.ble_status(now);
                        if !cfg.stations.is_empty()
                            && !matches!(st, BleStatus::BtDisabled | BleStatus::BtNotFound | BleStatus::Ok)
                        {
                            app.restart_self_process();
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_WIDGET_MOVED => {
            let x = wparam.0 as isize as i32;
            let y = lparam.0 as i32;
            if let Ok(mut cfg) = app.cfg.lock() {
                cfg.widget_x = x;
                cfg.widget_y = y;
                save_config(&cfg);
            }
            LRESULT(0)
        }
        WM_SETTINGS_CHANGED => {
            let cfg = app.cfg_snapshot();
            if cfg.autostart != app.last_autostart {
                if let Err(e) = power::set_autostart_hkcu(cfg.autostart) {
                    log::warn(&format!("Autostart HKCU error: {}", e));
                }
                app.last_autostart = cfg.autostart;
            }
            app.updates_enabled
                .store(cfg.check_updates, Ordering::Relaxed);
            log::set_enabled(cfg.logging_enabled);
            app.engine.on_config_updated(&cfg);
            if cfg.ups_sn.is_empty() {
                if let Some(ToastMode::Critical { is_test: false, .. }) = app.toast.current_mode() {
                    app.toast.close();
                }
            }
            save_config(&cfg);
            app.toast.set_lang(cfg.effective_lang());
            app.refresh_ui(Instant::now());
            LRESULT(0)
        }
        WM_SETTINGS_CLOSED => {
            app.settings.mark_closed();
            LRESULT(0)
        }
        WM_TEST_ALERT => {
            let cfg = app.cfg_snapshot();
            let now = Instant::now();
            let name = cfg
                .stations
                .iter()
                .find(|s| s.sn == cfg.ups_sn)
                .map(|s| s.name.clone())
                .unwrap_or_else(|| "EcoFlow UPS".to_string());
            let soc = app
                .engine
                .station_soc(&cfg.ups_sn, now)
                .unwrap_or(cfg.critical_threshold);
            app.toast.show(
                hwnd,
                cfg.effective_lang(),
                ToastMode::Critical {
                    is_test: true,
                    station_name: name,
                    soc,
                    remaining_sec: cfg.critical_timer_sec,
                    action: cfg.critical_action,
                },
            );
            LRESULT(0)
        }
        WM_OPEN_LOG => {
            let path = log::ensure_log_exists();
            power::open_file(&path);
            LRESULT(0)
        }
        WM_TOAST_NOW => {
            if let Some(ToastMode::Critical {
                is_test, action, ..
            }) = app.toast.current_mode()
            {
                app.toast.close();
                if !is_test {
                    app.engine.critical_toast_active = false;
                    power::execute_critical_action(action);
                }
            }
            LRESULT(0)
        }
        WM_TOAST_CANCEL => {
            if let Some(ToastMode::Critical { is_test, .. }) = app.toast.current_mode() {
                app.toast.close();
                if !is_test {
                    let cfg = app.cfg_snapshot();
                    app.engine.on_critical_cancelled(&cfg, Instant::now());
                }
            }
            LRESULT(0)
        }
        WM_UPDATE_AVAIL => {
            let info = app.pending_update.lock().ok().and_then(|mut g| g.take());
            if let Some(upd) = info {
                let cfg = app.cfg_snapshot();
                if cfg.check_updates && cfg.skipped_version != upd.version && !app.toast.is_open() {
                    app.toast.show(
                        hwnd,
                        cfg.effective_lang(),
                        ToastMode::Update {
                            version: upd.version,
                            url: upd.url,
                        },
                    );
                }
            }
            LRESULT(0)
        }
        WM_TOAST_UPD_OPEN => {
            if let Some(ToastMode::Update { url, .. }) = app.toast.current_mode() {
                power::open_url(&url);
            }
            app.toast.close();
            LRESULT(0)
        }
        WM_TOAST_UPD_SKIP => {
            if let Some(ToastMode::Update { version, .. }) = app.toast.current_mode() {
                if let Ok(mut cfg) = app.cfg.lock() {
                    cfg.skipped_version = version;
                    save_config(&cfg);
                }
            }
            app.toast.close();
            LRESULT(0)
        }
        WM_DESTROY => {
            app.ble_handle.shutdown();
            app.updater_stop.store(true, Ordering::Relaxed);
            app.toast.close();
            app.widget.hide();
            app.settings.close();
            app.tray.remove();
            if !app.h_mutex.0.is_null() {
                let _ = CloseHandle(app.h_mutex);
                app.h_mutex = HANDLE::default();
            }
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(ptr));
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
