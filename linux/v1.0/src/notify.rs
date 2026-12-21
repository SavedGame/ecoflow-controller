//! Нативные desktop-уведомления через D-Bus `org.freedesktop.Notifications`.
//! Единое постоянное session D-Bus соединение для `Notify()`, `CloseNotification()`
//! и подписки на сигналы `ActionInvoked` / `NotificationClosed` — критично для GNOME Shell,
//! который доставляет сигналы unicast'ом только тому unique bus name, который вызвал `Notify()`.

use crate::log;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use zbus::export::ordered_stream::OrderedStreamExt;
use zbus::zvariant::Value;
use zbus::Connection;

pub const LINUX_HELP_URL: &str = "https://github.com/SavedGame/ecoflow-controller#linux";

#[derive(Debug, Clone)]
pub enum NotifEvent {
    ActionInvoked { id: u32, action_key: String },
    Closed { id: u32, reason: u32 },
}

enum NotifCmd {
    SendCritical {
        title: String,
        body: String,
        cancel_label: String,
        replaces_id: u32,
        reply: oneshot::Sender<Option<u32>>,
    },
    SendNoTrayWarning {
        title: String,
        body: String,
        open_github_label: String,
        reply: oneshot::Sender<Option<u32>>,
    },
    ReplaceNoTrayClosed {
        replaces_id: u32,
        title: String,
        body: String,
        reply: oneshot::Sender<Option<u32>>,
    },
    Close {
        id: u32,
    },
}

/// Клиент уведомлений, направляющий все вызовы в единый D-Bus актор.
#[derive(Clone)]
pub struct NotifClient {
    cmd_tx: mpsc::UnboundedSender<NotifCmd>,
}

impl NotifClient {
    pub fn spawn(
        stop: Arc<AtomicBool>,
        ev_tx: mpsc::UnboundedSender<NotifEvent>,
    ) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        tokio::spawn(run_notification_service(stop, cmd_rx, ev_tx));
        Self { cmd_tx }
    }

    pub async fn send_critical_alert(
        &self,
        title: &str,
        body: &str,
        cancel_label: &str,
        replaces_id: u32,
    ) -> Option<u32> {
        let (tx, rx) = oneshot::channel();
        let _ = self.cmd_tx.send(NotifCmd::SendCritical {
            title: title.to_string(),
            body: body.to_string(),
            cancel_label: cancel_label.to_string(),
            replaces_id,
            reply: tx,
        });
        tokio::time::timeout(Duration::from_secs(5), rx)
            .await
            .ok()
            .and_then(|r| r.ok())
            .flatten()
    }

    pub async fn send_no_tray_warning(
        &self,
        title: &str,
        body: &str,
        open_github_label: &str,
    ) -> Option<u32> {
        let (tx, rx) = oneshot::channel();
        let _ = self.cmd_tx.send(NotifCmd::SendNoTrayWarning {
            title: title.to_string(),
            body: body.to_string(),
            open_github_label: open_github_label.to_string(),
            reply: tx,
        });
        tokio::time::timeout(Duration::from_secs(5), rx)
            .await
            .ok()
            .and_then(|r| r.ok())
            .flatten()
    }

    pub async fn replace_no_tray_closed(
        &self,
        replaces_id: u32,
        title: &str,
        body: &str,
    ) -> Option<u32> {
        let (tx, rx) = oneshot::channel();
        let _ = self.cmd_tx.send(NotifCmd::ReplaceNoTrayClosed {
            replaces_id,
            title: title.to_string(),
            body: body.to_string(),
            reply: tx,
        });
        tokio::time::timeout(Duration::from_secs(5), rx)
            .await
            .ok()
            .and_then(|r| r.ok())
            .flatten()
    }

    pub fn close_notification(&self, id: u32) {
        if id == 0 {
            return;
        }
        let _ = self.cmd_tx.send(NotifCmd::Close { id });
    }
}

#[zbus::proxy(
    interface = "org.freedesktop.Notifications",
    default_service = "org.freedesktop.Notifications",
    default_path = "/org/freedesktop/Notifications"
)]
trait DesktopNotifications {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app_name: &str,
        replaces_id: u32,
        app_icon: &str,
        summary: &str,
        body: &str,
        actions: &[&str],
        hints: HashMap<&str, Value<'_>>,
        expire_timeout: i32,
    ) -> zbus::Result<u32>;

    fn close_notification(&self, id: u32) -> zbus::Result<()>;

    #[zbus(signal)]
    fn action_invoked(&self, id: u32, action_key: String) -> zbus::Result<()>;

    #[zbus(signal)]
    fn notification_closed(&self, id: u32, reason: u32) -> zbus::Result<()>;
}

