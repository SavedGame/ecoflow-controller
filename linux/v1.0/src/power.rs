//! Системная интеграция Linux:
//! - Single-instance lock (`flock`) в $XDG_RUNTIME_DIR/ecoflow_controller_v1.lock
//! - Автозапуск ~/.config/autostart/ecoflow-controller.desktop с приоритетом $APPIMAGE
//! - Управление питанием через D-Bus `org.freedesktop.login1` (Suspend / Hibernate с CanHibernate / PowerOff)
//! - Подписка на сигнал `PrepareForSleep` (сон / пробуждение)
//! - Открытие лога и URL через `xdg-open`

use crate::config::CriticalAction;
use crate::log;
use std::fs::{self, File, OpenOptions};
use std::os::unix::io::AsRawFd;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use zbus::Connection;

/// Держит эксклюзивную блокировку файла (`flock`) на время жизни процесса.
pub struct InstanceLock {
    _file: File,
}

impl InstanceLock {
    pub fn acquire() -> Option<Self> {
        let dir = std::env::var("XDG_RUNTIME_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/tmp"));
        let path = dir.join("ecoflow_controller_v1.lock");
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(&path)
            .ok()?;
        let ret = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if ret != 0 {
            return None;
        }
        Some(Self { _file: file })
    }
}

fn autostart_desktop_path() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.trim().is_empty() {
            return PathBuf::from(xdg)
                .join("autostart")
                .join("ecoflow-controller.desktop");
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home)
        .join(".config")
        .join("autostart")
        .join("ecoflow-controller.desktop")
}

/// Возвращает стабильный путь для Exec=: приоритет $APPIMAGE (никогда не /tmp/.mount_*).
pub fn resolve_exec_path() -> String {
    if let Ok(appimage) = std::env::var("APPIMAGE") {
        let trimmed = appimage.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "ecoflow_controller_v1".into())
}

/// Формирует строку `Exec=` для `.desktop` автозапуска с флагом `--autostart`.
fn format_autostart_exec(exec: &str) -> String {
    format!("Exec=\"{}\" --autostart", exec.replace('"', "\\\""))
}

pub fn set_autostart(enable: bool) -> Result<(), String> {
    let path = autostart_desktop_path();
    if enable {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create autostart dir: {}", e))?;
        }
        let exec = resolve_exec_path();
        let exec_line = format_autostart_exec(&exec);
        let content = format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=EcoFlow Controller\n\
             Comment=Lightweight EcoFlow Passive BLE Monitor\n\
             {}\n\
             Icon=ecoflow-controller\n\
             Terminal=false\n\
             Categories=Utility;System;\n\
             X-GNOME-Autostart-enabled=true\n",
            exec_line
        );
        fs::write(&path, content).map_err(|e| format!("write desktop: {}", e))?;
        log::info(&format!("Autostart enabled: {}", exec_line));
    } else if path.exists() {
        let _ = fs::remove_file(&path);
        log::info("Autostart disabled");
    }
    Ok(())
}

pub fn is_autostart_enabled() -> bool {
    autostart_desktop_path().exists()
}

/// Если `.desktop` автозапуска уже существует, проверяет `Exec=` и при расхождении
/// (например, пользователь перенёс AppImage/бинарник в другую папку или старый формат без `--autostart`) обновляет путь.
pub fn refresh_autostart_exec_if_needed() {
    let path = autostart_desktop_path();
    if !path.exists() {
        return;
    }
    let expected = format_autostart_exec(&resolve_exec_path());
    let needs_update = match fs::read_to_string(&path) {
        Ok(content) => !content.lines().any(|l| l.trim() == expected),
        Err(_) => true,
    };
    if needs_update {
        if let Err(e) = set_autostart(true) {
            log::warn(&format!("Autostart path refresh failed: {}", e));
        }
    }
}

/// Надёжно открывает URL или файл через системный `xdg-open` (с фоллбэком на `gio open`).
/// Очищает переменные окружения AppImage и ждёт завершения лаунчера (`.status()`),
/// чтобы AppImage не размонтировался раньше запуска браузера.
pub fn open_with_xdg(target: &str) {
    let run_cmd = |prog: &str, args: &[&str]| {
        Command::new(prog)
            .args(args)
            .env_remove("LD_LIBRARY_PATH")
            .env_remove("APPIMAGE")
            .env_remove("APPDIR")
            .env_remove("OWD")
            .status()
    };

    match run_cmd("xdg-open", &[target]) {
        Ok(status) if status.success() => {
            log::info(&format!("open_with_xdg: xdg-open '{}' -> {}", target, status));
            return;
        }
        Ok(status) => {
            log::warn(&format!(
                "open_with_xdg: xdg-open '{}' exited with {}, trying 'gio open'",
                target, status
            ));
        }
        Err(e) => {
            log::warn(&format!(
                "open_with_xdg: xdg-open '{}' failed ({}), trying 'gio open'",
                target, e
            ));
        }
    }

    match run_cmd("gio", &["open", target]) {
        Ok(status) if status.success() => {
            log::info(&format!("open_with_xdg: gio open '{}' -> {}", target, status));
        }
        Ok(status) => {
            log::warn(&format!(
                "open_with_xdg: gio open '{}' exited with {}",
                target, status
            ));
        }
        Err(e) => {
            log::warn(&format!("open_with_xdg: gio open '{}' failed: {}", target, e));
        }
    }
}

