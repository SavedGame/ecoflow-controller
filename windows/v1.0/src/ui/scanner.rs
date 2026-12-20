//! Модальный живой BLE-сканер для v1.0:
//! - Фиксированный список на 10 видимых строк с вертикальным скроллом
//! - Строгая двойная сортировка: Green -> Yellow -> Grey, внутри тира по RSSI (убывание)
//! - Анти-прыжок: пересортировка раз в 2.5 сек и заморозка при наведении мыши на список
//! - Green/Yellow с чекбоксом (по умолчанию снят), Grey без чекбокса — добавление только через ПКМ с подтверждением

use crate::ble::{self, BleHardwareState};
use crate::ble_parsers::{sort_devices_double, DeviceTier, ParsedBleDevice};
use crate::config::{AppConfig, StationConfig};
use crate::i18n::{tr, Lang};
use crate::ui::theme::{
    apply_control_dark_theme, apply_dark_dwm, create_brush, create_segoe_font, rgb,
    set_window_theme, soc_color, to_wide, ACCENT_GREEN, ACCENT_YELLOW, BG_CARD, BG_MAIN, BG_UPS,
    BORDER, TEXT_MUT, TEXT_PRI,
};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Once};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, DeleteObject, DrawTextW, EndPaint, FillRect, FrameRect, InvalidateRect,
    SelectObject, SetBkColor, SetBkMode, SetTextColor, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT,
    DT_RIGHT, DT_SINGLELINE, DT_VCENTER, HBRUSH, HDC, HFONT, PAINTSTRUCT, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::SetScrollInfo;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetClientRect, GetCursorPos, GetDlgItem, GetMessageW, GetWindowLongPtrW,
    IsWindow, KillTimer, LoadCursorW, MessageBoxW, PostMessageW, RegisterClassW, SendMessageW,
    SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowTextW, ShowWindow,
    TrackPopupMenu, TranslateMessage, BS_PUSHBUTTON, GWLP_USERDATA, HMENU, IDC_ARROW, IDOK,
    MB_DEFBUTTON2, MB_ICONWARNING, MB_OKCANCEL, MF_STRING, MSG, SB_LINEDOWN, SB_LINEUP,
    SB_PAGEDOWN, SB_PAGEUP, SB_THUMBTRACK, SB_VERT, SCROLLINFO, SIF_PAGE, SIF_POS, SIF_RANGE,
    SW_SHOW, TPM_LEFTALIGN, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TPM_TOPALIGN, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_CLOSE, WM_COMMAND,
    WM_CTLCOLORBTN, WM_CTLCOLORSTATIC, WM_DESTROY, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_PAINT, WM_RBUTTONUP, WM_SETFONT, WM_TIMER, WM_VSCROLL, WNDCLASSW, WS_BORDER, WS_CAPTION,
    WS_CHILD, WS_EX_DLGMODALFRAME, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

const SCANNER_CLASS: &str = "EcoFlowV1LiveScannerClass";
const LIST_CLASS: &str = "EcoFlowV1ScannerListClass";
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_SCAN_PING: u32 = WM_APP + 60;

const DLG_W: i32 = 500;
const DLG_H: i32 = 386;
const VISIBLE_ROWS: usize = 10;
const ROW_H: i32 = 26;
const LIST_H: i32 = (VISIBLE_ROWS as i32) * ROW_H;

const ID_LBL_STATUS: i32 = 600;
const ID_LIST: i32 = 601;
const ID_BTN_REFRESH: i32 = 602;
const ID_BTN_ADD: i32 = 603;
const ID_BTN_CLOSE: i32 = 604;
const ID_CTX_FORCE_ADD: u32 = 7001;

const TIMER_PAINT: usize = 1;
const TIMER_RESORT: usize = 2;

static REG_CLASSES: Once = Once::new();