async fn handle_cmd(proxy: &DesktopNotificationsProxy<'_>, cmd: NotifCmd) {
    match cmd {
        NotifCmd::SendCritical {
            title,
            body,
            cancel_label,
            replaces_id,
            reply,
        } => {
            let mut hints: HashMap<&str, Value<'_>> = HashMap::new();
            hints.insert("urgency", Value::U8(2)); // Critical
            let actions = ["cancel", cancel_label.as_str()];
            let res = match proxy
                .notify(
                    "EcoFlow Controller",
                    replaces_id,
                    "battery-caution",
                    &title,
                    &body,
                    &actions,
                    hints,
                    0,
                )
                .await
            {
                Ok(id) => Some(id),
                Err(e) => {
                    log::warn(&format!("Notify critical failed: {}", e));
                    None
                }
            };
            let _ = reply.send(res);
        }
        NotifCmd::SendNoTrayWarning {
            title,
            body,
            open_github_label,
            reply,
        } => {
            let mut hints: HashMap<&str, Value<'_>> = HashMap::new();
            hints.insert("urgency", Value::U8(2)); // Critical
            let actions = ["open_github", open_github_label.as_str()];
            let res = match proxy
                .notify(
                    "EcoFlow Controller",
                    0,
                    "dialog-warning",
                    &title,
                    &body,
                    &actions,
                    hints,
                    0,
                )
                .await
            {
                Ok(id) => {
                    log::info(&format!(
                        "Notify: sent no-tray warning id={} (action='open_github')",
                        id
                    ));
                    Some(id)
                }
                Err(e) => {
                    log::warn(&format!("Notify no-tray warning failed: {}", e));
                    None
                }
            };
            let _ = reply.send(res);
        }
        NotifCmd::ReplaceNoTrayClosed {
            replaces_id,
            title,
            body,
            reply,
        } => {
            let mut hints: HashMap<&str, Value<'_>> = HashMap::new();
            hints.insert("urgency", Value::U8(1)); // Normal
            let actions: [&str; 0] = [];
            let res = match proxy
                .notify(
                    "EcoFlow Controller",
                    replaces_id,
                    "dialog-warning",
                    &title,
                    &body,
                    &actions,
                    hints,
                    -1,
                )
                .await
            {
                Ok(id) => {
                    log::info(&format!(
                        "Notify: replaced no-tray warning id={} (no actions, urgency=1)",
                        id
                    ));
                    Some(id)
                }
                Err(e) => {
                    log::warn(&format!(
                        "Notify replace no-tray warning id={} failed: {}",
                        replaces_id, e
                    ));
                    None
                }
            };
            let _ = reply.send(res);
        }
        NotifCmd::Close { id } => {
            if let Err(e) = proxy.close_notification(id).await {
                log::warn(&format!("Notify close id={} failed: {}", id, e));
            }
        }
    }
}

/// Единый фоновый сервис уведомлений: держит ОДНО session D-Bus соединение
/// для `Notify()`, `CloseNotification()`, `ActionInvoked` и `NotificationClosed`.
async fn run_notification_service(
    stop: Arc<AtomicBool>,
    mut cmd_rx: mpsc::UnboundedReceiver<NotifCmd>,
    ev_tx: mpsc::UnboundedSender<NotifEvent>,
) {
    while !stop.load(Ordering::Relaxed) {
        let Ok(conn) = Connection::session().await else {
            log::warn("Notify service: session D-Bus unavailable, retrying in 5s");
            tokio::time::sleep(Duration::from_secs(5)).await;
            continue;
        };
        let Ok(proxy) = DesktopNotificationsProxy::new(&conn).await else {
            tokio::time::sleep(Duration::from_secs(5)).await;
            continue;
        };
        let Ok(mut act_stream) = proxy.receive_action_invoked().await else {
            tokio::time::sleep(Duration::from_secs(5)).await;
            continue;
        };
        let Ok(mut close_stream) = proxy.receive_notification_closed().await else {
            tokio::time::sleep(Duration::from_secs(5)).await;
            continue;
        };

        log::info(&format!(
            "Notify service connected on session D-Bus ({})",
            conn.unique_name()
                .map(|n| n.as_str())
                .unwrap_or("unknown")
        ));

        while !stop.load(Ordering::Relaxed) {
            tokio::select! {
                cmd = cmd_rx.recv() => {
                    let Some(cmd) = cmd else { return; };
                    handle_cmd(&proxy, cmd).await;
                }
                sig = act_stream.next() => {
                    let Some(sig) = sig else { break; };
                    if let Ok(args) = sig.args() {
                        log::info(&format!(
                            "Notify: ActionInvoked id={} action_key='{}'",
                            args.id, args.action_key
                        ));
                        let _ = ev_tx.send(NotifEvent::ActionInvoked {
                            id: args.id,
                            action_key: args.action_key,
                        });
                    }
                }
                sig = close_stream.next() => {
                    let Some(sig) = sig else { break; };
                    if let Ok(args) = sig.args() {
                        log::info(&format!(
                            "Notify: NotificationClosed id={} reason={}",
                            args.id, args.reason
                        ));
                        let _ = ev_tx.send(NotifEvent::Closed {
                            id: args.id,
                            reason: args.reason,
                        });
                    }
                }
            }
        }
        if !stop.load(Ordering::Relaxed) {
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    }
}
