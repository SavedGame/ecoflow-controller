//! Окно настроек EcoFlow Controller v1.0 (только «X», без Save/Apply, без «?»).
//! Содержит 3 блока (Станции + модальный BLE-сканер, Критический заряд, Общие)
//! и нижнюю строку статуса BLE + кнопку «Лог».
//! При закрытии полностью уничтожается (DestroyWindow).

use crate::config::{AppConfig, CriticalAction};
use crate::engine::BleStatus;
use crate::i18n::{tr, Lang};
use crate::power;
use crate::ui::scanner::open_ble_scanner_modal;
use crate::ui::theme::{
    apply_control_dark_theme, apply_dark_dwm, create_brush, create_segoe_font, rgb, to_wide,
    ACCENT_RED, BG_MAIN, TEXT_MUT, TEXT_PRI,
};
use crate::ui::{WM_OPEN_LOG, WM_SETTINGS_CHANGED, WM_SETTINGS_CLOSED, WM_TEST_ALERT};
use std::sync::{Arc, Mutex, Once};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    DeleteObject, DrawTextW, FillRect, FrameRect, SelectObject, SetBkColor, SetBkMode,
    SetTextColor, DT_CENTER, DT_SINGLELINE, DT_VCENTER, HBRUSH, HDC, HFONT, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    InitCommonControlsEx, DRAWITEMSTRUCT, ICC_BAR_CLASSES, ICC_STANDARD_CLASSES,
    INITCOMMONCONTROLSEX, ODS_SELECTED, TBM_SETPOS, TBM_SETRANGEMAX, TBM_SETRANGEMIN,
    TBM_SETTICFREQ, TBS_AUTOTICKS,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, IsWindowEnabled};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetDlgItem, GetWindowLongPtrW,
    GetWindowTextW, LoadCursorW, PostMessageW, RegisterClassW, SendMessageW, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowTextW, ShowWindow, BM_GETCHECK, BM_SETCHECK, BS_AUTOCHECKBOX,
    BS_GROUPBOX, BS_OWNERDRAW, BS_PUSHBUTTON, CB_ADDSTRING, CB_GETCURSEL, CB_RESETCONTENT,
    CB_SETCURSEL, CBN_SELCHANGE, CBS_DROPDOWNLIST, EN_CHANGE, ES_AUTOHSCROLL, ES_NUMBER,
    GWLP_USERDATA, HMENU, IDC_ARROW, ICON_BIG, ICON_SMALL, SW_SHOW, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_CLOSE, WM_COMMAND, WM_CTLCOLORBTN, WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC,
    WM_DESTROY, WM_DRAWITEM, WM_HSCROLL, WM_SETFONT, WM_SETICON, WNDCLASSW, WS_BORDER, WS_CAPTION,
    WS_CHILD, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};

const SETTINGS_CLASS: &str = "EcoFlowV1SettingsClass";
const TBM_GETPOS: u32 = 0x0400;

const WIN_W: i32 = 430;
const WIN_H: i32 = 620;
const MAX_UI_STATIONS: usize = 5;

// Control IDs
const ID_GRP_STATIONS: i32 = 100;
const ID_BTN_SCAN: i32 = 101;
const ID_LBL_NO_STATIONS: i32 = 102;
const ID_CHK_STATION_BASE: i32 = 110; // 110..114
const ID_BTN_DEL_BASE: i32 = 120; // 120..124
const ID_LBL_UPS: i32 = 130;
const ID_CMB_UPS: i32 = 131;

const ID_GRP_CRIT: i32 = 200;
const ID_LBL_THRESH: i32 = 201;
const ID_EDT_THRESH: i32 = 202;
const ID_LBL_TIMER: i32 = 203;
const ID_EDT_TIMER: i32 = 204;
const ID_LBL_ACTION: i32 = 205;
const ID_CMB_ACTION: i32 = 206;
const ID_BTN_TEST: i32 = 207;

const ID_GRP_GEN: i32 = 300;
const ID_CHK_AUTOSTART: i32 = 301;
const ID_CHK_UPDATES: i32 = 302;
const ID_LBL_LANG: i32 = 303;
const ID_CMB_LANG: i32 = 304;
const ID_LBL_OPACITY: i32 = 305;
const ID_SLD_OPACITY: i32 = 306;
const ID_LBL_OPACITY_VAL: i32 = 307;
const ID_CHK_CLOCK: i32 = 308;
const ID_CHK_CLOCK_ACCENT: i32 = 309;
const ID_CHK_LOGGING: i32 = 310;

const ID_LBL_STATUS: i32 = 400;
const ID_BTN_LOG: i32 = 401;

static REG_SETTINGS: Once = Once::new();

