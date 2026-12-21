# EcoFlow Controller

A simple, lightweight desktop app that shows your EcoFlow power station's battery level on screen and safely puts your PC to sleep or shuts it down before the battery runs out.

**[Download Latest Version](https://github.com/SavedGame/ecoflow-controller/releases/latest)**

## What it does

- **Battery always in sight:** Shows the current charge percentage right on your desktop or in the system tray (supports multiple stations at once).
- **Protects your PC during blackouts:** Automatically puts your computer to sleep, hibernate, or shuts it down when the battery drops to your chosen level — with a countdown warning so you can cancel anytime.
- **Lightweight and quiet:** Runs in the background, takes up almost no resources, and doesn't get in the way.
- **Languages:** English and Ukrainian.

Downloads and details for each version are available on the [Releases](https://github.com/SavedGame/ecoflow-controller/releases) page.

---

## Українською

Проста та легка програма для ПК, яка показує рівень заряду вашої станції EcoFlow на екрані та безпечно переводить комп'ютер у сон або вимикає його перед тим, як батарея розрядиться.

- **Заряд завжди перед очима:** показує відсоток заряду на робочому столі або в системному треї (можна стежити за кількома станціями одразу).
- **Захист ПК під час блекаутів:** автоматично переводить комп'ютер у сон, гібернацію чи вимикає його, коли заряд падає до заданого порогу — з попередженням і можливістю скасувати.
- **Легка та непомітна:** тихо працює у фоні, майже не навантажує систему та не заважає роботі.
- **Мови:** українська та англійська.

Файли для завантаження та опис кожної версії знаходяться у розділі [Releases](https://github.com/SavedGame/ecoflow-controller/releases).

---

## Linux (v1.0.0)

Standalone **x86_64 AppImage** (tray-only, no floating widget, no built-in auto-updater) built in a compatibility container for broad Linux distribution support (Wayland & X11). Works 100% offline over standard D-Bus interfaces (`BlueZ`, `StatusNotifierItem`, `org.freedesktop.Notifications`, `systemd-logind` — no `sudo` required).

**Quick start:**
```bash
chmod +x EcoFlow_Controller_v1.0_x86_64.AppImage
./EcoFlow_Controller_v1.0_x86_64.AppImage
```
- **GNOME:** requires the AppIndicator / KStatusNotifierItem Shell extension to display tray icons.
- **No `libfuse2`:** run `./EcoFlow_Controller_v1.0_x86_64.AppImage --appimage-extract && ./squashfs-root/AppRun`.
- **Note:** Linux v1.0.0 is provided **as-is** (no further active updates planned beyond the v1.0.0 baseline).

### Linux (Українською)

Автономний **x86_64 AppImage** (керування через системний трей, без плаваючого віджета та без автооновлення), зібраний у контейнері для максимальної сумісності бібліотек між дистрибутивами Linux (Wayland і X11). Працює повністю офлайн через стандартний D-Bus (`BlueZ`, `StatusNotifierItem`, `org.freedesktop.Notifications`, `systemd-logind` — права `sudo` не потрібні).

- **GNOME:** для відображення іконок у треї потрібне розширення AppIndicator / KStatusNotifierItem.
- **Без `libfuse2`:** запустіть `./EcoFlow_Controller_v1.0_x86_64.AppImage --appimage-extract && ./squashfs-root/AppRun`.
- **Примітка:** версія Linux v1.0.0 постачається **«як є»** (as-is).

## License

[GPL-3.0](LICENSE)
