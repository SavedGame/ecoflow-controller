//! Тёмная палитра, DWM-скругления Win11, шрифт Segoe UI ClearType
//! и генерация единой плоской иконки #121212 с белой буквой «E».

use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::Graphics::Dwm::{
    DwmGetColorizationColor, DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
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