struct ScannerState {
    dlg: HWND,
    list_hwnd: HWND,
    lang: Lang,
    cfg: Arc<Mutex<AppConfig>>,
    stop_scan: Arc<AtomicBool>,
    devices: Arc<Mutex<HashMap<String, ParsedBleDevice>>>,
    hw_state: Arc<Mutex<BleHardwareState>>,
    /// Текущий отображаемый порядок ID (замораживается при наведении мыши)
    order: Vec<String>,
    /// Отмеченные пользователем Green/Yellow устройства (по умолчанию пусто!)
    checked: HashSet<String>,
    scroll_pos: usize,
    is_hovered: bool,
    hovered_row: Option<usize>,
    dirty_paint: bool,
    font_reg: HFONT,
    font_bold: HFONT,
    br_bg: HBRUSH,
    br_list_bg: HBRUSH,
    br_row_hover: HBRUSH,
    br_border: HBRUSH,
    br_green: HBRUSH,
    br_yellow: HBRUSH,
    br_grey: HBRUSH,
    br_chk_fill: HBRUSH,
}

impl Drop for ScannerState {
    fn drop(&mut self) {
        self.stop_scan.store(true, Ordering::Relaxed);
        unsafe {
            let _ = DeleteObject(self.font_reg);
            let _ = DeleteObject(self.font_bold);
            let _ = DeleteObject(self.br_bg);
            let _ = DeleteObject(self.br_list_bg);
            let _ = DeleteObject(self.br_row_hover);
            let _ = DeleteObject(self.br_border);
            let _ = DeleteObject(self.br_green);
            let _ = DeleteObject(self.br_yellow);
            let _ = DeleteObject(self.br_grey);
            let _ = DeleteObject(self.br_chk_fill);
        }
    }
}

impl ScannerState {
    fn start_scanner(&mut self) {
        self.stop_scan.store(true, Ordering::Relaxed);
        self.stop_scan = Arc::new(AtomicBool::new(false));
        let dlg_raw = self.dlg.0 as isize;
        ble::spawn_live_scanner(
            self.stop_scan.clone(),
            self.devices.clone(),
            self.hw_state.clone(),
            move || unsafe {
                let _ = PostMessageW(HWND(dlg_raw as *mut _), WM_SCAN_PING, WPARAM(0), LPARAM(0));
            },
        );
    }

    fn sync_new_without_jumping(&mut self) {
        let Ok(map) = self.devices.lock() else {
            return;
        };
        let was_empty = self.order.is_empty();
        let mut added_any = false;
        for id in map.keys() {
            if !self.order.iter().any(|x| x == id) {
                self.order.push(id.clone());
                added_any = true;
            }
        }
        drop(map);
        if was_empty && added_any && !self.is_hovered {
            self.resort_now();
        } else if added_any {
            self.update_scrollbar();
        }
    }

    fn resort_now(&mut self) {
        let Ok(map) = self.devices.lock() else {
            return;
        };
        let mut list: Vec<ParsedBleDevice> = map.values().cloned().collect();
        drop(map);
        sort_devices_double(&mut list);
        self.order = list.into_iter().map(|d| d.id).collect();
        self.update_scrollbar();
        unsafe {
            let _ = InvalidateRect(self.list_hwnd, None, false);
        }
    }

    fn update_scrollbar(&mut self) {
        let total = self.order.len();
        let max_scroll = total.saturating_sub(VISIBLE_ROWS);
        if self.scroll_pos > max_scroll {
            self.scroll_pos = max_scroll;
        }
        let si = SCROLLINFO {
            cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
            fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
            nMin: 0,
            nMax: total.saturating_sub(1) as i32,
            nPage: VISIBLE_ROWS as u32,
            nPos: self.scroll_pos as i32,
            nTrackPos: 0,
        };
        unsafe {
            SetScrollInfo(self.list_hwnd, SB_VERT, &si, true);
        }
    }

