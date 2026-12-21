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

## Linux

### English

Lightweight portable `.AppImage` build for Linux (`GLIBC 2.35+`: Ubuntu 22.04+, Debian 12+, Fedora).

This is a **tray-only** utility with no separate window — all controls and settings are accessed via **right-click on the tray icon**. Requires system Bluetooth (`BlueZ`).

**How to run:**
1. **Via file manager:** Right-click the `.AppImage` file → **Properties** → enable **Executable as Program** (checkbox or toggle, depending on your desktop environment). Then launch it via **Right-click → Run as a Program** (or double-click, if your file manager supports it).
2. **Or via terminal:**
```bash
chmod +x EcoFlow_Controller_v1.0_x86_64.AppImage
./EcoFlow_Controller_v1.0_x86_64.AppImage
```

**Troubleshooting (No tray icon on stock GNOME):**
Stock GNOME disables the system tray by default. To restore it:
1. Install the **[AppIndicator and KStatusNotifierItem Support](https://extensions.gnome.org/extension/615/appindicator-support/)** extension via **Extension Manager** or `extensions.gnome.org`.
2. Or use the classic package method:
   - **Fedora:** `sudo dnf install gnome-shell-extension-appindicator`
   - **Ubuntu / Debian:** `sudo apt install gnome-shell-extension-appindicator`
   - Enable it: `gnome-extensions enable appindicatorsupport@rgcjonas.gmail.com`
3. **Log out and log back in** (or reboot) for the tray to appear.

**Status:** Provided **as is**. No further feature updates are planned for the Linux version.

---

### Українська

Легка портативна збірка `.AppImage` для Linux (`GLIBC 2.35+`: Ubuntu 22.04+, Debian 12+, Fedora).

Програма працює **лише через системний трей** без окремого вікна — усе керування та налаштування доступні через **правий клік по іконці в треї**. Потрібен системний Bluetooth (`BlueZ`).

**Запуск:**
1. **Через файловий менеджер:** Натисніть ПКМ по файлу `.AppImage` → **Властивості** → увімкніть **«Виконуваний як програму»** (галочка або перемикач, залежно від середовища). Після цього запустіть файл через **ПКМ → Запустити як програму** (або подвійним кліком, якщо ваш файловий менеджер це підтримує).
2. **Або через термінал:**
```bash
chmod +x EcoFlow_Controller_v1.0_x86_64.AppImage
./EcoFlow_Controller_v1.0_x86_64.AppImage
```

**Вирішення проблем (немає іконки у стоковому GNOME):**
У стоковому GNOME системний трей вимкнено за замовчуванням. Щоб його повернути:
1. Встановіть розширення **[AppIndicator and KStatusNotifierItem Support](https://extensions.gnome.org/extension/615/appindicator-support/)** через **Extension Manager** або `extensions.gnome.org`.
2. Або старим способом через пакетний менеджер:
   - **Fedora:** `sudo dnf install gnome-shell-extension-appindicator`
   - **Ubuntu / Debian:** `sudo apt install gnome-shell-extension-appindicator`
   - Увімкніть: `gnome-extensions enable appindicatorsupport@rgcjonas.gmail.com`
3. **Вийдіть із сесії та зайдіть знову (Logout → Login)** або перезавантажте комп'ютер — після цього трей запрацює.

**Статус:** Надається **«як є» (as is)**. Подальші оновлення функціоналу для Linux-версії не плануються.

---

### Download / Завантажити

[EcoFlow_Controller_v1.0_x86_64.AppImage (v1.0.0)](https://github.com/SavedGame/ecoflow-controller/releases/download/v1.0.0/EcoFlow_Controller_v1.0_x86_64.AppImage)


## License

[GPL-3.0](LICENSE)
