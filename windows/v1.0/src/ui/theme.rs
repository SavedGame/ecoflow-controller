//! Тёмная палитра, DWM-скругления Win11, шрифт Segoe UI ClearType
//! и генерация единой плоской иконки #121212 с белой буквой «E».

use std::sync::OnceLock;
use windows::core::{PCSTR, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::Graphics::Dwm::{
    DwmGetColorizationColor, DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, CreateFontW, CreateSolidBrush, DeleteObject, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
    DEFAULT_PITCH, DIB_RGB_COLORS, FF_SWISS, FW_NORMAL, FW_SEMIBOLD, HBRUSH, HFONT,
    OUT_DEFAULT_PRECIS,
};
use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, HICON, ICONINFO};

pub const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}

pub const BG_MAIN: COLORREF = rgb(0x16, 0x18, 0x1D);
pub const BG_CARD: COLORREF = rgb(0x1E, 0x21, 0x28);
pub const BG_UPS: COLORREF = rgb(0x25, 0x2B, 0x36);
pub const BG_GRIP: COLORREF = rgb(0x22, 0x26, 0x2E);
pub const BG_BTN: COLORREF = rgb(0x2C, 0x31, 0x3D);
pub const BG_BTN_HOVER: COLORREF = rgb(0x3A, 0x41, 0x52);
pub const BORDER: COLORREF = rgb(0x34, 0x3A, 0x46);
pub const TEXT_PRI: COLORREF = rgb(0xE8, 0xEC, 0xF2);
pub const TEXT_MUT: COLORREF = rgb(0x8E, 0x96, 0xA6);
pub const ACCENT_GREEN: COLORREF = rgb(0x38, 0xC8, 0x82);
pub const ACCENT_YELLOW: COLORREF = rgb(0xF5, 0xC8, 0x41);
pub const ACCENT_RED: COLORREF = rgb(0xE0, 0x55, 0x55);
pub const ACCENT_BLUE: COLORREF = rgb(0x4B, 0x9B, 0xFF);

pub fn soc_color(soc: u8) -> COLORREF {
    if soc >= 50 {
        ACCENT_GREEN
    } else if soc >= 20 {
        ACCENT_YELLOW
    } else {
        ACCENT_RED
    }
}

/// Читает текущий цветовой акцент Windows через DWM (`DwmGetColorizationColor`).
pub fn windows_accent_color() -> Option<COLORREF> {
    unsafe {
        let mut argb: u32 = 0;
        let mut opaque = windows::Win32::Foundation::BOOL(0);
        if DwmGetColorizationColor(&mut argb, &mut opaque).is_ok() {
            let r = ((argb >> 16) & 0xFF) as u8;
            let g = ((argb >> 8) & 0xFF) as u8;
            let b = (argb & 0xFF) as u8;
            return Some(rgb(r, g, b));
        }
    }
    None
}

/// Возвращает локальное время `HH:MM` через Win32 `GetLocalTime`.
pub fn local_clock_hhmm() -> String {
    let st = unsafe { GetLocalTime() };
    format!("{:02}:{:02}", st.wHour, st.wMinute)
}

pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

type SetWindowThemeFn = unsafe extern "system" fn(HWND, PCWSTR, PCWSTR) -> i32;
static SET_WINDOW_THEME: OnceLock<Option<SetWindowThemeFn>> = OnceLock::new();

/// Включает принудительный тёмный режим Win32/uxtheme (работает даже при светлой теме Windows):
/// - `uxtheme.dll` ordinal 135: `SetPreferredAppMode(2)` (`ForceDark`)
/// - `uxtheme.dll` ordinal 136: `FlushMenuThemes()`
/// Вызывать один раз при старте приложения до создания окон.
pub fn init_dark_mode() {
    SET_WINDOW_THEME.get_or_init(|| unsafe {
        let dll = to_wide("uxtheme.dll");
        let Ok(hmod) = LoadLibraryW(PCWSTR(dll.as_ptr())) else {
            return None;
        };
        if let Some(p) = GetProcAddress(hmod, PCSTR(135usize as *const u8)) {
            let set_preferred: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(p);
            let _ = set_preferred(2); // ForceDark
        }
        if let Some(p) = GetProcAddress(hmod, PCSTR(136usize as *const u8)) {
            let flush_menus: unsafe extern "system" fn() = std::mem::transmute(p);
            flush_menus();
        }
        GetProcAddress(hmod, PCSTR(b"SetWindowTheme\0".as_ptr()))
            .map(|p| std::mem::transmute::<_, SetWindowThemeFn>(p))
    });
}

