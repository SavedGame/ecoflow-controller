//! Нативный Win32 UI для EcoFlow Controller v1.0.

pub mod scanner;
pub mod settings;
pub mod theme;
pub mod toast;
pub mod tray;
pub mod widget;

use windows::Win32::UI::WindowsAndMessaging::WM_APP;

pub const WM_TRAY: u32 = WM_APP + 1;
pub const WM_BLE_WAKE: u32 = WM_APP + 2;
pub const WM_UPDATE_AVAIL: u32 = WM_APP + 3;
pub const WM_WIDGET_MOVED: u32 = WM_APP + 4;
pub const WM_TOAST_NOW: u32 = WM_APP + 5;
pub const WM_TOAST_CANCEL: u32 = WM_APP + 6;
pub const WM_TOAST_UPD_OPEN: u32 = WM_APP + 7;
pub const WM_TOAST_UPD_SKIP: u32 = WM_APP + 8;
pub const WM_SETTINGS_CHANGED: u32 = WM_APP + 9;
pub const WM_TEST_ALERT: u32 = WM_APP + 10;
pub const WM_OPEN_LOG: u32 = WM_APP + 11;
pub const WM_SETTINGS_CLOSED: u32 = WM_APP + 12;
pub const WM_WIDGET_RCLICK: u32 = WM_APP + 13;
