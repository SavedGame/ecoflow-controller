//! Компактный тёмный topmost-виджет с ручкой перетаскивания справа.
//! Показывает выбранные станции (имя + % или «—» при устаревании >90с),
//! мягко подсвечивает UPS-строку, зажимает координаты в видимую рабочую область монитора
//! и полностью уничтожается (DestroyWindow) при скрытии.

use crate::engine::WidgetRow;
use crate::i18n::{tr, Lang};
use crate::ui::theme::{
    apply_dark_dwm, create_brush, create_segoe_font, local_clock_hhmm, soc_color, to_wide,
    windows_accent_color, ACCENT_BLUE, ACCENT_YELLOW, BG_GRIP, BG_MAIN, BG_UPS, BORDER, TEXT_MUT,
    TEXT_PRI,
};
use crate::ui::{WM_WIDGET_MOVED, WM_WIDGET_RCLICK};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Once;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreatePen, DeleteObject, DrawTextW, EndPaint, FillRect, FrameRect,
    GetMonitorInfoW, InvalidateRect, LineTo, MonitorFromPoint, MoveToEx, SelectObject,
    SetBkMode, SetTextColor, DT_LEFT, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, HBRUSH, HFONT,
    MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT, PS_SOLID, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowW, GetClassNameW,
    GetForegroundWindow, GetGUIThreadInfo, GetWindow, GetWindowLongPtrW, GetWindowLongW,
    GetWindowRect, GetWindowThreadProcessId, IsWindowVisible, LoadCursorW, PostMessageW,
    RegisterClassW, SendMessageW, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, GUITHREADINFO, GUI_INMENUMODE, GUI_POPUPMENUMODE, GWLP_USERDATA, GWL_EXSTYLE,
    GW_HWNDPREV, HTCAPTION, HWND_TOPMOST, IDC_ARROW, LWA_ALPHA, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SW_SHOWNOACTIVATE, WM_DESTROY, WM_EXITSIZEMOVE, WM_LBUTTONDOWN,
    WM_NCLBUTTONDOWN, WM_PAINT, WM_RBUTTONUP, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const WIDGET_CLASS: &str = "EcoFlowV1WidgetClass";
const CLOCK_H: i32 = 20;
const ROW_H: i32 = 24;
const PAD_V: i32 = 6;
const PAD_H: i32 = 10;
const GRIP_W: i32 = 28;
const MIN_W: i32 = 166;
const MAX_W: i32 = 256;
const SNAP_DIST: i32 = 18;

static REG_ONCE: Once = Once::new();
static OUR_MENU_OPEN: AtomicBool = AtomicBool::new(false);

/// RAII-флаг открытого контекстного меню нашего процесса (на время `TrackPopupMenu`).
pub struct PopupMenuGuard;

impl PopupMenuGuard {
    pub fn enter() -> Self {
        OUR_MENU_OPEN.store(true, Ordering::SeqCst);
        Self
    }
}

impl Drop for PopupMenuGuard {
    fn drop(&mut self) {
        OUR_MENU_OPEN.store(false, Ordering::SeqCst);
    }
}