struct SettingsState {
    owner: HWND,
    cfg: Arc<Mutex<AppConfig>>,
    ble_status: BleStatus,
    hibernate_allowed: bool,
    suppress_events: bool,
    font: HFONT,
    br_bg: HBRUSH,
}

impl Drop for SettingsState {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.font);
            let _ = DeleteObject(self.br_bg);
        }
    }
}

pub struct SettingsWindow {
    hwnd: HWND,
}

impl SettingsWindow {
    pub fn new_closed() -> Self {
        Self {
            hwnd: HWND::default(),
        }
    }

    pub fn is_open(&self) -> bool {
        !self.hwnd.0.is_null()
    }

    pub fn open(
        &mut self,
        owner: HWND,
        icon: windows::Win32::UI::WindowsAndMessaging::HICON,
        cfg: Arc<Mutex<AppConfig>>,
        ble_status: BleStatus,
    ) {
        if self.is_open() {
            unsafe {
                let _ = SetForegroundWindow(self.hwnd);
            }
            return;
        }

        register_settings_class();
        let lang = cfg
            .lock()
            .map(|c| c.effective_lang())
            .unwrap_or(Lang::En);
        let title = to_wide(tr(lang).settings_title);

        let state = Box::new(SettingsState {
            owner,
            cfg,
            ble_status,
            hibernate_allowed: power::is_hibernate_allowed(),
            suppress_events: true,
            font: create_segoe_font(14, false),
            br_bg: create_brush(BG_MAIN),
        });
        let state_ptr = Box::into_raw(state);

        let cls = to_wide(SETTINGS_CLASS);
        unsafe {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(cls.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
                220,
                160,
                WIN_W,
                WIN_H,
                None,
                None,
                hinst,
                None,
            )
            .unwrap_or_default();

            if hwnd.0.is_null() {
                drop(Box::from_raw(state_ptr));
                return;
            }

            SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
            apply_dark_dwm(hwnd, true);
            if !icon.0.is_null() {
                SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_SMALL as usize), LPARAM(icon.0 as isize));
                SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(icon.0 as isize));
            }

            build_controls(hwnd, &*state_ptr);
            populate_controls(hwnd, &mut *state_ptr);
            (*state_ptr).suppress_events = false;

            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
            self.hwnd = hwnd;
        }
    }

    pub fn update_ble_status(&self, status: BleStatus) {
        if self.hwnd.0.is_null() {
            return;
        }
        unsafe {
            let ptr = GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) as *mut SettingsState;
            if ptr.is_null() {
                return;
            }
            (*ptr).ble_status = status;
            let lang = (*ptr)
                .cfg
                .lock()
                .map(|c| c.effective_lang())
                .unwrap_or(Lang::En);
            update_status_label(self.hwnd, lang, status);
        }
    }

    pub fn mark_closed(&mut self) {
        self.hwnd = HWND::default();
    }

    pub fn close(&mut self) {
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = HWND::default();
        }
    }
}

impl Drop for SettingsWindow {
    fn drop(&mut self) {
        self.close();
    }
}

unsafe fn create_ctrl(
    parent: HWND,
    class: &str,
    text: &str,
    style: WINDOW_STYLE,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: i32,
    font: HFONT,
) -> HWND {
    let cls = to_wide(class);
    let txt = to_wide(text);
    let hinst = GetModuleHandleW(None).unwrap_or_default();
    let ctrl = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(cls.as_ptr()),
        PCWSTR(txt.as_ptr()),
        WS_CHILD | WS_VISIBLE | style,
        x,
        y,
        w,
        h,
        parent,
        HMENU(id as isize as *mut _),
        hinst,
        None,
    )
    .unwrap_or_default();
    if !ctrl.0.is_null() {
        SendMessageW(ctrl, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
        apply_control_dark_theme(ctrl, class, style.0);
    }
    ctrl
}

unsafe fn set_ctrl_text(parent: HWND, id: i32, text: &str) {
    if let Ok(h) = GetDlgItem(parent, id) {
        let w = to_wide(text);
        let _ = SetWindowTextW(h, PCWSTR(w.as_ptr()));
    }
}

unsafe fn update_status_label(hwnd: HWND, lang: Lang, status: BleStatus) {
    let s = tr(lang);
    let txt = match status {
        BleStatus::Ok => s.tray_ble_ok,
        BleStatus::Searching => s.tray_ble_searching,
        BleStatus::BtDisabled => s.tray_bt_disabled,
        BleStatus::BtNotFound => s.tray_bt_not_found,
    };
    set_ctrl_text(hwnd, ID_LBL_STATUS, txt);
}