    fn update_status_and_add_btn(&self) {
        let s = tr(self.lang);
        let hw = self
            .hw_state
            .lock()
            .map(|g| *g)
            .unwrap_or(BleHardwareState::Available);
        let txt = match hw {
            BleHardwareState::Disabled => s.scan_bt_disabled,
            BleHardwareState::NotFound => s.scan_bt_not_found,
            BleHardwareState::Available => s.scan_live_hint,
        };
        unsafe {
            if let Ok(h) = GetDlgItem(self.dlg, ID_LBL_STATUS) {
                let w = to_wide(txt);
                let _ = SetWindowTextW(h, PCWSTR(w.as_ptr()));
            }
            if let Ok(h) = GetDlgItem(self.dlg, ID_BTN_ADD) {
                let _ = EnableWindow(h, !self.checked.is_empty());
            }
        }
    }

    fn is_already_in_config(&self, id: &str) -> bool {
        self.cfg
            .lock()
            .map(|c| c.stations.iter().any(|s| s.sn == id))
            .unwrap_or(false)
    }

    fn add_device_to_config(&self, dev: &ParsedBleDevice) {
        if let Ok(mut cfg) = self.cfg.lock() {
            if !cfg.stations.iter().any(|s| s.sn == dev.id) {
                crate::log::info(&format!(
                    "Added device [{:?}] {} '{}' ({})",
                    dev.tier, dev.brand, dev.name, dev.id
                ));
                cfg.stations.push(StationConfig {
                    sn: dev.id.clone(),
                    name: dev.name.clone(),
                    visible: true,
                });
            }
        }
    }
}

fn register_classes() {
    REG_CLASSES.call_once(|| {
        let cls_dlg = to_wide(SCANNER_CLASS);
        let cls_list = to_wide(LIST_CLASS);
        unsafe {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            let wc_dlg = WNDCLASSW {
                lpfnWndProc: Some(scanner_dlg_proc),
                hInstance: hinst.into(),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                hbrBackground: create_brush(BG_MAIN),
                lpszClassName: PCWSTR(cls_dlg.as_ptr()),
                ..Default::default()
            };
            RegisterClassW(&wc_dlg);

            let wc_list = WNDCLASSW {
                lpfnWndProc: Some(scanner_list_proc),
                hInstance: hinst.into(),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: PCWSTR(cls_list.as_ptr()),
                ..Default::default()
            };
            RegisterClassW(&wc_list);
        }
    });
}

unsafe fn create_btn(
    parent: HWND,
    text: &str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: i32,
    font: HFONT,
) -> HWND {
    let cls = to_wide("BUTTON");
    let txt = to_wide(text);
    let hinst = GetModuleHandleW(None).unwrap_or_default();
    let ctrl = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(cls.as_ptr()),
        PCWSTR(txt.as_ptr()),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32),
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
        apply_control_dark_theme(ctrl, "BUTTON", BS_PUSHBUTTON as u32);
    }
    ctrl
}