/// Проверяет, открыто ли сейчас любое контекстное меню (наше, классическое Win32 `#32768`,
/// режим меню в активном GUI-потоке или XAML-меню Windows 11).
fn is_context_menu_open() -> bool {
    if OUR_MENU_OPEN.load(Ordering::SeqCst) {
        return true;
    }
    unsafe {
        let cls_menu = to_wide("#32768");
        if let Ok(hmenu_wnd) = FindWindowW(PCWSTR(cls_menu.as_ptr()), PCWSTR::null()) {
            if !hmenu_wnd.0.is_null() && IsWindowVisible(hmenu_wnd).as_bool() {
                return true;
            }
        }

        let mut gti = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if GetGUIThreadInfo(0, &mut gti).is_ok()
            && (gti.flags.0 & (GUI_INMENUMODE.0 | GUI_POPUPMENUMODE.0)) != 0
        {
            return true;
        }

        let fg = GetForegroundWindow();
        if !fg.0.is_null() {
            let mut buf = [0u16; 128];
            let len = GetClassNameW(fg, &mut buf) as usize;
            if len > 0 {
                let cls = String::from_utf16_lossy(&buf[..len]);
                if cls == "Xaml_WindowedPopupClass" || cls == "Windows.UI.Core.CoreWindow" {
                    return true;
                }
            }
        }
    }
    false
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WidgetAppearance {
    pub opacity: u8,
    pub show_clock: bool,
    pub clock_win_accent: bool,
    pub ble_active: bool,
}

#[derive(Debug, Clone, Copy, Default)]
struct EdgeSnap {
    left: bool,
    right: bool,
    top: bool,
    bottom: bool,
}

struct WidgetState {
    owner: HWND,
    rows: Vec<WidgetRow>,
    lang: Lang,
    appearance: WidgetAppearance,
    snap: EdgeSnap,
    font_reg: HFONT,
    font_bold: HFONT,
    br_bg: HBRUSH,
    br_ups: HBRUSH,
    br_grip: HBRUSH,
    br_border: HBRUSH,
    br_accent: HBRUSH,
}

impl Drop for WidgetState {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.font_reg);
            let _ = DeleteObject(self.font_bold);
            let _ = DeleteObject(self.br_bg);
            let _ = DeleteObject(self.br_ups);
            let _ = DeleteObject(self.br_grip);
            let _ = DeleteObject(self.br_border);
            let _ = DeleteObject(self.br_accent);
        }
    }
}

/// Возвращает рабочую область (`rcWork`) ближайшего активного монитора.
fn nearest_work_area(x: i32, y: i32, w: i32, h: i32) -> RECT {
    unsafe {
        let pt = POINT {
            x: x + w / 2,
            y: y + h / 2,
        };
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            return mi.rcWork;
        }
    }
    RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    }
}

/// Вычисляет прилипание к краям монитора (в пределах `SNAP_DIST`) и зажимает координаты в `rcWork`.
fn snap_and_clamp(x: i32, y: i32, w: i32, h: i32) -> (i32, i32, EdgeSnap) {
    let rc = nearest_work_area(x, y, w, h);
    let max_x = (rc.right - w).max(rc.left);
    let max_y = (rc.bottom - h).max(rc.top);
    let mut cx = x.clamp(rc.left, max_x);
    let mut cy = y.clamp(rc.top, max_y);
    let mut snap = EdgeSnap::default();

    if (cx - rc.left).abs() <= SNAP_DIST {
        cx = rc.left;
        snap.left = true;
    } else if (rc.right - (cx + w)).abs() <= SNAP_DIST {
        cx = max_x;
        snap.right = true;
    }
    if (cy - rc.top).abs() <= SNAP_DIST {
        cy = rc.top;
        snap.top = true;
    } else if (rc.bottom - (cy + h)).abs() <= SNAP_DIST {
        cy = max_y;
        snap.bottom = true;
    }
    (cx, cy, snap)
}

/// Пересчитывает координаты при изменении размера виджета или отключении 2-го монитора,
/// сохраняя прилипание к краям и гарантируя попадание в видимую область активного экрана.
fn apply_snap_and_clamp(x: i32, y: i32, w: i32, h: i32, snap: EdgeSnap) -> (i32, i32) {
    let rc = nearest_work_area(x, y, w, h);
    let max_x = (rc.right - w).max(rc.left);
    let max_y = (rc.bottom - h).max(rc.top);
    let cx = if snap.left {
        rc.left
    } else if snap.right {
        max_x
    } else {
        x.clamp(rc.left, max_x)
    };
    let cy = if snap.top {
        rc.top
    } else if snap.bottom {
        max_y
    } else {
        y.clamp(rc.top, max_y)
    };
    (cx, cy)
}

fn calc_size(rows: &[WidgetRow], show_clock: bool) -> (i32, i32) {
    let count = rows.len().max(1) as i32;
    let clock_extra = if show_clock { CLOCK_H } else { 0 };
    let h = PAD_V * 2 + clock_extra + count * ROW_H;
    let max_name_chars = rows
        .iter()
        .map(|r| r.name.chars().count())
        .max()
        .unwrap_or(10) as i32;
    let w = (PAD_H * 2 + max_name_chars * 8 + 52 + GRIP_W).clamp(MIN_W, MAX_W);
    (w, h)
}

fn opacity_to_alpha(opacity_pct: u8) -> u8 {
    let pct = opacity_pct.clamp(30, 100) as u32;
    ((pct * 255) / 100) as u8
}

