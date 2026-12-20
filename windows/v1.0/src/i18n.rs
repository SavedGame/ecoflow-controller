//! Встроенная локализация (Українська / English) с автоопределением языка Windows.

use windows::Win32::Globalization::GetUserDefaultUILanguage;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Uk,
    En,
}

impl Lang {
    pub fn detect_system() -> Self {
        let lang_id = unsafe { GetUserDefaultUILanguage() };
        // 0x0422 = Ukrainian (Ukraine); primary lang id 0x22 = LANG_UKRAINIAN
        if lang_id == 0x0422 || (lang_id & 0x03FF) == 0x0022 {
            Lang::Uk
        } else {
            Lang::En
        }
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
    // Tray
    pub tray_ble_ok: &'static str,
    pub tray_ble_searching: &'static str,
    pub tray_bt_not_found: &'static str,
    pub tray_bt_disabled: &'static str,
    pub tray_show_widget: &'static str,
    pub tray_settings: &'static str,
    pub tray_exit: &'static str,
    // Widget
    pub widget_no_stations: &'static str,
    // Settings
    pub settings_title: &'static str,
    pub grp_stations: &'static str,
    pub btn_scan_ble: &'static str,
    pub lbl_ups_station: &'static str,
    pub ups_none: &'static str,
    pub no_stations_hint: &'static str,
    pub grp_critical: &'static str,
    pub lbl_threshold: &'static str,
    pub lbl_timer_sec: &'static str,
    pub lbl_action: &'static str,
    pub act_none: &'static str,
    pub act_sleep: &'static str,
    pub act_hibernate: &'static str,
    pub act_hibernate_disabled: &'static str,
    pub act_shutdown: &'static str,
    pub btn_test_alert: &'static str,
    pub grp_general: &'static str,
    pub chk_autostart: &'static str,
    pub chk_updates: &'static str,
    pub lbl_language: &'static str,
    pub lbl_opacity: &'static str,
    pub chk_show_clock: &'static str,
    pub chk_clock_accent: &'static str,
    pub chk_logging: &'static str,
    pub btn_log: &'static str,
    // Scanner dialog
    pub scan_title: &'static str,
    pub scan_scanning: &'static str,
    pub scan_bt_disabled: &'static str,
    pub scan_bt_not_found: &'static str,
    pub btn_refresh: &'static str,
    pub btn_add_selected: &'static str,
    pub btn_close: &'static str,
    pub scan_live_hint: &'static str,
    pub scan_passive_unavail: &'static str,
    pub scan_force_add: &'static str,
    pub scan_grey_warn_title: &'static str,
    pub scan_grey_warn_body: &'static str,
    pub scan_added_tag: &'static str,
    // Critical / Test Toast
    pub toast_crit_title: &'static str,
    pub toast_test_title: &'static str,
    pub toast_crit_sub_sleep: &'static str,
    pub toast_crit_sub_hibernate: &'static str,
    pub toast_crit_sub_shutdown: &'static str,
    pub toast_crit_sub_none: &'static str,
    pub toast_sec_suffix: &'static str,
    pub btn_now: &'static str,
    pub btn_cancel: &'static str,
    // Update Toast
    pub toast_upd_title: &'static str,
    pub toast_upd_body: &'static str,
    pub btn_github: &'static str,
    pub btn_skip: &'static str,
}

pub const UK: Strs = Strs {
    app_title: "EcoFlow Controller",
    tray_ble_ok: "BLE • OK",
    tray_ble_searching: "BLE • Пошук...",
    tray_bt_not_found: "BT відсутній",
    tray_bt_disabled: "BT вимкнено",
    tray_show_widget: "Показати віджет",
    tray_settings: "Налаштування",
    tray_exit: "Вихід",
    widget_no_stations: "Немає станцій",
    settings_title: "EcoFlow Controller — Налаштування",
    grp_stations: "Мої пристрої (Bluetooth)",
    btn_scan_ble: "Знайти станції",
    lbl_ups_station: "Станція (ДБЖ):",
    ups_none: "Не вибрано (тільки моніторинг)",
    no_stations_hint: "Натисніть «Знайти станції» для пошуку по Bluetooth",
    grp_critical: "Критичний заряд",
    lbl_threshold: "Поріг (%):",
    lbl_timer_sec: "Таймер (сек):",
    lbl_action: "Дія:",
    act_none: "Нічого не робити",
    act_sleep: "Сон",
    act_hibernate: "Гібернація",
    act_hibernate_disabled: "Гібернація (вимкнено в Windows)",
    act_shutdown: "Вимкнення ПК",
    btn_test_alert: "Тест сповіщення",
    grp_general: "Загальні",
    chk_autostart: "Автозапуск з Windows",
    chk_updates: "Перевіряти оновлення",
    lbl_language: "Мова:",
    lbl_opacity: "Прозорість:",
    chk_show_clock: "Показувати годинник (жовтим)",
    chk_clock_accent: "Колір годинника = акцент Windows",
    chk_logging: "Вести лог",
    btn_log: "Лог",
    scan_title: "Пошук станцій EcoFlow (BLE)",
    scan_scanning: "Сканування Bluetooth...",
    scan_bt_disabled: "Bluetooth вимкнено. Увімкніть Bluetooth у Windows і натисніть «Оновити».",
    scan_bt_not_found: "Bluetooth-адаптер не знайдено.",
    btn_refresh: "Оновити",
    btn_add_selected: "Додати",
    btn_close: "Закрити",
    scan_live_hint: "Зелені: EcoFlow • Жовті: кандидати • Сірі: ПКМ для додавання",
    scan_passive_unavail: "пасивний % недоступний",
    scan_force_add: "Додати примусово",
    scan_grey_warn_title: "Попередження",
    scan_grey_warn_body: "Пристрій не розпізнано як зарядну станцію. Коректна робота не гарантується. Додати?",
    scan_added_tag: "додано",
    toast_crit_title: "Критичний заряд",
    toast_test_title: "Тест сповіщення",
    toast_crit_sub_sleep: "Сон через",
    toast_crit_sub_hibernate: "Гібернація через",
    toast_crit_sub_shutdown: "Вимкнення ПК через",
    toast_crit_sub_none: "Дію не вибрано •",
    toast_sec_suffix: "с",
    btn_now: "Зараз",
    btn_cancel: "Скасувати",
    toast_upd_title: "Доступне оновлення",
    toast_upd_body: "Нова версія на GitHub:",
    btn_github: "GitHub",
    btn_skip: "Пропустити",
};

pub const EN: Strs = Strs {
    app_title: "EcoFlow Controller",
    tray_ble_ok: "BLE • OK",
    tray_ble_searching: "BLE • Searching...",
    tray_bt_not_found: "BT not found",
    tray_bt_disabled: "BT disabled",
    tray_show_widget: "Show widget",
    tray_settings: "Settings",
    tray_exit: "Exit",
    widget_no_stations: "No stations",
    settings_title: "EcoFlow Controller — Settings",
    grp_stations: "My devices (Bluetooth)",
    btn_scan_ble: "Scan BLE",
    lbl_ups_station: "Control station:",
    ups_none: "None (monitoring only)",
    no_stations_hint: "Click \"Scan BLE\" to discover nearby EcoFlow stations",
    grp_critical: "Critical battery",
    lbl_threshold: "Threshold (%):",
    lbl_timer_sec: "Timer (sec):",
    lbl_action: "Action:",
    act_none: "Do nothing",
    act_sleep: "Sleep",
    act_hibernate: "Hibernate",
    act_hibernate_disabled: "Hibernate (disabled in Windows)",
    act_shutdown: "Shut down PC",
    btn_test_alert: "Test alert",
    grp_general: "General",
    chk_autostart: "Start with Windows",
    chk_updates: "Check for updates",
    lbl_language: "Language:",
    lbl_opacity: "Opacity:",
    chk_show_clock: "Show clock (yellow)",
    chk_clock_accent: "Clock uses Windows accent color",
    chk_logging: "Enable logging",
    btn_log: "Log",
    scan_title: "Scan EcoFlow Stations (BLE)",
    scan_scanning: "Scanning Bluetooth...",
    scan_bt_disabled: "Bluetooth is disabled. Enable it in Windows and click Refresh.",
    scan_bt_not_found: "Bluetooth adapter not found.",
    btn_refresh: "Refresh",
    btn_add_selected: "Add",
    btn_close: "Close",
    scan_live_hint: "Green: EcoFlow • Yellow: candidates • Grey: right-click to add",
    scan_passive_unavail: "passive % unavailable",
    scan_force_add: "Force add",
    scan_grey_warn_title: "Warning",
    scan_grey_warn_body: "Device is not recognized as a power station. Proper operation is not guaranteed. Add?",
    scan_added_tag: "added",
    toast_crit_title: "Critical battery",
    toast_test_title: "Test alert",
    toast_crit_sub_sleep: "Sleep in",
    toast_crit_sub_hibernate: "Hibernate in",
    toast_crit_sub_shutdown: "Shut down in",
    toast_crit_sub_none: "No action selected •",
    toast_sec_suffix: "s",
    btn_now: "Now",
    btn_cancel: "Cancel",
    toast_upd_title: "Update available",
    toast_upd_body: "New version on GitHub:",
    btn_github: "GitHub",
    btn_skip: "Skip",
};

pub fn tr(lang: Lang) -> &'static Strs {
    match lang {
        Lang::Uk => &UK,
        Lang::En => &EN,
    }
}