pub unsafe fn open_ble_scanner_modal(parent: HWND, lang: Lang, cfg: Arc<Mutex<AppConfig>>) {
    register_classes();
    let s = tr(lang);

    let state = Box::new(ScannerState {
        dlg: HWND::default(),
        list_hwnd: HWND::default(),
        lang,
        cfg,
        stop_scan: Arc::new(AtomicBool::new(false)),
        devices: Arc::new(Mutex::new(HashMap::new())),
        hw_state: Arc::new(Mutex::new(BleHardwareState::Available)),
        order: Vec::new(),
        checked: HashSet::new(),
        scroll_pos: 0,
        is_hovered: false,
        hovered_row: None,
        dirty_paint: false,
        font_reg: create_segoe_font(13, false),
        font_bold: create_segoe_font(13, true),
        br_bg: create_brush(BG_MAIN),
        br_list_bg: create_brush(BG_CARD),
        br_row_hover: create_brush(BG_UPS),
        br_border: create_brush(BORDER),
        br_green: create_brush(ACCENT_GREEN),
        br_yellow: create_brush(ACCENT_YELLOW),
        br_grey: create_brush(TEXT_MUT),
        br_chk_fill: create_brush(rgb(0x38, 0xC8, 0x82)),
    });
    let state_ptr = Box::into_raw(state);

    let cls = to_wide(SCANNER_CLASS);
    let title = to_wide(s.scan_title);
    let hinst = GetModuleHandleW(None).unwrap_or_default();
    let dlg = CreateWindowExW(
        WS_EX_DLGMODALFRAME,
        PCWSTR(cls.as_ptr()),
        PCWSTR(title.as_ptr()),
        WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
        240,
        180,
        DLG_W,
        DLG_H,
        parent,
        None,
        hinst,
        None,
    )
    .unwrap_or_default();

    if dlg.0.is_null() {
        drop(Box::from_raw(state_ptr));
        return;
    }

    (*state_ptr).dlg = dlg;
    SetWindowLongPtrW(dlg, GWLP_USERDATA, state_ptr as isize);
    apply_dark_dwm(dlg, true);

    let f = (*state_ptr).font_reg;

    // Status / legend label
    let cls_static = to_wide("STATIC");
    let w_hint = to_wide(s.scan_live_hint);
    let h_lbl = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(cls_static.as_ptr()),
        PCWSTR(w_hint.as_ptr()),
        WS_CHILD | WS_VISIBLE,
        16,
        10,
        452,
        22,
        dlg,
        HMENU(ID_LBL_STATUS as isize as *mut _),
        hinst,
        None,
    )
    .unwrap_or_default();
    if !h_lbl.0.is_null() {
        SendMessageW(h_lbl, WM_SETFONT, WPARAM(f.0 as usize), LPARAM(1));
    }

    // 10-row scrollable list control
    let cls_list = to_wide(LIST_CLASS);
    let list_hwnd = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(cls_list.as_ptr()),
        PCWSTR::null(),
        WS_CHILD | WS_VISIBLE | WS_BORDER | WS_VSCROLL,
        16,
        36,
        452,
        LIST_H + 2,
        dlg,
        HMENU(ID_LIST as isize as *mut _),
        hinst,
        None,
    )
    .unwrap_or_default();
    (*state_ptr).list_hwnd = list_hwnd;
    SetWindowLongPtrW(list_hwnd, GWLP_USERDATA, state_ptr as isize);
    set_window_theme(list_hwnd, "DarkMode_Explorer", None);

    create_btn(dlg, s.btn_refresh, 16, 310, 102, 26, ID_BTN_REFRESH, f);
    let h_add = create_btn(dlg, s.btn_add_selected, 276, 310, 94, 26, ID_BTN_ADD, f);
    let _ = EnableWindow(h_add, false);
    create_btn(dlg, s.btn_close, 378, 310, 90, 26, ID_BTN_CLOSE, f);

    (*state_ptr).update_scrollbar();
    (*state_ptr).start_scanner();
    let _ = SetTimer(dlg, TIMER_PAINT, 500, None);
    let _ = SetTimer(dlg, TIMER_RESORT, 2500, None);

    let _ = EnableWindow(parent, false);
    let _ = ShowWindow(dlg, SW_SHOW);

    let mut msg = MSG::default();
    while IsWindow(dlg).as_bool() {
        let ret = GetMessageW(&mut msg, None, 0, 0);
        if ret.0 <= 0 {
            break;
        }
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }

    let _ = EnableWindow(parent, true);
    let _ = SetForegroundWindow(parent);
}

