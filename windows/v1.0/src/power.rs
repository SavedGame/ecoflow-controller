//! Действия питания Windows (Сон, Гібернація с проверкой IsPwrHibernateAllowed, Вимкнення),
//! автозапуск через HKCU\...\Run без UAC и открытие URL/файлов через ShellExecuteW.

use crate::config::CriticalAction;
use crate::log;
use std::path::Path;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, LUID};
use windows::Win32::Security::{
    AdjustTokenPrivileges, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED,
    SE_SHUTDOWN_NAME, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows::Win32::System::Power::{IsPwrHibernateAllowed, SetSuspendState};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ,
};
use windows::Win32::System::Shutdown::{
    ExitWindowsEx, EWX_FORCEIFHUNG, EWX_SHUTDOWN, SHTDN_REASON_MAJOR_APPLICATION,
    SHTDN_REASON_MINOR_POWER_SUPPLY,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE_NAME: &str = "EcoFlowControllerV1";

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn is_hibernate_allowed() -> bool {
    unsafe { IsPwrHibernateAllowed().as_bool() }
}

pub fn execute_critical_action(action: CriticalAction) -> bool {
    match action {
        CriticalAction::None => false,
        CriticalAction::Sleep => {
            log::info("Power: executing Sleep");
            let ok = unsafe { SetSuspendState(false, false, false) };
            log::info(&format!("Power: SetSuspendState(Sleep) -> {:?}", ok));
            ok.as_bool()
        }
        CriticalAction::Hibernate => {
            if is_hibernate_allowed() {
                log::info("Power: executing Hibernate");
                let ok = unsafe { SetSuspendState(true, false, false) };
                log::info(&format!("Power: SetSuspendState(Hibernate) -> {:?}", ok));
                ok.as_bool()
            } else {
                log::warn("Power: Hibernate disabled in Windows, falling back to Sleep");
                let ok = unsafe { SetSuspendState(false, false, false) };
                log::info(&format!(
                    "Power: SetSuspendState(Sleep fallback) -> {:?}",
                    ok
                ));
                ok.as_bool()
            }
        }
        CriticalAction::Shutdown => {
            log::info("Power: executing Shutdown");
            unsafe {
                let mut token = HANDLE::default();
                if OpenProcessToken(
                    GetCurrentProcess(),
                    TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
                    &mut token,
                )
                .is_ok()
                {
                    let mut luid = LUID::default();
                    if LookupPrivilegeValueW(None, SE_SHUTDOWN_NAME, &mut luid).is_ok() {
                        let tp = TOKEN_PRIVILEGES {
                            PrivilegeCount: 1,
                            Privileges: [LUID_AND_ATTRIBUTES {
                                Luid: luid,
                                Attributes: SE_PRIVILEGE_ENABLED,
                            }],
                        };
                        let _ = AdjustTokenPrivileges(token, false, Some(&tp), 0, None, None);
                    }
                    let _ = CloseHandle(token);
                }
                let res = ExitWindowsEx(
                    EWX_SHUTDOWN | EWX_FORCEIFHUNG,
                    SHTDN_REASON_MAJOR_APPLICATION | SHTDN_REASON_MINOR_POWER_SUPPLY,
                );
                log::info(&format!("Power: ExitWindowsEx -> {:?}", res));
                res.is_ok()
            }
        }
    }
}

pub fn set_autostart_hkcu(enable: bool) -> Result<(), String> {
    let subkey = to_wide(RUN_SUBKEY);
    let val_name = to_wide(RUN_VALUE_NAME);
    unsafe {
        let mut hkey = HKEY::default();
        let err = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        );
        if err.is_err() {
            return Err(format!("RegOpenKeyExW failed: {:?}", err));
        }
        let result = if enable {
            let exe = std::env::current_exe().map_err(|e| format!("current_exe: {}", e))?;
            let quoted = format!("\"{}\"", exe.to_string_lossy());
            let wide_val = to_wide(&quoted);
            let bytes =
                std::slice::from_raw_parts(wide_val.as_ptr() as *const u8, wide_val.len() * 2);
            let r = RegSetValueExW(hkey, PCWSTR(val_name.as_ptr()), 0, REG_SZ, Some(bytes));
            if r.is_ok() {
                Ok(())
            } else {
                Err(format!("RegSetValueExW failed: {:?}", r))
            }
        } else {
            let _ = RegDeleteValueW(hkey, PCWSTR(val_name.as_ptr()));
            Ok(())
        };
        let _ = RegCloseKey(hkey);
        result
    }
}

pub fn is_autostart_hkcu() -> bool {
    let subkey = to_wide(RUN_SUBKEY);
    let val_name = to_wide(RUN_VALUE_NAME);
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_QUERY_VALUE,
            &mut hkey,
        )
        .is_err()
        {
            return false;
        }
        let exists = RegQueryValueExW(hkey, PCWSTR(val_name.as_ptr()), None, None, None, None).is_ok();
        let _ = RegCloseKey(hkey);
        exists
    }
}

pub fn open_url(url: &str) {
    let verb = to_wide("open");
    let target = to_wide(url);
    unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(target.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}

pub fn open_file(path: &Path) {
    let verb = to_wide("open");
    let target = to_wide(&path.to_string_lossy());
    unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(target.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}