// ============================================================================
// systemd-logind D-Bus (`org.freedesktop.login1`)
// ============================================================================

#[zbus::proxy(
    interface = "org.freedesktop.login1.Manager",
    default_service = "org.freedesktop.login1",
    default_path = "/org/freedesktop/login1"
)]
trait Login1Manager {
    fn can_hibernate(&self) -> zbus::Result<String>;
    fn suspend(&self, interactive: bool) -> zbus::Result<()>;
    fn hibernate(&self, interactive: bool) -> zbus::Result<()>;
    fn power_off(&self, interactive: bool) -> zbus::Result<()>;

    #[zbus(signal)]
    fn prepare_for_sleep(&self, start: bool) -> zbus::Result<()>;
}

pub async fn can_hibernate() -> bool {
    let Ok(conn) = Connection::system().await else {
        return false;
    };
    let Ok(proxy) = Login1ManagerProxy::new(&conn).await else {
        return false;
    };
    match proxy.can_hibernate().await {
        Ok(res) => res == "yes",
        Err(_) => false,
    }
}

pub async fn execute_critical_action(action: CriticalAction) {
    if action == CriticalAction::NotifyOnly {
        log::info("Power: NotifyOnly selected, no system power action executed");
        return;
    }
    let Ok(conn) = Connection::system().await else {
        log::err("Power: failed to connect to system D-Bus");
        return;
    };
    let Ok(proxy) = Login1ManagerProxy::new(&conn).await else {
        log::err("Power: failed to create logind proxy");
        return;
    };

    match action {
        CriticalAction::NotifyOnly => {}
        CriticalAction::Suspend => {
            log::info("Power: logind Suspend(false)");
            if let Err(e) = proxy.suspend(false).await {
                log::err(&format!("Power: Suspend failed: {}", e));
            }
        }
        CriticalAction::Hibernate => {
            let allowed = proxy
                .can_hibernate()
                .await
                .map(|v| v == "yes")
                .unwrap_or(false);
            if allowed {
                log::info("Power: logind Hibernate(false)");
                if let Err(e) = proxy.hibernate(false).await {
                    log::err(&format!("Power: Hibernate failed: {}", e));
                }
            } else {
                log::warn("Power: Hibernate unavailable (CanHibernate != yes), falling back to Suspend");
                if let Err(e) = proxy.suspend(false).await {
                    log::err(&format!("Power: Suspend fallback failed: {}", e));
                }
            }
        }
        CriticalAction::PowerOff => {
            log::info("Power: logind PowerOff(false)");
            if let Err(e) = proxy.power_off(false).await {
                log::err(&format!("Power: PowerOff failed: {}", e));
            }
        }
    }
}

/// Подписывается на `org.freedesktop.login1.Manager.PrepareForSleep`
/// с переподключением при гонке автозапуска.
/// При `start == false` (система проснулась после сна/гибернации) вызывает `on_wake()`.
pub async fn run_sleep_monitor(
    stop: Arc<AtomicBool>,
    mut on_wake: impl FnMut() + Send + 'static,
) {
    use zbus::export::ordered_stream::OrderedStreamExt;

    while !stop.load(Ordering::Relaxed) {
        let Ok(conn) = Connection::system().await else {
            log::warn("Sleep monitor: system D-Bus unavailable, retrying in 5s");
            tokio::time::sleep(Duration::from_secs(5)).await;
            continue;
        };
        let Ok(proxy) = Login1ManagerProxy::new(&conn).await else {
            tokio::time::sleep(Duration::from_secs(5)).await;
            continue;
        };
        let Ok(mut stream) = proxy.receive_prepare_for_sleep().await else {
            tokio::time::sleep(Duration::from_secs(5)).await;
            continue;
        };

        while !stop.load(Ordering::Relaxed) {
            let Some(sig) = stream.next().await else {
                break;
            };
            if let Ok(args) = sig.args() {
                if !args.start {
                    log::info("logind: PrepareForSleep(false) — system resumed");
                    on_wake();
                } else {
                    log::info("logind: PrepareForSleep(true) — entering sleep");
                }
            }
        }
        if !stop.load(Ordering::Relaxed) {
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autostart_exec_includes_flag() {
        assert_eq!(
            format_autostart_exec("/home/user/EcoFlow_Controller_v1.0_x86_64.AppImage"),
            "Exec=\"/home/user/EcoFlow_Controller_v1.0_x86_64.AppImage\" --autostart"
        );
    }
}
