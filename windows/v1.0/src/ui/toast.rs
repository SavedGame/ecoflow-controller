//! Telegram-style всплывающий тост в правом нижнем углу (SPI_GETWORKAREA):
//! WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOPMOST, 85% -> 100% на hover.
//! Поддерживает 2 режима: критический заряд (или тест) с обратным отсчётом и обновление GitHub.

use crate::config::CriticalAction;
use crate::i18n::{tr, Lang};
use crate::ui::theme::{
    apply_dark_dwm, create_brush, create_segoe_font, to_wide, ACCENT_BLUE, ACCENT_RED, BG_BTN,
    BG_BTN_HOVER, BG_CARD, BORDER, TEXT_MUT, TEXT_PRI,
};
use crate::ui::{WM_TOAST_CANCEL, WM_TOAST_NOW, WM_TOAST_UPD_OPEN, WM_TOAST_UPD_SKIP};
use std::sync::Once;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, DeleteObject, DrawTextW, EndPaint, FillRect, FrameRect, InvalidateRect, PtInRect,
    SelectObject, SetBkMode, SetTextColor, DT_CENTER, DT_LEFT, DT_SINGLELINE, DT_VCENTER, HBRUSH,
    HFONT, PAINTSTRUCT, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetWindowLongPtrW, LoadCursorW,
    PostMessageW, RegisterClassW, SetLayeredWindowAttributes, SetWindowLongPtrW, ShowWindow,
    SystemParametersInfoW, GWLP_USERDATA, IDC_ARROW, LWA_ALPHA, SPI_GETWORKAREA,
    SW_SHOWNOACTIVATE, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WM_DESTROY, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_PAINT, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

const TOAST_CLASS: &str = "EcoFlowV1ToastClass";
const WM_MOUSELEAVE: u32 = 0x02A3;
const TOAST_W: i32 = 316;
const TOAST_H: i32 = 114;
const MARGIN: i32 = 14;
const ALPHA_IDLE: u8 = 217; // ~85%
const ALPHA_HOVER: u8 = 255; // 100%

static REG_ONCE: Once = Once::new();

#[derive(Debug, Clone)]
pub enum ToastMode {
    Critical {
        is_test: bool,
        station_name: String,
        soc: u8,
        remaining_sec: u16,
        action: CriticalAction,
    },
    Update {
        version: String,
        url: String,
    },
}

struct ToastState {
    owner: HWND,
    lang: Lang,
    mode: ToastMode,
    hovered_btn: u8, // 0=none, 1=left, 2=right
    tracking_leave: bool,
    font_title: HFONT,
    font_body: HFONT,
    font_btn: HFONT,
    br_bg: HBRUSH,
    br_border: HBRUSH,
    br_btn: HBRUSH,
    br_btn_hover: HBRUSH,
    br_accent_red: HBRUSH,
    br_accent_blue: HBRUSH,
}

impl Drop for ToastState {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.font_title);
            let _ = DeleteObject(self.font_body);
            let _ = DeleteObject(self.font_btn);
            let _ = DeleteObject(self.br_bg);
            let _ = DeleteObject(self.br_border);
            let _ = DeleteObject(self.br_btn);
            let _ = DeleteObject(self.br_btn_hover);
            let _ = DeleteObject(self.br_accent_red);
            let _ = DeleteObject(self.br_accent_blue);
        }
    }
}

fn btn_rects() -> (RECT, RECT) {
    let top = TOAST_H - 36;
    let bot = TOAST_H - 10;
    let left_btn = RECT {
        left: 14,
        top,
        right: 150,
        bottom: bot,
    };
    let right_btn = RECT {
        left: 162,
        top,
        right: TOAST_W - 14,
        bottom: bot,
    };
    (left_btn, right_btn)
}

pub struct ToastWindow {
    hwnd: HWND,
}

impl ToastWindow {
    pub fn new_hidden() -> Self {
        Self {
            hwnd: HWND::default(),
        }
    }

    pub fn is_open(&self) -> bool {
        !self.hwnd.0.is_null()
    }

    pub fn show(&mut self, owner: HWND, lang: Lang, mode: ToastMode) {
        self.close();
        register_class();

        let mut wa = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        unsafe {
            let _ = SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some(&mut wa as *mut _ as *mut _),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            );
        }
        let x = (wa.right - TOAST_W - MARGIN).max(wa.left);
        let y = (wa.bottom - TOAST_H - MARGIN).max(wa.top);