pub struct WidgetWindow {
    hwnd: HWND,
}

impl WidgetWindow {
    pub fn new_hidden() -> Self {
        Self {
            hwnd: HWND::default(),
        }
    }

    pub fn is_open(&self) -> bool {
        !self.hwnd.0.is_null()
    }

    pub fn show(
        &mut self,
        owner: HWND,
        x: i32,
        y: i32,
        rows: Vec<WidgetRow>,
        lang: Lang,
        appearance: WidgetAppearance,
    ) {
        if self.is_open() {
            self.update(rows, lang, appearance);
            return;
        }
        register_class();
        let (w, h) = calc_size(&rows, appearance.show_clock);
        let (cx, cy, snap) = snap_and_clamp(x, y, w, h);

        let state = Box::new(WidgetState {
            owner,
            rows,
            lang,
            appearance,
            snap,
            font_reg: create_segoe_font(14, false),
            font_bold: create_segoe_font(14, true),
            br_bg: create_brush(BG_MAIN),
            br_ups: create_brush(BG_UPS),
            br_grip: create_brush(BG_GRIP),
            br_border: create_brush(BORDER),
            br_accent: create_brush(ACCENT_BLUE),
        });
        let state_ptr = Box::into_raw(state);

        let cls = to_wide(WIDGET_CLASS);
        unsafe {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                PCWSTR(cls.as_ptr()),
                PCWSTR::null(),
                WS_POPUP,
                cx,
                cy,
                w,
                h,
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
            let _ = SetLayeredWindowAttributes(
                hwnd,
                COLORREF(0),
                opacity_to_alpha(appearance.opacity),
                LWA_ALPHA,
            );
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = InvalidateRect(hwnd, None, true);
            self.hwnd = hwnd;
        }
    }

