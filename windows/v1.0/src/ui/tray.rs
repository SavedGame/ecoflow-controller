//! Системный трей: одна плоская иконка #121212 с белой «E»,
//! ЛКМ — переключение виджета, ПКМ — минимальное меню, восстановление при TaskbarCreated.

use crate::engine::BleStatus;
use crate::i18n::{tr, Lang};
use crate::ui::theme::{create_app_icon, to_wide};
use crate::ui::WM_TRAY;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos, SetForegroundWindow,
    TrackPopupMenu, HICON, MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RIGHTBUTTON,
};

pub const ID_MENU_STATUS: usize = 1000;
pub const ID_MENU_WIDGET: usize = 1001;
pub const ID_MENU_SETTINGS: usize = 1002;
pub const ID_MENU_EXIT: usize = 1003;

const TRAY_UID: u32 = 1;

pub struct TrayIcon {
    hwnd: HWND,
    icon: HICON,
    added: bool,
}

impl TrayIcon {
    pub fn new(hwnd: HWND) -> Self {
        let icon = create_app_icon();
        Self {
            hwnd,
            icon,
            added: false,
        }
    }

    pub fn icon(&self) -> HICON {
        self.icon
    }

    fn build_nid(&self, tooltip: &str) -> NOTIFYICONDATAW {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_UID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            hIcon: self.icon,
            ..Default::default()
        };
        let wide = to_wide(tooltip);
        let len = wide.len().min(nid.szTip.len());
        nid.szTip[..len].copy_from_slice(&wide[..len]);
        if len == nid.szTip.len() {
            nid.szTip[len - 1] = 0;
        }
        nid
    }

    pub fn add(&mut self, tooltip: &str) {
        let nid = self.build_nid(tooltip);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        }
        self.added = true;
    }

    /// Переустанавливает иконку трея после перезапуска explorer.exe (TaskbarCreated).
    pub fn readd(&mut self, tooltip: &str) {
        self.add(tooltip);
    }

    pub fn update_tooltip(&self, tooltip: &str) {
        if !self.added {
            return;
        }
        let nid = self.build_nid(tooltip);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    pub fn remove(&mut self) {
        if !self.added {
            return;
        }
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_UID,
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        }
        self.added = false;
    }

    pub fn show_context_menu(
        &self,
        lang: Lang,
        ble_status: BleStatus,
        widget_visible: bool,
    ) {
        let s = tr(lang);
        let status_text = match ble_status {
            BleStatus::Ok => s.tray_ble_ok,
            BleStatus::Searching => s.tray_ble_searching,
            BleStatus::BtDisabled => s.tray_bt_disabled,
            BleStatus::BtNotFound => s.tray_bt_not_found,
        };

        unsafe {
            let Ok(hmenu) = CreatePopupMenu() else {
                return;
            };

            let w_status = to_wide(status_text);
            let _ = AppendMenuW(
                hmenu,
                MF_STRING | MF_GRAYED,
                ID_MENU_STATUS,
                PCWSTR(w_status.as_ptr()),
            );
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());

            let w_widget = to_wide(s.tray_show_widget);
            let chk = if widget_visible {
                MF_CHECKED
            } else {
                MF_UNCHECKED
            };
            let _ = AppendMenuW(
                hmenu,
                MF_STRING | chk,
                ID_MENU_WIDGET,
                PCWSTR(w_widget.as_ptr()),
            );

            let w_settings = to_wide(s.tray_settings);
            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                ID_MENU_SETTINGS,
                PCWSTR(w_settings.as_ptr()),
            );

            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());

            let w_exit = to_wide(s.tray_exit);
            let _ = AppendMenuW(hmenu, MF_STRING, ID_MENU_EXIT, PCWSTR(w_exit.as_ptr()));

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(self.hwnd);
            let _menu_guard = crate::ui::widget::PopupMenuGuard::enter();
            let _ = TrackPopupMenu(
                hmenu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                None,
            );
            drop(_menu_guard);
            let _ = DestroyMenu(hmenu);
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        self.remove();
        if !self.icon.0.is_null() {
            unsafe {
                let _ = DestroyIcon(self.icon);
            }
        }
    }
}