        let state = Box::new(ToastState {
            owner,
            lang,
            mode,
            hovered_btn: 0,
            tracking_leave: false,
            font_title: create_segoe_font(15, true),
            font_body: create_segoe_font(14, false),
            font_btn: create_segoe_font(13, true),
            br_bg: create_brush(BG_CARD),
            br_border: create_brush(BORDER),
            br_btn: create_brush(BG_BTN),
            br_btn_hover: create_brush(BG_BTN_HOVER),
            br_accent_red: create_brush(ACCENT_RED),
            br_accent_blue: create_brush(ACCENT_BLUE),
        });
        let state_ptr = Box::into_raw(state);

        let cls = to_wide(TOAST_CLASS);
        unsafe {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                PCWSTR(cls.as_ptr()),
                PCWSTR::null(),
                WS_POPUP,
                x,
                y,
                TOAST_W,
                TOAST_H,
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
            let _ = SetLayeredWindowAttributes(hwnd, windows::Win32::Foundation::COLORREF(0), ALPHA_IDLE, LWA_ALPHA);
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = InvalidateRect(hwnd, None, true);
            self.hwnd = hwnd;
        }
    }

    /// Уменьшает таймер критического тоста на 1 сек. Возвращает Some(true), если таймер дошёл до 0.
    pub fn tick_countdown(&mut self) -> Option<bool> {
        if self.hwnd.0.is_null() {
            return None;
        }
        unsafe {
            let ptr = GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) as *mut ToastState;
            if ptr.is_null() {
                return None;
            }
            let st = &mut *ptr;
            if let ToastMode::Critical {
                remaining_sec,
                is_test,
                ..
            } = &mut st.mode
            {
                if *remaining_sec <= 1 {
                    let real = !*is_test;
                    return Some(real);
                }
                *remaining_sec -= 1;
                let _ = InvalidateRect(self.hwnd, None, false);
                return Some(false);
            }
        }
        None
    }

    pub fn current_mode(&self) -> Option<ToastMode> {
        if self.hwnd.0.is_null() {
            return None;
        }
        unsafe {
            let ptr = GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) as *mut ToastState;
            if ptr.is_null() {
                return None;
            }
            Some((*ptr).mode.clone())
        }
    }

    pub fn set_lang(&self, lang: Lang) {
        if self.hwnd.0.is_null() {
            return;
        }
        unsafe {
            let ptr = GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) as *mut ToastState;
            if !ptr.is_null() {
                (*ptr).lang = lang;
                let _ = InvalidateRect(self.hwnd, None, false);
            }
        }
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

impl Drop for ToastWindow {
    fn drop(&mut self) {
        self.close();
    }
}

fn register_class() {
    REG_ONCE.call_once(|| {
        let cls = to_wide(TOAST_CLASS);
        unsafe {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            let wc = WNDCLASSW {
                lpfnWndProc: Some(toast_wnd_proc),
                hInstance: hinst.into(),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: PCWSTR(cls.as_ptr()),
                ..Default::default()
            };
            RegisterClassW(&wc);
        }
    });
}