/// Безопасный динамический вызов `uxtheme!SetWindowTheme`.
pub fn set_window_theme(hwnd: HWND, sub_app: &str, sub_id: Option<&str>) {
    if hwnd.0.is_null() {
        return;
    }
    init_dark_mode();
    if let Some(Some(f)) = SET_WINDOW_THEME.get() {
        let app_w = to_wide(sub_app);
        let id_w = sub_id.map(to_wide);
        let id_ptr = id_w
            .as_ref()
            .map(|v| PCWSTR(v.as_ptr()))
            .unwrap_or(PCWSTR::null());
        unsafe {
            let _ = f(hwnd, PCWSTR(app_w.as_ptr()), id_ptr);
        }
    }
}

/// Применяет корректную тёмную тему Win32 к контролу вне зависимости от темы Windows:
/// - `BS_GROUPBOX`, `BS_CHECKBOX`, `BS_AUTOCHECKBOX` -> `("", "")`, чтобы uxtheme не закрашивал текст чёрным поверх `WM_CTLCOLORSTATIC`;
/// - `BUTTON` (обычные), `EDIT`, `LISTBOX`, `SysListView32`, `msctls_trackbar32` -> `"DarkMode_Explorer"`;
/// - `COMBOBOX` -> `"DarkMode_CFD"`.
pub fn apply_control_dark_theme(hwnd: HWND, class: &str, style_bits: u32) {
    if hwnd.0.is_null() {
        return;
    }
    if class.eq_ignore_ascii_case("BUTTON") {
        let btn_type = style_bits & 0x0F;
        if btn_type == 0x0B {
            // BS_OWNERDRAW — рисуем сами
            return;
        }
        if matches!(btn_type, 2 | 3 | 5 | 6 | 7) {
            // BS_CHECKBOX / BS_AUTOCHECKBOX / BS_3STATE / BS_AUTO3STATE / BS_GROUPBOX
            set_window_theme(hwnd, "", Some(""));
        } else {
            set_window_theme(hwnd, "DarkMode_Explorer", None);
        }
    } else if class.eq_ignore_ascii_case("COMBOBOX") {
        set_window_theme(hwnd, "DarkMode_CFD", None);
    } else if class.eq_ignore_ascii_case("EDIT")
        || class.eq_ignore_ascii_case("LISTBOX")
        || class.eq_ignore_ascii_case("SysListView32")
        || class.eq_ignore_ascii_case("msctls_trackbar32")
    {
        set_window_theme(hwnd, "DarkMode_Explorer", None);
    }
}

pub fn apply_dark_dwm(hwnd: HWND, round_corners: bool) {
    unsafe {
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const _ as *const _,
            std::mem::size_of::<i32>() as u32,
        );
        if round_corners {
            let pref = DWMWCP_ROUND.0;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &pref as *const _ as *const _,
                std::mem::size_of::<i32>() as u32,
            );
        }
    }
}

pub fn create_segoe_font(height_px: i32, bold: bool) -> HFONT {
    let face = to_wide("Segoe UI");
    let weight = if bold { FW_SEMIBOLD.0 } else { FW_NORMAL.0 } as i32;
    unsafe {
        CreateFontW(
            -height_px,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            CLEARTYPE_QUALITY.0 as u32,
            (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
            PCWSTR(face.as_ptr()),
        )
    }
}

pub fn create_brush(c: COLORREF) -> HBRUSH {
    unsafe { CreateSolidBrush(c) }
}

/// Единая плоская квадратная 32x32 иконка (#121212) с чёткой белой буквой «E».
pub fn create_app_icon() -> HICON {
    const W: i32 = 32;
    const H: i32 = 32;
    unsafe {
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: W,
            biHeight: -H,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };
        let mut bits_ptr: *mut core::ffi::c_void = std::ptr::null_mut();
        let Ok(hbm_color) = CreateDIBSection(None, &bi, DIB_RGB_COLORS, &mut bits_ptr, None, 0)
        else {
            return HICON::default();
        };
        if !bits_ptr.is_null() {
            let pixels =
                std::slice::from_raw_parts_mut(bits_ptr as *mut [u8; 4], (W * H) as usize);
            let bg = [0x12u8, 0x12, 0x12, 255];
            let white = [255u8, 255, 255, 255];
            pixels.fill(bg);
            let mut fill = |x0: usize, y0: usize, x1: usize, y1: usize| {
                for y in y0..y1 {
                    for x in x0..x1 {
                        pixels[y * (W as usize) + x] = white;
                    }
                }
            };
            fill(8, 5, 13, 27);
            fill(8, 5, 24, 10);
            fill(8, 14, 21, 18);
            fill(8, 22, 24, 27);
        }
        let mask_bytes = vec![0u8; ((W * H) / 8) as usize];
        let hbm_mask = CreateBitmap(W, H, 1, 1, Some(mask_bytes.as_ptr() as *const _));
        let ii = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let icon = CreateIconIndirect(&ii).unwrap_or_default();
        let _ = DeleteObject(hbm_color);
        let _ = DeleteObject(hbm_mask);
        icon
    }
}
