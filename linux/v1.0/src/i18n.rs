//! Встроенная локализация (Українська / English) с автоопределением по LANG / LC_ALL.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Uk,
    En,
}

impl Lang {
    pub fn detect_system() -> Self {
        for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
            if let Ok(val) = std::env::var(var) {
                let low = val.trim().to_ascii_lowercase();
                if !low.is_empty() && low != "c" && low != "posix" {
                    if low.starts_with("uk") {
                        return Lang::Uk;
                    }
                    return Lang::En;
                }
            }
        }
        Lang::En
    }

    pub fn code(self) -> &'static str {
        match self {
            Lang::Uk => "uk",
            Lang::En => "en",
        }
    }

    pub fn from_code(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "uk" | "ua" => Some(Lang::Uk),
            "en" => Some(Lang::En),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Strs {
    pub app_title: &'static str,
    // Статус BLE
    pub ble_ok: &'static str,
    pub ble_searching: &'static str,
    pub bt_disabled: &'static str,
    pub bt_not_found: &'static str,
    // Главное меню трея
    pub menu_add_station: &'static str,
    pub menu_scan_refresh: &'static str,
    pub menu_scan_empty: &'static str,
    pub menu_grey_other: &'static str,
    pub menu_grey_confirm: &'static str,
    pub menu_passive_unavail: &'static str,
    pub menu_my_stations: &'static str,
    pub menu_no_stations: &'static str,
    pub menu_make_primary: &'static str,
    pub menu_remove: &'static str,
    pub menu_critical: &'static str,
    pub menu_ups_none: &'static str,
    pub menu_threshold: &'static str,
    pub menu_timer: &'static str,
    pub menu_action: &'static str,
    pub act_suspend: &'static str,
    pub act_hibernate: &'static str,
    pub act_hibernate_disabled: &'static str,
    pub act_poweroff: &'static str,
    pub act_notify_only: &'static str,
    pub menu_test_alert: &'static str,
    pub menu_settings: &'static str,
    pub menu_autostart: &'static str,
    pub menu_dump_raw_ble: &'static str,
    pub menu_logging: &'static str,
    pub menu_language: &'static str,
    pub menu_open_log: &'static str,
    pub menu_quit: &'static str,
    // Уведомления
    pub notif_crit_title: &'static str,
    pub notif_test_title: &'static str,
    pub notif_sub_suspend: &'static str,
    pub notif_sub_hibernate: &'static str,
    pub notif_sub_poweroff: &'static str,
    pub notif_sub_notify_only: &'static str,
    pub notif_sec_suffix: &'static str,
    pub notif_cancel: &'static str,
    pub notif_no_tray_body: &'static str,
    pub notif_no_tray_open_github: &'static str,
    pub notif_no_tray_closed_body: &'static str,
}

pub const UK: Strs = Strs {
    app_title: "EcoFlow Controller",
    ble_ok: "BLE • OK",
    ble_searching: "BLE • Пошук...",
    bt_disabled: "BT вимкнено",
    bt_not_found: "BT відсутній",
    menu_add_station: "Додати станцію (BLE)",
    menu_scan_refresh: "Оновити / Сканувати (30с)",
    menu_scan_empty: "Станції поруч не знайдено",
    menu_grey_other: "⚪ Інші з батареєю (примусово)",
    menu_grey_confirm: "⚠️ Не є станцією — підтвердити додавання",
    menu_passive_unavail: "пасивний % недоступний",
    menu_my_stations: "Мої станції",
    menu_no_stations: "Станцій ще немає",
    menu_make_primary: "★ Зробити основною (ДБЖ)",
    menu_remove: "✕ Видалити",
    menu_critical: "Критичний заряд (ДБЖ)",
    menu_ups_none: "Не вибрано (тільки моніторинг)",
    menu_threshold: "Поріг (%)",
    menu_timer: "Таймер (сек)",
    menu_action: "Дія",
    act_suspend: "Сон (Suspend)",
    act_hibernate: "Гібернація (Hibernate)",
    act_hibernate_disabled: "Гібернація (вимкнено в системі)",
    act_poweroff: "Вимкнення (PowerOff)",
    act_notify_only: "Тільки сповіщення",
    menu_test_alert: "Тест сповіщення",
    menu_settings: "Налаштування",
    menu_autostart: "Автозапуск",
    menu_dump_raw_ble: "Запис raw BLE-дампу",
    menu_logging: "Вести лог",
    menu_language: "Мова",
    menu_open_log: "Відкрити лог",
    menu_quit: "Вихід",
    notif_crit_title: "Критичний заряд ДБЖ",
    notif_test_title: "Тест сповіщення",
    notif_sub_suspend: "Сон через",
    notif_sub_hibernate: "Гібернація через",
    notif_sub_poweroff: "Вимкнення ПК через",
    notif_sub_notify_only: "Тільки сповіщення •",
    notif_sec_suffix: "с",
    notif_cancel: "Скасувати",
    notif_no_tray_body: "Системний трей недоступний (у стоковому GNOME його вимкнено розробниками). Встановіть розширення AppIndicator — інструкція на GitHub.",
    notif_no_tray_open_github: "Інструкція (GitHub)",
    notif_no_tray_closed_body: "Системний трей недоступний — його вимкнено розробниками. Програму закрито.",
};

pub const EN: Strs = Strs {
    app_title: "EcoFlow Controller",
    ble_ok: "BLE • OK",
    ble_searching: "BLE • Searching...",
    bt_disabled: "BT disabled",
    bt_not_found: "BT not found",
    menu_add_station: "Add station (BLE)",
    menu_scan_refresh: "Refresh / Scan (30s)",
    menu_scan_empty: "No nearby stations found",
    menu_grey_other: "⚪ Other with battery (force add)",
    menu_grey_confirm: "⚠️ Not a power station — confirm add",
    menu_passive_unavail: "passive % unavailable",
    menu_my_stations: "My stations",
    menu_no_stations: "No stations added",
    menu_make_primary: "★ Make primary (UPS)",
    menu_remove: "✕ Remove",
    menu_critical: "Critical battery (UPS)",
    menu_ups_none: "None (monitoring only)",
    menu_threshold: "Threshold (%)",
    menu_timer: "Timer (sec)",
    menu_action: "Action",
    act_suspend: "Suspend",
    act_hibernate: "Hibernate",
    act_hibernate_disabled: "Hibernate (disabled on system)",
    act_poweroff: "PowerOff",
    act_notify_only: "Notify only",
    menu_test_alert: "Test alert",
    menu_settings: "Settings",
    menu_autostart: "Autostart",
    menu_dump_raw_ble: "Log raw BLE dump",
    menu_logging: "Enable logging",
    menu_language: "Language",
    menu_open_log: "Open log",
    menu_quit: "Quit",
    notif_crit_title: "Critical UPS battery",
    notif_test_title: "Test alert",
    notif_sub_suspend: "Suspend in",
    notif_sub_hibernate: "Hibernate in",
    notif_sub_poweroff: "Power off in",
    notif_sub_notify_only: "Notify only •",
    notif_sec_suffix: "s",
    notif_cancel: "Cancel",
    notif_no_tray_body: "System tray is unavailable (disabled by default in stock GNOME). Install the AppIndicator extension — see instructions on GitHub.",
    notif_no_tray_open_github: "Instructions (GitHub)",
    notif_no_tray_closed_body: "System tray is unavailable — disabled by developers. Application closed.",
};

pub fn tr(lang: Lang) -> &'static Strs {
    match lang {
        Lang::Uk => &UK,
        Lang::En => &EN,
    }
}