unsafe fn build_controls(hwnd: HWND, st: &SettingsState) {
    let f = st.font;

    // Group 1: My devices (Bluetooth)
    create_ctrl(hwnd, "BUTTON", "", WINDOW_STYLE(BS_GROUPBOX as u32), 14, 10, 386, 166, ID_GRP_STATIONS, f);
    create_ctrl(hwnd, "BUTTON", "", WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32), 26, 32, 152, 26, ID_BTN_SCAN, f);
    create_ctrl(hwnd, "STATIC", "", WINDOW_STYLE(0), 26, 66, 360, 22, ID_LBL_NO_STATIONS, f);

    for i in 0..MAX_UI_STATIONS {
        let y = 64 + (i as i32) * 22;
        create_ctrl(
            hwnd,
            "BUTTON",
            "",
            WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
            28,
            y,
            326,
            20,
            ID_CHK_STATION_BASE + i as i32,
            f,
        );
        create_ctrl(
            hwnd,
            "BUTTON",
            "×",
            WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
            362,
            y,
            24,
            20,
            ID_BTN_DEL_BASE + i as i32,
            f,
        );
    }

    // Group 2: Critical battery (включает выбор контрольной станции-триггера)
    create_ctrl(hwnd, "BUTTON", "", WINDOW_STYLE(BS_GROUPBOX as u32), 14, 184, 386, 166, ID_GRP_CRIT, f);
    create_ctrl(hwnd, "STATIC", "", WINDOW_STYLE(0), 26, 208, 110, 20, ID_LBL_UPS, f);
    create_ctrl(
        hwnd,
        "COMBOBOX",
        "",
        WS_TABSTOP | WINDOW_STYLE(CBS_DROPDOWNLIST as u32),
        140,
        204,
        246,
        140,
        ID_CMB_UPS,
        f,
    );
    create_ctrl(hwnd, "STATIC", "", WINDOW_STYLE(0), 26, 242, 110, 20, ID_LBL_THRESH, f);
    create_ctrl(
        hwnd,
        "EDIT",
        "",
        WS_TABSTOP | WS_BORDER | WINDOW_STYLE((ES_NUMBER | ES_AUTOHSCROLL) as u32),
        140,
        239,
        54,
        22,
        ID_EDT_THRESH,
        f,
    );
    create_ctrl(hwnd, "STATIC", "", WINDOW_STYLE(0), 212, 242, 108, 20, ID_LBL_TIMER, f);
    create_ctrl(
        hwnd,
        "EDIT",
        "",
        WS_TABSTOP | WS_BORDER | WINDOW_STYLE((ES_NUMBER | ES_AUTOHSCROLL) as u32),
        324,
        239,
        62,
        22,
        ID_EDT_TIMER,
        f,
    );
    create_ctrl(hwnd, "STATIC", "", WINDOW_STYLE(0), 26, 276, 110, 20, ID_LBL_ACTION, f);
    create_ctrl(
        hwnd,
        "COMBOBOX",
        "",
        WS_TABSTOP | WINDOW_STYLE(CBS_DROPDOWNLIST as u32),
        140,
        272,
        246,
        140,
        ID_CMB_ACTION,
        f,
    );
    create_ctrl(
        hwnd,
        "BUTTON",
        "",
        WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32),
        26,
        310,
        156,
        26,
        ID_BTN_TEST,
        f,
    );

    // Group 3: General + Widget appearance (opacity 5% steps + clock)
    create_ctrl(hwnd, "BUTTON", "", WINDOW_STYLE(BS_GROUPBOX as u32), 14, 358, 386, 184, ID_GRP_GEN, f);
    create_ctrl(
        hwnd,
        "BUTTON",
        "",
        WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
        26,
        380,
        180,
        20,
        ID_CHK_AUTOSTART,
        f,
    );
    create_ctrl(
        hwnd,
        "BUTTON",
        "",
        WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
        212,
        380,
        178,
        20,
        ID_CHK_UPDATES,
        f,
    );
    create_ctrl(hwnd, "STATIC", "", WINDOW_STYLE(0), 26, 408, 86, 20, ID_LBL_LANG, f);
    create_ctrl(
        hwnd,
        "COMBOBOX",
        "",
        WS_TABSTOP | WINDOW_STYLE(CBS_DROPDOWNLIST as u32),
        118,
        404,
        116,
        100,
        ID_CMB_LANG,
        f,
    );
    create_ctrl(
        hwnd,
        "BUTTON",
        "",
        WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
        244,
        407,
        146,
        20,
        ID_CHK_LOGGING,
        f,
    );

    // Прозрачность виджета (ползунок с шагом 5%)
    create_ctrl(hwnd, "STATIC", "", WINDOW_STYLE(0), 26, 442, 86, 20, ID_LBL_OPACITY, f);
    let sld = create_ctrl(
        hwnd,
        "msctls_trackbar32",
        "",
        WS_TABSTOP | WINDOW_STYLE(TBS_AUTOTICKS),
        114,
        438,
        220,
        26,
        ID_SLD_OPACITY,
        f,
    );
    if !sld.0.is_null() {
        SendMessageW(sld, TBM_SETRANGEMIN, WPARAM(0), LPARAM(30));
        SendMessageW(sld, TBM_SETRANGEMAX, WPARAM(0), LPARAM(100));
        SendMessageW(sld, TBM_SETTICFREQ, WPARAM(5), LPARAM(0));
    }
    create_ctrl(hwnd, "STATIC", "100%", WINDOW_STYLE(0), 340, 442, 46, 20, ID_LBL_OPACITY_VAL, f);

    // Часы на виджете (жёлтые / акцент Windows)
    create_ctrl(
        hwnd,
        "BUTTON",
        "",
        WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
        26,
        476,
        340,
        20,
        ID_CHK_CLOCK,
        f,
    );
    create_ctrl(
        hwnd,
        "BUTTON",
        "",
        WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
        26,
        502,
        340,
        20,
        ID_CHK_CLOCK_ACCENT,
        f,
    );

    // Bottom bar
    create_ctrl(hwnd, "STATIC", "", WINDOW_STYLE(0), 16, 552, 240, 22, ID_LBL_STATUS, f);
    create_ctrl(
        hwnd,
        "BUTTON",
        "",
        WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32),
        320,
        548,
        80,
        26,
        ID_BTN_LOG,
        f,
    );
}

