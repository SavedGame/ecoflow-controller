//! Тихая проверка обновлений через нативный WinHTTP (HEAD без редиректов на GitHub Releases).
//! Парсит заголовок Location (.../releases/tag/vX.Y.Z), сравнивает semver с 1.0.0.
//! Без автоскачивания: при новой версии уведомляет UI-поток для показа тоста.

use crate::log;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_DISABLE_REDIRECTS, WINHTTP_FLAG_SECURE,
    WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_QUERY_LOCATION,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const GITHUB_HOST: &str = "github.com";
// Путь к релизу на GitHub (при необходимости меняется перед публикацией)
const GITHUB_RELEASES_PATH: &str = "/SavedGame/ecoflow-controller/releases/latest";

#[derive(Debug, Clone)]
pub struct UpdateInfo {
    pub version: String,
    pub url: String,
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn parse_semver(s: &str) -> Option<(u32, u32, u32)> {
    let clean = s.trim().trim_start_matches(['v', 'V']);
    let clean = clean.split(['-', '+']).next().unwrap_or(clean);
    let mut parts = clean.split('.');
    let maj = parts.next()?.parse::<u32>().ok()?;
    let min = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    let pat = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    Some((maj, min, pat))
}

pub fn is_newer_version(remote: &str, current: &str) -> bool {
    match (parse_semver(remote), parse_semver(current)) {
        (Some(r), Some(c)) => r > c,
        _ => false,
    }
}

pub fn parse_tag_from_location(location: &str) -> Option<String> {
    let marker = "/releases/tag/";
    let idx = location.find(marker)?;
    let tail = &location[idx + marker.len()..];
    let tag = tail.split(['?', '#', '/']).next()?.trim();
    let ver = tag.trim_start_matches(['v', 'V']);
    if parse_semver(ver).is_some() {
        Some(ver.to_string())
    } else {
        None
    }
}

/// Выполняет HEAD-запрос к GitHub Releases без авторедиректа и возвращает UpdateInfo, если версия новее.
pub fn check_github_latest() -> Option<UpdateInfo> {
    unsafe {
        let ua = to_wide("EcoFlowController/1.0");
        let h_session = WinHttpOpen(
            PCWSTR(ua.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if h_session.is_null() {
            return None;
        }
        let _ = WinHttpSetTimeouts(h_session, 5000, 5000, 5000, 5000);

        let host = to_wide(GITHUB_HOST);
        let h_connect = WinHttpConnect(h_session, PCWSTR(host.as_ptr()), 443, 0);
        if h_connect.is_null() {
            let _ = WinHttpCloseHandle(h_session);
            return None;
        }

        let verb = to_wide("HEAD");
        let path = to_wide(GITHUB_RELEASES_PATH);
        let h_req = WinHttpOpenRequest(
            h_connect,
            PCWSTR(verb.as_ptr()),
            PCWSTR(path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if h_req.is_null() {
            let _ = WinHttpCloseHandle(h_connect);
            let _ = WinHttpCloseHandle(h_session);
            return None;
        }

        // Отключаем автоматические редиректы, чтобы прочитать заголовок Location у 302
        let disable_flag: u32 = WINHTTP_DISABLE_REDIRECTS;
        let _ = WinHttpSetOption(
            Some(h_req),
            WINHTTP_OPTION_DISABLE_FEATURE,
            Some(&disable_flag.to_ne_bytes()),
        );

        let mut result = None;
        if WinHttpSendRequest(h_req, None, None, 0, 0, 0).is_ok()
            && WinHttpReceiveResponse(h_req, std::ptr::null_mut()).is_ok()
        {
            let mut buf = [0u16; 512];
            let mut buf_len = (buf.len() * 2) as u32;
            if WinHttpQueryHeaders(
                h_req,
                WINHTTP_QUERY_LOCATION,
                PCWSTR::null(),
                Some(buf.as_mut_ptr() as *mut _),
                &mut buf_len,
                std::ptr::null_mut(),
            )
            .is_ok()
            {
                let wchar_count = (buf_len as usize) / 2;
                let location = String::from_utf16_lossy(&buf[..wchar_count.min(buf.len())]);
                let location = location.trim().to_string();
                if let Some(ver) = parse_tag_from_location(&location) {
                    if is_newer_version(&ver, CURRENT_VERSION) {
                        result = Some(UpdateInfo {
                            version: ver,
                            url: location,
                        });
                    }
                }
            }
        }

        let _ = WinHttpCloseHandle(h_req);
        let _ = WinHttpCloseHandle(h_connect);
        let _ = WinHttpCloseHandle(h_session);
        result
    }
}

/// Запускает фоновый поток проверки обновлений: через 20 сек после старта и далее каждые 24 часа.
pub fn spawn_updater(
    main_hwnd: isize,
    wm_update: u32,
    enabled: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
    pending_update: Arc<Mutex<Option<UpdateInfo>>>,
) {
    std::thread::spawn(move || {
        // Ждём 20 сек после запуска (с проверкой stop_flag)
        for _ in 0..20 {
            if stop_flag.load(Ordering::Relaxed) {
                return;
            }
            std::thread::sleep(Duration::from_secs(1));
        }

        loop {
            if stop_flag.load(Ordering::Relaxed) {
                return;
            }
            if enabled.load(Ordering::Relaxed) {
                if let Some(info) = check_github_latest() {
                    log::info(&format!(
                        "Updater: new version {} found ({})",
                        info.version, info.url
                    ));
                    if let Ok(mut guard) = pending_update.lock() {
                        *guard = Some(info);
                    }
                    unsafe {
                        let _ = PostMessageW(
                            HWND(main_hwnd as *mut _),
                            wm_update,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            }
            // Спим 24 часа порциями по 5 сек для чистого выхода
            for _ in 0..(24 * 60 * 12) {
                if stop_flag.load(Ordering::Relaxed) {
                    return;
                }
                std::thread::sleep(Duration::from_secs(5));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_location_and_compare() {
        let loc = "https://github.com/divercant/ecoflow-controller/releases/tag/v1.0.2";
        let ver = parse_tag_from_location(loc).expect("should parse tag");
        assert_eq!(ver, "1.0.2");
        assert!(is_newer_version("1.0.2", "1.0.0"));
        assert!(is_newer_version("1.1.0", "1.0.9"));
        assert!(!is_newer_version("1.0.0", "1.0.0"));
        assert!(!is_newer_version("0.9.9", "1.0.0"));
    }
}