unsafe extern "system" fn scanner_dlg_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ScannerState;
            if !ptr.is_null() {
                let hdc = HDC(wparam.0 as *mut _);
                SetTextColor(hdc, TEXT_PRI);
                SetBkColor(hdc, BG_MAIN);
                return LRESULT((*ptr).br_bg.0 as isize);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_SCAN_PING => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ScannerState;
            if !ptr.is_null() {
                let st = &mut *ptr;
                st.sync_new_without_jumping();
                st.dirty_paint = true;
                st.update_status_and_add_btn();
            }
            LRESULT(0)
        }
        WM_TIMER => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ScannerState;
            if !ptr.is_null() {
                let st = &mut *ptr;
                if wparam.0 == TIMER_PAINT && st.dirty_paint {
                    st.dirty_paint = false;
                    let _ = InvalidateRect(st.list_hwnd, None, false);
                } else if wparam.0 == TIMER_RESORT && !st.is_hovered {
                    // Пересортировка каждые 2.5 сек, ТОЛЬКО если курсор не над списком
                    st.resort_now();
                }
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ScannerState;
            if ptr.is_null() {
                return LRESULT(0);
            }
            let st = &mut *ptr;
            let ctrl_id = (wparam.0 & 0xFFFF) as i32;
            match ctrl_id {
                ID_BTN_REFRESH => {
                    if let Ok(mut map) = st.devices.lock() {
                        map.clear();
                    }
                    st.order.clear();
                    st.checked.clear();
                    st.scroll_pos = 0;
                    st.update_scrollbar();
                    st.update_status_and_add_btn();
                    st.start_scanner();
                    let _ = InvalidateRect(st.list_hwnd, None, true);
                }
                ID_BTN_ADD => {
                    if let Ok(map) = st.devices.lock() {
                        for id in &st.checked {
                            if let Some(dev) = map.get(id) {
                                st.add_device_to_config(dev);
                            }
                        }
                    }
                    let _ = DestroyWindow(hwnd);
                }
                ID_BTN_CLOSE => {
                    let _ = DestroyWindow(hwnd);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(hwnd, TIMER_PAINT);
            let _ = KillTimer(hwnd, TIMER_RESORT);
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ScannerState;
            if !ptr.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                if !(*ptr).list_hwnd.0.is_null() {
                    SetWindowLongPtrW((*ptr).list_hwnd, GWLP_USERDATA, 0);
                }
                drop(Box::from_raw(ptr));
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn scanner_list_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ScannerState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let st = &mut *ptr;

    match msg {
        WM_MOUSEMOVE => {
            if !st.is_hovered {
                st.is_hovered = true;
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
            }
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let row_idx = st.scroll_pos + (y.max(0) / ROW_H) as usize;
            let new_hov = (row_idx < st.order.len()).then_some(row_idx);
            if st.hovered_row != new_hov {
                st.hovered_row = new_hov;
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            st.is_hovered = false;
            st.hovered_row = None;
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
            if delta > 0 {
                st.scroll_pos = st.scroll_pos.saturating_sub(2);
            } else if delta < 0 {
                let max_s = st.order.len().saturating_sub(VISIBLE_ROWS);
                st.scroll_pos = (st.scroll_pos + 2).min(max_s);
            }
            st.update_scrollbar();
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_VSCROLL => {
            let code = (wparam.0 & 0xFFFF) as u32;
            let max_s = st.order.len().saturating_sub(VISIBLE_ROWS);
            match code {
                x if x == SB_LINEUP.0 as u32 => st.scroll_pos = st.scroll_pos.saturating_sub(1),
                x if x == SB_LINEDOWN.0 as u32 => st.scroll_pos = (st.scroll_pos + 1).min(max_s),
                x if x == SB_PAGEUP.0 as u32 => {
                    st.scroll_pos = st.scroll_pos.saturating_sub(VISIBLE_ROWS);
                }
                x if x == SB_PAGEDOWN.0 as u32 => {
                    st.scroll_pos = (st.scroll_pos + VISIBLE_ROWS).min(max_s);
                }
                x if x == SB_THUMBTRACK.0 as u32 => {
                    let pos = ((wparam.0 >> 16) & 0xFFFF) as usize;
                    st.scroll_pos = pos.min(max_s);
                }
                _ => {}
            }
            st.update_scrollbar();
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let row_idx = st.scroll_pos + (y.max(0) / ROW_H) as usize;
            if let Some(id) = st.order.get(row_idx).cloned() {
                let tier = st
                    .devices
                    .lock()
                    .ok()
                    .and_then(|m| m.get(&id).map(|d| d.tier));
                // Только Green и Yellow имеют чекбокс для добавления
                if matches!(tier, Some(DeviceTier::Green | DeviceTier::Yellow)) {
                    if !st.checked.remove(&id) {
                        st.checked.insert(id);
                    }
                    st.update_status_and_add_btn();
                    let _ = InvalidateRect(hwnd, None, false);
                }
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let row_idx = st.scroll_pos + (y.max(0) / ROW_H) as usize;
            if let Some(id) = st.order.get(row_idx).cloned() {
                let dev_opt = st.devices.lock().ok().and_then(|m| m.get(&id).cloned());
                if let Some(dev) = dev_opt {
                    if dev.tier == DeviceTier::Grey {
                        let s = tr(st.lang);
                        if let Ok(hmenu) = CreatePopupMenu() {
                            let w_item = to_wide(s.scan_force_add);
                            let _ = AppendMenuW(
                                hmenu,
                                MF_STRING,
                                ID_CTX_FORCE_ADD as usize,
                                PCWSTR(w_item.as_ptr()),
                            );
                            let mut pt = POINT::default();
                            let _ = GetCursorPos(&mut pt);
                            let _menu_guard = crate::ui::widget::PopupMenuGuard::enter();
                            let cmd = TrackPopupMenu(
                                hmenu,
                                TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD,
                                pt.x,
                                pt.y,
                                0,
                                hwnd,
                                None,
                            );
                            drop(_menu_guard);
                            let _ = DestroyMenu(hmenu);
                            if cmd.0 as u32 == ID_CTX_FORCE_ADD {
                                let w_body = to_wide(s.scan_grey_warn_body);
                                let w_title = to_wide(s.scan_grey_warn_title);
                                let res = MessageBoxW(
                                    st.dlg,
                                    PCWSTR(w_body.as_ptr()),
                                    PCWSTR(w_title.as_ptr()),
                                    MB_OKCANCEL | MB_ICONWARNING | MB_DEFBUTTON2,
                                );
                                if res == IDOK {
                                    st.add_device_to_config(&dev);
                                    let _ = InvalidateRect(hwnd, None, false);
                                }
                            }
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            FillRect(hdc, &rc, st.br_list_bg);
            SetBkMode(hdc, TRANSPARENT);

            let s = tr(st.lang);
            if st.order.is_empty() {
                SelectObject(hdc, st.font_reg);
                SetTextColor(hdc, TEXT_MUT);
                let mut r = rc;
                let mut w = to_wide(s.scan_scanning);
                let n = w.len().saturating_sub(1);
                DrawTextW(
                    hdc,
                    &mut w[..n],
                    &mut r,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
            } else {
                let map_snap: HashMap<String, ParsedBleDevice> =
                    st.devices.lock().map(|m| m.clone()).unwrap_or_default();

                for vis_i in 0..VISIBLE_ROWS {
                    let idx = st.scroll_pos + vis_i;
                    let Some(id) = st.order.get(idx) else {
                        break;
                    };
                    let Some(dev) = map_snap.get(id) else {
                        continue;
                    };

                    let top = (vis_i as i32) * ROW_H;
                    let bot = top + ROW_H;
                    let row_rc = RECT {
                        left: 0,
                        top,
                        right: rc.right,
                        bottom: bot,
                    };
                    if st.hovered_row == Some(idx) {
                        FillRect(hdc, &row_rc, st.br_row_hover);
                    }

                    // Левая цветовая полоска тира (Green / Yellow / Grey)
                    let tier_br = match dev.tier {
                        DeviceTier::Green => st.br_green,
                        DeviceTier::Yellow => st.br_yellow,
                        DeviceTier::Grey => st.br_grey,
                    };
                    let strip = RECT {
                        left: 0,
                        top: top + 2,
                        right: 4,
                        bottom: bot - 2,
                    };
                    FillRect(hdc, &strip, tier_br);

                    // Чекбокс только для Green и Yellow (для Grey — пусто)
                    let text_left = if dev.tier != DeviceTier::Grey {
                        let chk_rc = RECT {
                            left: 10,
                            top: top + 6,
                            right: 24,
                            bottom: top + 20,
                        };
                        if st.checked.contains(id) {
                            FillRect(hdc, &chk_rc, st.br_chk_fill);
                        }
                        FrameRect(hdc, &chk_rc, st.br_border);
                        30
                    } else {
                        12
                    };

                    // Имя + бренд / подсказка
                    let is_added = st.is_already_in_config(id);
                    let label = match dev.tier {
                        DeviceTier::Green => {
                            if is_added {
                                format!("{} ({}) [{}]", dev.name, dev.id, s.scan_added_tag)
                            } else {
                                format!("{} ({})", dev.name, dev.id)
                            }
                        }
                        DeviceTier::Yellow => {
                            let base = if let Some(ref hint) = dev.extra_hint {
                                format!("{} • {} • {}", dev.brand, dev.name, hint)
                            } else if dev.soc.is_none() {
                                format!("{} • {} ({})", dev.brand, dev.name, s.scan_passive_unavail)
                            } else {
                                format!("{} • {}", dev.brand, dev.name)
                            };
                            if is_added {
                                format!("{} [{}]", base, s.scan_added_tag)
                            } else {
                                base
                            }
                        }
                        DeviceTier::Grey => {
                            if is_added {
                                format!("{} [{}]", dev.name, s.scan_added_tag)
                            } else {
                                dev.name.clone()
                            }
                        }
                    };

                    SelectObject(
                        hdc,
                        if dev.tier == DeviceTier::Green {
                            st.font_bold
                        } else {
                            st.font_reg
                        },
                    );
                    let name_col = match dev.tier {
                        DeviceTier::Green => TEXT_PRI,
                        DeviceTier::Yellow => ACCENT_YELLOW,
                        DeviceTier::Grey => TEXT_MUT,
                    };
                    SetTextColor(hdc, name_col);
                    let mut name_rc = RECT {
                        left: text_left,
                        top,
                        right: rc.right - 104,
                        bottom: bot,
                    };
                    let mut w_lbl = to_wide(&label);
                    let n_lbl = w_lbl.len().saturating_sub(1);
                    DrawTextW(
                        hdc,
                        &mut w_lbl[..n_lbl],
                        &mut name_rc,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );

                    // SoC %
                    SelectObject(hdc, st.font_bold);
                    let (soc_txt, s_col) = match dev.soc {
                        Some(v) => (format!("{}%", v), soc_color(v)),
                        None => ("—".to_string(), TEXT_MUT),
                    };
                    SetTextColor(hdc, s_col);
                    let mut soc_rc = RECT {
                        left: rc.right - 102,
                        top,
                        right: rc.right - 56,
                        bottom: bot,
                    };
                    let mut w_soc = to_wide(&soc_txt);
                    let n_soc = w_soc.len().saturating_sub(1);
                    DrawTextW(
                        hdc,
                        &mut w_soc[..n_soc],
                        &mut soc_rc,
                        DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
                    );

                    // RSSI dBm
                    SelectObject(hdc, st.font_reg);
                    SetTextColor(hdc, TEXT_MUT);
                    let mut rssi_rc = RECT {
                        left: rc.right - 54,
                        top,
                        right: rc.right - 6,
                        bottom: bot,
                    };
                    let mut w_rssi = to_wide(&format!("{}dBm", dev.rssi));
                    let n_rssi = w_rssi.len().saturating_sub(1);
                    DrawTextW(
                        hdc,
                        &mut w_rssi[..n_rssi],
                        &mut rssi_rc,
                        DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
                    );
                }
            }
            let _ = EndPaint(hwnd, &mut ps);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