unsafe fn populate_controls(hwnd: HWND, st: &mut SettingsState) {
    let cfg = match st.cfg.lock() {
        Ok(c) => c.clone(),
        Err(_) => return,
    };
    let lang = cfg.effective_lang();
    let s = tr(lang);

    let w_title = to_wide(s.settings_title);
    let _ = SetWindowTextW(hwnd, PCWSTR(w_title.as_ptr()));

    set_ctrl_text(hwnd, ID_GRP_STATIONS, s.grp_stations);
    set_ctrl_text(hwnd, ID_BTN_SCAN, s.btn_scan_ble);
    set_ctrl_text(hwnd, ID_LBL_NO_STATIONS, s.no_stations_hint);
    set_ctrl_text(hwnd, ID_LBL_UPS, s.lbl_ups_station);

    set_ctrl_text(hwnd, ID_GRP_CRIT, s.grp_critical);
    set_ctrl_text(hwnd, ID_LBL_THRESH, s.lbl_threshold);
    set_ctrl_text(hwnd, ID_LBL_TIMER, s.lbl_timer_sec);
    set_ctrl_text(hwnd, ID_LBL_ACTION, s.lbl_action);
    set_ctrl_text(hwnd, ID_BTN_TEST, s.btn_test_alert);

    set_ctrl_text(hwnd, ID_GRP_GEN, s.grp_general);
    set_ctrl_text(hwnd, ID_CHK_AUTOSTART, s.chk_autostart);
    set_ctrl_text(hwnd, ID_CHK_UPDATES, s.chk_updates);
    set_ctrl_text(hwnd, ID_LBL_LANG, s.lbl_language);
    set_ctrl_text(hwnd, ID_LBL_OPACITY, s.lbl_opacity);
    set_ctrl_text(hwnd, ID_CHK_CLOCK, s.chk_show_clock);
    set_ctrl_text(hwnd, ID_CHK_CLOCK_ACCENT, s.chk_clock_accent);
    set_ctrl_text(hwnd, ID_CHK_LOGGING, s.chk_logging);
    set_ctrl_text(hwnd, ID_BTN_LOG, s.btn_log);
    update_status_label(hwnd, lang, st.ble_status);

    // Stations checkboxes
    if let Ok(h_hint) = GetDlgItem(hwnd, ID_LBL_NO_STATIONS) {
        let _ = ShowWindow(
            h_hint,
            if cfg.stations.is_empty() {
                SW_SHOW
            } else {
                windows::Win32::UI::WindowsAndMessaging::SW_HIDE
            },
        );
    }
    for i in 0..MAX_UI_STATIONS {
        let chk = GetDlgItem(hwnd, ID_CHK_STATION_BASE + i as i32).ok();
        let del = GetDlgItem(hwnd, ID_BTN_DEL_BASE + i as i32).ok();
        if let Some(station) = cfg.stations.get(i) {
            if let Some(h) = chk {
                let lbl = format!("{} ({})", station.name, station.sn);
                let w = to_wide(&lbl);
                let _ = SetWindowTextW(h, PCWSTR(w.as_ptr()));
                // Галочка управляет отображением станции на виджете
                SendMessageW(
                    h,
                    BM_SETCHECK,
                    WPARAM(if station.visible { 1 } else { 0 }),
                    LPARAM(0),
                );
                let _ = ShowWindow(h, SW_SHOW);
            }
            if let Some(h) = del {
                let _ = ShowWindow(h, SW_SHOW);
            }
        } else {
            if let Some(h) = chk {
                let _ = ShowWindow(h, windows::Win32::UI::WindowsAndMessaging::SW_HIDE);
            }
            if let Some(h) = del {
                let _ = ShowWindow(h, windows::Win32::UI::WindowsAndMessaging::SW_HIDE);
            }
        }
    }

    // UPS combo
    if let Ok(cmb) = GetDlgItem(hwnd, ID_CMB_UPS) {
        SendMessageW(cmb, CB_RESETCONTENT, WPARAM(0), LPARAM(0));
        let w_none = to_wide(s.ups_none);
        SendMessageW(cmb, CB_ADDSTRING, WPARAM(0), LPARAM(w_none.as_ptr() as isize));
        let mut sel_idx: usize = 0;
        for (i, st_cfg) in cfg.stations.iter().enumerate() {
            let w_item = to_wide(&format!("{} ({})", st_cfg.name, st_cfg.sn));
            SendMessageW(cmb, CB_ADDSTRING, WPARAM(0), LPARAM(w_item.as_ptr() as isize));
            if !cfg.ups_sn.is_empty() && st_cfg.sn == cfg.ups_sn {
                sel_idx = i + 1;
            }
        }
        SendMessageW(cmb, CB_SETCURSEL, WPARAM(sel_idx), LPARAM(0));
    }

    // Critical inputs (неактивны, если контрольная станция не выбрана)
    set_ctrl_text(hwnd, ID_EDT_THRESH, &cfg.critical_threshold.to_string());
    set_ctrl_text(hwnd, ID_EDT_TIMER, &cfg.critical_timer_sec.to_string());

    if let Ok(cmb) = GetDlgItem(hwnd, ID_CMB_ACTION) {
        SendMessageW(cmb, CB_RESETCONTENT, WPARAM(0), LPARAM(0));
        let hib_lbl = if st.hibernate_allowed {
            s.act_hibernate
        } else {
            s.act_hibernate_disabled
        };
        for item in [s.act_none, s.act_sleep, hib_lbl, s.act_shutdown] {
            let w = to_wide(item);
            SendMessageW(cmb, CB_ADDSTRING, WPARAM(0), LPARAM(w.as_ptr() as isize));
        }
        SendMessageW(
            cmb,
            CB_SETCURSEL,
            WPARAM(cfg.critical_action.to_index()),
            LPARAM(0),
        );
    }
    set_critical_controls_enabled(hwnd, !cfg.ups_sn.is_empty());

    // General
    if let Ok(h) = GetDlgItem(hwnd, ID_CHK_AUTOSTART) {
        SendMessageW(h, BM_SETCHECK, WPARAM(if cfg.autostart { 1 } else { 0 }), LPARAM(0));
    }
    if let Ok(h) = GetDlgItem(hwnd, ID_CHK_UPDATES) {
        SendMessageW(
            h,
            BM_SETCHECK,
            WPARAM(if cfg.check_updates { 1 } else { 0 }),
            LPARAM(0),
        );
    }
    if let Ok(cmb) = GetDlgItem(hwnd, ID_CMB_LANG) {
        SendMessageW(cmb, CB_RESETCONTENT, WPARAM(0), LPARAM(0));
        for item in ["Українська", "English"] {
            let w = to_wide(item);
            SendMessageW(cmb, CB_ADDSTRING, WPARAM(0), LPARAM(w.as_ptr() as isize));
        }
        let idx = match lang {
            Lang::Uk => 0,
            Lang::En => 1,
        };
        SendMessageW(cmb, CB_SETCURSEL, WPARAM(idx), LPARAM(0));
    }

    if let Ok(sld) = GetDlgItem(hwnd, ID_SLD_OPACITY) {
        SendMessageW(sld, TBM_SETPOS, WPARAM(1), LPARAM(cfg.widget_opacity as isize));
    }
    set_ctrl_text(hwnd, ID_LBL_OPACITY_VAL, &format!("{}%", cfg.widget_opacity));
    if let Ok(h) = GetDlgItem(hwnd, ID_CHK_CLOCK) {
        SendMessageW(h, BM_SETCHECK, WPARAM(if cfg.show_clock { 1 } else { 0 }), LPARAM(0));
    }
    if let Ok(h) = GetDlgItem(hwnd, ID_CHK_CLOCK_ACCENT) {
        SendMessageW(
            h,
            BM_SETCHECK,
            WPARAM(if cfg.clock_win_accent { 1 } else { 0 }),
            LPARAM(0),
        );
        let _ = EnableWindow(h, cfg.show_clock);
    }
    if let Ok(h) = GetDlgItem(hwnd, ID_CHK_LOGGING) {
        SendMessageW(
            h,
            BM_SETCHECK,
            WPARAM(if cfg.logging_enabled { 1 } else { 0 }),
            LPARAM(0),
        );
    }
    if let Ok(h) = GetDlgItem(hwnd, ID_BTN_LOG) {
        let _ = ShowWindow(
            h,
            if cfg.logging_enabled {
                SW_SHOW
            } else {
                windows::Win32::UI::WindowsAndMessaging::SW_HIDE
            },
        );
    }
}