unsafe extern "system" fn toast_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ToastState;
            if !ptr.is_null() {
                let st = &mut *ptr;
                if !st.tracking_leave {
                    st.tracking_leave = true;
                    let _ = SetLayeredWindowAttributes(
                        hwnd,
                        windows::Win32::Foundation::COLORREF(0),
                        ALPHA_HOVER,
                        LWA_ALPHA,
                    );
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut tme);
                }
                let x = (lparam.0 & 0xFFFF) as i16 as i32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let pt = POINT { x, y };
                let (b1, b2) = btn_rects();
                let hov = if PtInRect(&b1, pt).as_bool() {
                    1
                } else if PtInRect(&b2, pt).as_bool() {
                    2
                } else {
                    0
                };
                if st.hovered_btn != hov {
                    st.hovered_btn = hov;
                    let _ = InvalidateRect(hwnd, None, false);
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ToastState;
            if !ptr.is_null() {
                let st = &mut *ptr;
                st.tracking_leave = false;
                st.hovered_btn = 0;
                let _ = SetLayeredWindowAttributes(
                    hwnd,
                    windows::Win32::Foundation::COLORREF(0),
                    ALPHA_IDLE,
                    LWA_ALPHA,
                );
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ToastState;
            if !ptr.is_null() {
                let st = &*ptr;
                let x = (lparam.0 & 0xFFFF) as i16 as i32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let pt = POINT { x, y };
                let (b1, b2) = btn_rects();
                if PtInRect(&b1, pt).as_bool() {
                    let msg_id = match st.mode {
                        ToastMode::Critical { .. } => WM_TOAST_NOW,
                        ToastMode::Update { .. } => WM_TOAST_UPD_OPEN,
                    };
                    let _ = PostMessageW(st.owner, msg_id, WPARAM(0), LPARAM(0));
                } else if PtInRect(&b2, pt).as_bool() {
                    let msg_id = match st.mode {
                        ToastMode::Critical { .. } => WM_TOAST_CANCEL,
                        ToastMode::Update { .. } => WM_TOAST_UPD_SKIP,
                    };
                    let _ = PostMessageW(st.owner, msg_id, WPARAM(0), LPARAM(0));
                }
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ToastState;
            if !ptr.is_null() {
                let st = &*ptr;
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                FillRect(hdc, &rc, st.br_bg);

                // Левая цветная акцентная полоска
                let strip = RECT {
                    left: 0,
                    top: 0,
                    right: 4,
                    bottom: rc.bottom,
                };
                match st.mode {
                    ToastMode::Critical { .. } => FillRect(hdc, &strip, st.br_accent_red),
                    ToastMode::Update { .. } => FillRect(hdc, &strip, st.br_accent_blue),
                };

                SetBkMode(hdc, TRANSPARENT);
                let s = tr(st.lang);

                let (title, line1, line2, left_lbl, right_lbl) = match &st.mode {
                    ToastMode::Critical {
                        is_test,
                        station_name,
                        soc,
                        remaining_sec,
                        action,
                    } => {
                        let title = if *is_test {
                            s.toast_test_title.to_string()
                        } else {
                            s.toast_crit_title.to_string()
                        };
                        let act_txt = match action {
                            CriticalAction::Sleep => s.toast_crit_sub_sleep,
                            CriticalAction::Hibernate => s.toast_crit_sub_hibernate,
                            CriticalAction::Shutdown => s.toast_crit_sub_shutdown,
                            CriticalAction::None => s.toast_crit_sub_none,
                        };
                        let l1 = format!("{} — {}%", station_name, soc);
                        let l2 = format!("{} {}{}", act_txt, remaining_sec, s.toast_sec_suffix);
                        (title, l1, l2, s.btn_now, s.btn_cancel)
                    }
                    ToastMode::Update { version, .. } => (
                        s.toast_upd_title.to_string(),
                        format!("{} v{}", s.toast_upd_body, version),
                        "EcoFlow Controller".to_string(),
                        s.btn_github,
                        s.btn_skip,
                    ),
                };

                // Title
                SelectObject(hdc, st.font_title);
                SetTextColor(hdc, TEXT_PRI);
                let mut r_title = RECT {
                    left: 14,
                    top: 10,
                    right: TOAST_W - 14,
                    bottom: 30,
                };
                let mut wt = to_wide(&title);
                let nt = wt.len().saturating_sub(1);
                DrawTextW(hdc, &mut wt[..nt], &mut r_title, DT_LEFT | DT_SINGLELINE);

                // Line 1
                SelectObject(hdc, st.font_body);
                SetTextColor(hdc, TEXT_PRI);
                let mut r_l1 = RECT {
                    left: 14,
                    top: 32,
                    right: TOAST_W - 14,
                    bottom: 52,
                };
                let mut w1 = to_wide(&line1);
                let n1 = w1.len().saturating_sub(1);
                DrawTextW(hdc, &mut w1[..n1], &mut r_l1, DT_LEFT | DT_SINGLELINE);

                // Line 2
                SetTextColor(hdc, TEXT_MUT);
                let mut r_l2 = RECT {
                    left: 14,
                    top: 52,
                    right: TOAST_W - 14,
                    bottom: 72,
                };
                let mut w2 = to_wide(&line2);
                let n2 = w2.len().saturating_sub(1);
                DrawTextW(hdc, &mut w2[..n2], &mut r_l2, DT_LEFT | DT_SINGLELINE);

                // Buttons
                let (mut b1, mut b2) = btn_rects();
                SelectObject(hdc, st.font_btn);
                SetTextColor(hdc, TEXT_PRI);

                FillRect(
                    hdc,
                    &b1,
                    if st.hovered_btn == 1 {
                        st.br_btn_hover
                    } else {
                        st.br_btn
                    },
                );
                FrameRect(hdc, &b1, st.br_border);
                let mut wb1 = to_wide(left_lbl);
                let nb1 = wb1.len().saturating_sub(1);
                DrawTextW(
                    hdc,
                    &mut wb1[..nb1],
                    &mut b1,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );

                FillRect(
                    hdc,
                    &b2,
                    if st.hovered_btn == 2 {
                        st.br_btn_hover
                    } else {
                        st.br_btn
                    },
                );
                FrameRect(hdc, &b2, st.br_border);
                let mut wb2 = to_wide(right_lbl);
                let nb2 = wb2.len().saturating_sub(1);
                DrawTextW(
                    hdc,
                    &mut wb2[..nb2],
                    &mut b2,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );

                FrameRect(hdc, &rc, st.br_border);
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_DESTROY => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ToastState;
            if !ptr.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(ptr));
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