    pub fn hide(&mut self) {
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = HWND::default();
        }
    }

    pub fn update(&mut self, rows: Vec<WidgetRow>, lang: Lang, appearance: WidgetAppearance) {
        if self.hwnd.0.is_null() {
            return;
        }
        unsafe {
            let ptr = GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) as *mut WidgetState;
            if ptr.is_null() {
                return;
            }
            let st = &mut *ptr;
            let (new_w, new_h) = calc_size(&rows, appearance.show_clock);
            let opacity_changed = st.appearance.opacity != appearance.opacity;
            st.rows = rows;
            st.lang = lang;
            st.appearance = appearance;

            if opacity_changed {
                let _ = SetLayeredWindowAttributes(
                    self.hwnd,
                    COLORREF(0),
                    opacity_to_alpha(appearance.opacity),
                    LWA_ALPHA,
                );
            }

            let mut rc = RECT::default();
            if GetWindowRect(self.hwnd, &mut rc).is_ok() {
                let cur_w = rc.right - rc.left;
                let cur_h = rc.bottom - rc.top;
                // Всегда проверяем прилипание и границы при добавлении/убирании строк
                let (cx, cy) = apply_snap_and_clamp(rc.left, rc.top, new_w, new_h, st.snap);
                if cur_w != new_w || cur_h != new_h || cx != rc.left || cy != rc.top {
                    let _ = SetWindowPos(
                        self.hwnd,
                        None,
                        cx,
                        cy,
                        new_w,
                        new_h,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                    if cx != rc.left || cy != rc.top {
                        let _ = PostMessageW(
                            st.owner,
                            WM_WIDGET_MOVED,
                            WPARAM(cx as isize as usize),
                            LPARAM(cy as isize),
                        );
                    }
                }
            }
            let _ = InvalidateRect(self.hwnd, None, false);
        }
        self.ensure_topmost();
    }

    /// Если другое приложение с «Поверх всех окон» (например, MPC-HC / KMPlayer)
    /// перекрыло виджет в Z-order, мягко поднимаем виджет обратно поверх него без захвата фокуса.
    pub fn ensure_topmost(&self) {
        if self.hwnd.0.is_null() || is_context_menu_open() {
            return;
        }
        unsafe {
            let my_pid = GetCurrentProcessId();
            let mut cur = GetWindow(self.hwnd, GW_HWNDPREV).unwrap_or_default();
            let mut foreign_topmost_above = false;
            let mut steps = 0;
            while !cur.0.is_null() && steps < 64 {
                steps += 1;
                if IsWindowVisible(cur).as_bool() {
                    let ex = GetWindowLongW(cur, GWL_EXSTYLE) as u32;
                    if (ex & WS_EX_TOPMOST.0) != 0 {
                        let mut pid = 0u32;
                        GetWindowThreadProcessId(cur, Some(&mut pid));
                        if pid != my_pid {
                            foreign_topmost_above = true;
                            break;
                        }
                    }
                }
                cur = GetWindow(cur, GW_HWNDPREV).unwrap_or_default();
            }
            if foreign_topmost_above {
                let _ = SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }

    /// Вызывается при WM_DISPLAYCHANGE: возвращает виджет в видимую область активного монитора,
    /// сохраняя прилипание к краям (например, при отключении 2-го экрана).
    pub fn clamp_on_display_change(&self) -> Option<(i32, i32)> {
        if self.hwnd.0.is_null() {
            return None;
        }
        unsafe {
            let ptr = GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) as *mut WidgetState;
            let snap = if !ptr.is_null() {
                (*ptr).snap
            } else {
                EdgeSnap::default()
            };
            let mut rc = RECT::default();
            if GetWindowRect(self.hwnd, &mut rc).is_ok() {
                let w = rc.right - rc.left;
                let h = rc.bottom - rc.top;
                let (cx, cy) = apply_snap_and_clamp(rc.left, rc.top, w, h, snap);
                if cx != rc.left || cy != rc.top {
                    let _ = SetWindowPos(
                        self.hwnd,
                        None,
                        cx,
                        cy,
                        w,
                        h,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                    return Some((cx, cy));
                }
            }
        }
        None
    }
}

impl Drop for WidgetWindow {
    fn drop(&mut self) {
        self.hide();
    }
}

fn register_class() {
    REG_ONCE.call_once(|| {
        let cls = to_wide(WIDGET_CLASS);
        unsafe {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            let wc = WNDCLASSW {
                lpfnWndProc: Some(widget_wnd_proc),
                hInstance: hinst.into(),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: PCWSTR(cls.as_ptr()),
                ..Default::default()
            };
            RegisterClassW(&wc);
        }
    });
}

unsafe extern "system" fn widget_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_LBUTTONDOWN => {
            // Перетаскивание за любую область виджета (включая правую ручку)
            let _ = ReleaseCapture();
            SendMessageW(hwnd, WM_NCLBUTTONDOWN, WPARAM(HTCAPTION as usize), LPARAM(0));
            LRESULT(0)
        }
        WM_EXITSIZEMOVE => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WidgetState;
            if !ptr.is_null() {
                let st = &mut *ptr;
                let mut rc = RECT::default();
                if GetWindowRect(hwnd, &mut rc).is_ok() {
                    let w = rc.right - rc.left;
                    let h = rc.bottom - rc.top;
                    let (cx, cy, snap) = snap_and_clamp(rc.left, rc.top, w, h);
                    st.snap = snap;
                    if cx != rc.left || cy != rc.top {
                        let _ = SetWindowPos(
                            hwnd,
                            None,
                            cx,
                            cy,
                            w,
                            h,
                            SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                    }
                    let _ = PostMessageW(
                        st.owner,
                        WM_WIDGET_MOVED,
                        WPARAM(cx as isize as usize),
                        LPARAM(cy as isize),
                    );
                }
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WidgetState;
            if !ptr.is_null() {
                let _ = PostMessageW((*ptr).owner, WM_WIDGET_RCLICK, WPARAM(0), LPARAM(0));
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WidgetState;
            if !ptr.is_null() {
                let st = &*ptr;
                let mut rc = RECT::default();
                let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut rc);

                FillRect(hdc, &rc, st.br_bg);

                // Правая широкая ручка перетаскивания (28px) со значком Bluetooth
                let grip_rc = RECT {
                    left: rc.right - GRIP_W,
                    top: rc.top + 1,
                    right: rc.right - 1,
                    bottom: rc.bottom - 1,
                };
                FillRect(hdc, &grip_rc, st.br_grip);
                let bt_col = if st.appearance.ble_active {
                    ACCENT_BLUE
                } else {
                    TEXT_MUT
                };
                let cx = (grip_rc.left + grip_rc.right) / 2;
                let cy = (grip_rc.top + grip_rc.bottom) / 2;
                let pen = CreatePen(PS_SOLID, 2, bt_col);
                let old_pen = SelectObject(hdc, pen);
                // Классическая руна Bluetooth
                let _ = MoveToEx(hdc, cx, cy - 6, None);
                let _ = LineTo(hdc, cx, cy + 7);
                let _ = MoveToEx(hdc, cx, cy - 6, None);
                let _ = LineTo(hdc, cx + 4, cy - 3);
                let _ = LineTo(hdc, cx - 4, cy + 3);
                let _ = MoveToEx(hdc, cx, cy + 6, None);
                let _ = LineTo(hdc, cx + 4, cy + 3);
                let _ = LineTo(hdc, cx - 4, cy - 3);
                SelectObject(hdc, old_pen);
                let _ = DeleteObject(pen);

                SetBkMode(hdc, TRANSPARENT);
                let content_right = rc.right - GRIP_W - PAD_H;
                let mut y_off = PAD_V;

                if st.appearance.show_clock {
                    SelectObject(hdc, st.font_bold);
                    let clock_col = if st.appearance.clock_win_accent {
                        windows_accent_color().unwrap_or(ACCENT_YELLOW)
                    } else {
                        ACCENT_YELLOW
                    };
                    SetTextColor(hdc, clock_col);
                    let mut clk_rc = RECT {
                        left: PAD_H,
                        top: y_off,
                        right: content_right,
                        bottom: y_off + CLOCK_H,
                    };
                    let mut w_clk = to_wide(&local_clock_hhmm());
                    let n_clk = w_clk.len().saturating_sub(1);
                    DrawTextW(
                        hdc,
                        &mut w_clk[..n_clk],
                        &mut clk_rc,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                    );
                    y_off += CLOCK_H;
                }

                if st.rows.is_empty() {
                    SelectObject(hdc, st.font_reg);
                    SetTextColor(hdc, TEXT_MUT);
                    let mut txt_rc = RECT {
                        left: PAD_H,
                        top: y_off,
                        right: content_right,
                        bottom: rc.bottom - PAD_V,
                    };
                    let mut w = to_wide(tr(st.lang).widget_no_stations);
                    let n = w.len().saturating_sub(1);
                    DrawTextW(
                        hdc,
                        &mut w[..n],
                        &mut txt_rc,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                    );
                } else {
                    for (idx, row) in st.rows.iter().enumerate() {
                        let top = y_off + (idx as i32) * ROW_H;
                        let bot = top + ROW_H;
                        if row.is_ups {
                            let row_bg = RECT {
                                left: 2,
                                top,
                                right: rc.right - GRIP_W - 2,
                                bottom: bot,
                            };
                            FillRect(hdc, &row_bg, st.br_ups);
                            let bar = RECT {
                                left: 2,
                                top: top + 3,
                                right: 5,
                                bottom: bot - 3,
                            };
                            FillRect(hdc, &bar, st.br_accent);
                        }

                        // Имя станции
                        SelectObject(hdc, if row.is_ups { st.font_bold } else { st.font_reg });
                        SetTextColor(hdc, TEXT_PRI);
                        let mut name_rc = RECT {
                            left: PAD_H,
                            top,
                            right: content_right - 42,
                            bottom: bot,
                        };
                        let mut w_name = to_wide(&row.name);
                        let n_name = w_name.len().saturating_sub(1);
                        DrawTextW(
                            hdc,
                            &mut w_name[..n_name],
                            &mut name_rc,
                            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                        );

                        // Процент или «—»
                        SelectObject(hdc, st.font_bold);
                        let (soc_str, col) = match row.soc {
                            Some(v) => (format!("{}%", v), soc_color(v)),
                            None => ("—".to_string(), TEXT_MUT),
                        };
                        SetTextColor(hdc, col);
                        let mut soc_rc = RECT {
                            left: content_right - 44,
                            top,
                            right: content_right,
                            bottom: bot,
                        };
                        let mut w_soc = to_wide(&soc_str);
                        let n_soc = w_soc.len().saturating_sub(1);
                        DrawTextW(
                            hdc,
                            &mut w_soc[..n_soc],
                            &mut soc_rc,
                            DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
                        );
                    }
                }

                FrameRect(hdc, &rc, st.br_border);
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_DESTROY => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WidgetState;
            if !ptr.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(ptr));
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