unsafe fn set_critical_controls_enabled(hwnd: HWND, enabled: bool) {
    for id in [ID_EDT_THRESH, ID_EDT_TIMER, ID_CMB_ACTION] {
        if let Ok(h) = GetDlgItem(hwnd, id) {
            let _ = EnableWindow(h, enabled);
        }
    }
}

unsafe fn read_u16_edit(hwnd: HWND, id: i32) -> Option<u16> {
    let h = GetDlgItem(hwnd, id).ok()?;
    let mut buf = [0u16; 16];
    let len = GetWindowTextW(h, &mut buf) as usize;
    let s = String::from_utf16_lossy(&buf[..len]);
    s.trim().parse::<u16>().ok()
}

fn register_settings_class() {
    REG_SETTINGS.call_once(|| {
        let cls = to_wide(SETTINGS_CLASS);
        unsafe {
            let icc = INITCOMMONCONTROLSEX {
                dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_STANDARD_CLASSES | ICC_BAR_CLASSES,
            };
            let _ = InitCommonControlsEx(&icc);
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            let wc = WNDCLASSW {
                lpfnWndProc: Some(settings_wnd_proc),
                hInstance: hinst.into(),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                hbrBackground: create_brush(BG_MAIN),
                lpszClassName: PCWSTR(cls.as_ptr()),
                ..Default::default()
            };
            RegisterClassW(&wc);
        }
    });
}

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_DRAWITEM => {
            let dis = lparam.0 as *const DRAWITEMSTRUCT;
            if !dis.is_null() {
                let dis = &*dis;
                let id = dis.CtlID as i32;
                if (ID_BTN_DEL_BASE..ID_BTN_DEL_BASE + MAX_UI_STATIONS as i32).contains(&id) {
                    let pressed = (dis.itemState.0 & ODS_SELECTED.0) != 0;
                    let br_fill = create_brush(if pressed {
                        rgb(0x9A, 0x2B, 0x32)
                    } else {
                        rgb(0x5E, 0x20, 0x26)
                    });
                    let br_border = create_brush(ACCENT_RED);
                    FillRect(dis.hDC, &dis.rcItem, br_fill);
                    FrameRect(dis.hDC, &dis.rcItem, br_border);
                    let _ = DeleteObject(br_fill);
                    let _ = DeleteObject(br_border);

                    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SettingsState;
                    if !ptr.is_null() {
                        SelectObject(dis.hDC, (*ptr).font);
                    }
                    SetBkMode(dis.hDC, TRANSPARENT);
                    SetTextColor(dis.hDC, rgb(0xFF, 0xD6, 0xD9));
                    let mut rc = dis.rcItem;
                    let mut x_lbl = to_wide("×");
                    let n = x_lbl.len().saturating_sub(1);
                    DrawTextW(
                        dis.hDC,
                        &mut x_lbl[..n],
                        &mut rc,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                    return LRESULT(1);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SettingsState;
            if !ptr.is_null() {
                let hdc = HDC(wparam.0 as *mut _);
                let ctrl = HWND(lparam.0 as *mut _);
                let enabled = ctrl.0.is_null() || IsWindowEnabled(ctrl).as_bool();
                SetTextColor(hdc, if enabled { TEXT_PRI } else { TEXT_MUT });
                SetBkColor(hdc, BG_MAIN);
                return LRESULT((*ptr).br_bg.0 as isize);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SettingsState;
            if !ptr.is_null() {
                let hdc = HDC(wparam.0 as *mut _);
                let ctrl = HWND(lparam.0 as *mut _);
                let enabled = ctrl.0.is_null() || IsWindowEnabled(ctrl).as_bool();
                SetTextColor(hdc, if enabled { TEXT_PRI } else { TEXT_MUT });
                SetBkColor(hdc, BG_MAIN);
                return LRESULT((*ptr).br_bg.0 as isize);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_HSCROLL => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SettingsState;
            if !ptr.is_null() && !(*ptr).suppress_events {
                let st = &mut *ptr;
                if let Ok(sld) = GetDlgItem(hwnd, ID_SLD_OPACITY) {
                    if lparam.0 == sld.0 as isize {
                        let raw = SendMessageW(sld, TBM_GETPOS, WPARAM(0), LPARAM(0)).0 as i32;
                        let snapped = (((raw.clamp(30, 100) + 2) / 5) * 5) as u8;
                        if raw != snapped as i32 {
                            SendMessageW(sld, TBM_SETPOS, WPARAM(1), LPARAM(snapped as isize));
                        }
                        set_ctrl_text(hwnd, ID_LBL_OPACITY_VAL, &format!("{}%", snapped));
                        let changed = if let Ok(mut c) = st.cfg.lock() {
                            if c.widget_opacity != snapped {
                                c.widget_opacity = snapped;
                                true
                            } else {
                                false
                            }
                        } else {
                            false
                        };
                        if changed {
                            let _ = PostMessageW(st.owner, WM_SETTINGS_CHANGED, WPARAM(0), LPARAM(0));
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SettingsState;
            if ptr.is_null() || (*ptr).suppress_events {
                return LRESULT(0);
            }
            let st = &mut *ptr;
            let ctrl_id = (wparam.0 & 0xFFFF) as i32;
            let notify = ((wparam.0 >> 16) & 0xFFFF) as u32;
            let mut changed = false;
            let mut repopulate = false;

            if ctrl_id == ID_BTN_SCAN {
                let lang = st.cfg.lock().map(|c| c.effective_lang()).unwrap_or(Lang::En);
                open_ble_scanner_modal(hwnd, lang, st.cfg.clone());
                changed = true;
                repopulate = true;
            } else if (ID_CHK_STATION_BASE..ID_CHK_STATION_BASE + MAX_UI_STATIONS as i32)
                .contains(&ctrl_id)
            {
                let idx = (ctrl_id - ID_CHK_STATION_BASE) as usize;
                if let Ok(h) = GetDlgItem(hwnd, ctrl_id) {
                    let checked = SendMessageW(h, BM_GETCHECK, WPARAM(0), LPARAM(0)).0 != 0;
                    if let Ok(mut c) = st.cfg.lock() {
                        if let Some(s) = c.stations.get_mut(idx) {
                            s.visible = checked;
                            changed = true;
                        }
                    }
                }
            } else if (ID_BTN_DEL_BASE..ID_BTN_DEL_BASE + MAX_UI_STATIONS as i32).contains(&ctrl_id)
            {
                let idx = (ctrl_id - ID_BTN_DEL_BASE) as usize;
                if let Ok(mut c) = st.cfg.lock() {
                    if let Some(sn) = c.stations.get(idx).map(|s| s.sn.clone()) {
                        c.remove_stations(&[sn]);
                        changed = true;
                        repopulate = true;
                    }
                }
            } else if ctrl_id == ID_CMB_UPS && notify == CBN_SELCHANGE {
                if let Ok(cmb) = GetDlgItem(hwnd, ID_CMB_UPS) {
                    let sel = SendMessageW(cmb, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0;
                    let has_ups = if let Ok(mut c) = st.cfg.lock() {
                        if sel <= 0 {
                            c.ups_sn.clear();
                            crate::log::info("Control UPS station set to: None (monitoring only)");
                        } else if let Some((sn, name)) = c
                            .stations
                            .get((sel - 1) as usize)
                            .map(|s| (s.sn.clone(), s.name.clone()))
                        {
                            c.ups_sn = sn.clone();
                            crate::log::info(&format!(
                                "Control UPS station set to: {} ({})",
                                name, sn
                            ));
                        }
                        changed = true;
                        !c.ups_sn.is_empty()
                    } else {
                        false
                    };
                    set_critical_controls_enabled(hwnd, has_ups);
                }
            } else if ctrl_id == ID_EDT_THRESH && notify == EN_CHANGE {
                if let Some(v) = read_u16_edit(hwnd, ID_EDT_THRESH) {
                    if let Ok(mut c) = st.cfg.lock() {
                        c.critical_threshold = (v.clamp(1, 50)) as u8;
                        changed = true;
                    }
                }
            } else if ctrl_id == ID_EDT_TIMER && notify == EN_CHANGE {
                if let Some(v) = read_u16_edit(hwnd, ID_EDT_TIMER) {
                    if let Ok(mut c) = st.cfg.lock() {
                        c.critical_timer_sec = v.clamp(5, 600);
                        changed = true;
                    }
                }
            } else if ctrl_id == ID_CMB_ACTION && notify == CBN_SELCHANGE {
                if let Ok(cmb) = GetDlgItem(hwnd, ID_CMB_ACTION) {
                    let sel = SendMessageW(cmb, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0.max(0) as usize;
                    let mut action = CriticalAction::from_index(sel);
                    if action == CriticalAction::Hibernate && !st.hibernate_allowed {
                        // Гібернація вимкнена в Windows — безпечно перемикаємо на Сон
                        action = CriticalAction::Sleep;
                        st.suppress_events = true;
                        SendMessageW(cmb, CB_SETCURSEL, WPARAM(action.to_index()), LPARAM(0));
                        st.suppress_events = false;
                    }
                    if let Ok(mut c) = st.cfg.lock() {
                        c.critical_action = action;
                        changed = true;
                    }
                }
            } else if ctrl_id == ID_BTN_TEST {
                let _ = PostMessageW(st.owner, WM_TEST_ALERT, WPARAM(0), LPARAM(0));
            } else if ctrl_id == ID_CHK_AUTOSTART {
                if let Ok(h) = GetDlgItem(hwnd, ID_CHK_AUTOSTART) {
                    let checked = SendMessageW(h, BM_GETCHECK, WPARAM(0), LPARAM(0)).0 != 0;
                    if let Ok(mut c) = st.cfg.lock() {
                        c.autostart = checked;
                        changed = true;
                    }
                }
            } else if ctrl_id == ID_CHK_UPDATES {
                if let Ok(h) = GetDlgItem(hwnd, ID_CHK_UPDATES) {
                    let checked = SendMessageW(h, BM_GETCHECK, WPARAM(0), LPARAM(0)).0 != 0;
                    if let Ok(mut c) = st.cfg.lock() {
                        c.check_updates = checked;
                        changed = true;
                    }
                }
            } else if ctrl_id == ID_CMB_LANG && notify == CBN_SELCHANGE {
                if let Ok(cmb) = GetDlgItem(hwnd, ID_CMB_LANG) {
                    let sel = SendMessageW(cmb, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0;
                    let new_lang = if sel == 0 { Lang::Uk } else { Lang::En };
                    if let Ok(mut c) = st.cfg.lock() {
                        c.language = Some(new_lang);
                        changed = true;
                        repopulate = true;
                    }
                }
            } else if ctrl_id == ID_CHK_CLOCK {
                if let Ok(h) = GetDlgItem(hwnd, ID_CHK_CLOCK) {
                    let checked = SendMessageW(h, BM_GETCHECK, WPARAM(0), LPARAM(0)).0 != 0;
                    if let Ok(mut c) = st.cfg.lock() {
                        c.show_clock = checked;
                        changed = true;
                    }
                    if let Ok(ha) = GetDlgItem(hwnd, ID_CHK_CLOCK_ACCENT) {
                        let _ = EnableWindow(ha, checked);
                    }
                }
            } else if ctrl_id == ID_CHK_CLOCK_ACCENT {
                if let Ok(h) = GetDlgItem(hwnd, ID_CHK_CLOCK_ACCENT) {
                    let checked = SendMessageW(h, BM_GETCHECK, WPARAM(0), LPARAM(0)).0 != 0;
                    if let Ok(mut c) = st.cfg.lock() {
                        c.clock_win_accent = checked;
                        changed = true;
                    }
                }
            } else if ctrl_id == ID_CHK_LOGGING {
                if let Ok(h) = GetDlgItem(hwnd, ID_CHK_LOGGING) {
                    let checked = SendMessageW(h, BM_GETCHECK, WPARAM(0), LPARAM(0)).0 != 0;
                    if let Ok(mut c) = st.cfg.lock() {
                        c.logging_enabled = checked;
                        changed = true;
                    }
                    if let Ok(hb) = GetDlgItem(hwnd, ID_BTN_LOG) {
                        let _ = ShowWindow(
                            hb,
                            if checked {
                                SW_SHOW
                            } else {
                                windows::Win32::UI::WindowsAndMessaging::SW_HIDE
                            },
                        );
                    }
                }
            } else if ctrl_id == ID_BTN_LOG {
                let _ = PostMessageW(st.owner, WM_OPEN_LOG, WPARAM(0), LPARAM(0));
            }

            if repopulate {
                st.suppress_events = true;
                populate_controls(hwnd, st);
                st.suppress_events = false;
            }
            if changed {
                let _ = PostMessageW(st.owner, WM_SETTINGS_CHANGED, WPARAM(0), LPARAM(0));
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SettingsState;
            if !ptr.is_null() {
                let owner = (*ptr).owner;
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(ptr));
                let _ = PostMessageW(owner, WM_SETTINGS_CLOSED, WPARAM(0), LPARAM(0));
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
