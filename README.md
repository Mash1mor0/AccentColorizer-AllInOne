# AccentColorizer (Rust) - All-In-One

> High-performance, portable Windows accent colorizer with a single Windows executable. Patches classic Win32 UI themes in-memory and updates Windows 11 File Explorer SVG resources as the accent changes.

---

> [!WARNING]
> ### ⚠️ System Compatibility & Disclaimer
> This software has been developed, tuned, and tested **exclusively on the author's specific Windows 11 build**. 
> 
> **There is NO guarantee** that it will launch properly, look correct, or function stably on other Windows 11 builds (such as Insider Preview builds, Enterprise LTSC, or custom-stripped editions) or on **Windows 10**. 
> 
> Use this utility at your own risk and discretion.

---

## 🌟 Features & Architecture

* **Pure In-Memory Win32 Theming**:
  * Dynamically modifies visual style bitmaps in `uxtheme.dll` memory cache and system color tables (`SetSysColors`).
  * Seamlessly colorizes classic context menus, popup menus, buttons, edit boxes, trackbars, tabs, and common dialog controls.
  * Classic progress bar colorization is enabled by default.
  * Before writing Win32 styles, the worker saves system colors and original bitmap pixels (including selection borders and transparency) in a protected volatile registry key under `HKLM\SOFTWARE\AccentColorizer-Win32-v1`. Each logon has a separate undo journal. An independent protected non-volatile Win32 default profile is retained for each Windows build and application theme mode; the first original bitmap is never overwritten by a subsequent recoloring. One-shot apply and background mode use the same default and undo data.
  * Restore in the same Windows logon. Recovery reopens theme resources by class, part, state, property and dimensions. It skips pixels and colors changed independently and defers Win32 recovery during high contrast. Capture a new default profile before any Win32 modification (a clean restart is necessary after older versions). The shared `assets/Win32Defaults.bin` contains verified reference colors and separate original raster profiles for light and dark application modes. It is embedded in the executable; compatible bitmap IDs, dimensions and pixels are checked against the locally read originals. Different resources are backed up locally before editing. A verified capture for the current machine can also seed its protected profile from the settings folder (`win32-default-<build>.<UBR>-<light|dark>.bin`). Explicit Restore reopens known resource IDs, restores captured BGRA pixels and default colors, and retains the persistent reference; background Stop restores its session journal. Unknown resources or missing dimensions are not fabricated. The snapshot cannot reconstruct changes made before the first backup, including edits by older versions.

* **Windows 11 File Explorer SVG Icons (NTFS Junction Architecture)**:
  * Uses non-destructive NTFS Directory Junctions (`mklink /J`) pointing from Windows system folders to a local directory next to the executable.
  * Original SVG resources remain in `SystemApps`. New installations save the owner and DACL before granting temporary access to the two affected directories.
  * This still changes how Explorer resolves its SVG resource directories. SFC and DISM compatibility is not guaranteed across builds. Explorer SVG recoloring is off by default. Use **Restore original** to undo an existing SVG patch.
  * Zero code injection into `explorer.exe`, zero API hooking, zero third-party DLL dependencies.

* **8px Continuous Rounded Selection Plates**:
  * Replaces legacy sharp selection rectangles on the Desktop and in File Explorer with modern, continuous 8px rounded corners.
  * Hand-tuned opacity and border balance matching Windows 11:
    * **State 2 (Hover / Hot)**: 30% fill opacity with a continuous 1px border.
    * **State 3 (Selected)**: 45% fill opacity borderless.
    * **State 6 (Hot Selected)**: 70% fill opacity borderless.
    * **State 5 (Unfocused Selection)**: 20% fill opacity borderless.

* **Real-Time Dynamic Synchronization**:
  * Runs as a background process that waits for Windows events.
  * Intercepts Windows messages (`WM_SETTINGCHANGE`, `WM_DWMCOLORIZATIONCOLORCHANGED`, `WM_THEMECHANGED`, `WM_WTSSESSION_CHANGE`) with a built-in debounce timer to immediately re-colorize UI whenever you change your Windows accent color or switch between Light and Dark mode.

* **Single Self-Contained Portable Binary**:
  * Compiled with `#![windows_subsystem = "windows"]` for completely silent execution (no flashing console windows or lingering `conhost.exe`).
  * Single `.exe` with a Slint interface; no browser, WebView, or separate UI runtime. A hardware Vulkan driver is required.
  * Automatically requests Administrator privileges only when needed.

---

## 📸 Gallery

### File Explorer SVG Icons (Light & Dark Themes)
![File Explorer Icons Light](screenshots/1.png)
![File Explorer Icons Dark](screenshots/2.png)
![File Explorer Tabs & Navigation](screenshots/5.png)
![File Explorer Toolbar](screenshots/6.png)

### UI Selection Plates & Context Menus
![Context Menus & Selections](screenshots/3.png)
![Win32 Menus & Controls](screenshots/4.png)
![Desktop Item Selection](screenshots/7.png)
![Explorer Item Selection](screenshots/8.png)

---

## Quick Start

Double-click `AccentColorizer.exe`. This opens the settings window without making system changes or requesting administrator rights. The emergency command `AccentColorizer.exe --recover` works without launching Slint. The Russian interface groups these controls:

| Control | What it does |
| --- | --- |
| System color / Custom color | Follow the Windows accent or enter a fixed `#RRGGBB` color with a preview. |
| Recoloring switches | Control classic menus and controls, progress bars, File Explorer selection, desktop selection, and Windows 11 Explorer SVG icons separately. |
| Restart Explorer | Force a restart of the current desktop shell only after manual SVG changes. Close active file operations first. Background mode never restarts Explorer. |
| **Сохранить настройки** | Save your local profile without changing active colors or the startup task. |
| **Применить** / **Восстановить исходное** | Apply the selected options once or restore the original resources. Stop background mode first. |
| Background controls | Start or stop following Windows theme and accent changes. |
| Autostart controls | Register, update, or remove the Windows Task Scheduler task. To change an existing task's options, use the enable/update button again. |

Operations that affect the system request administrator privileges separately. Closing the settings window does not stop background mode. The autostart task starts background mode after sign-in with a 30-second delay and can run on battery. If upgrading from a version with terminal commands, recreate the old task from the new window; old task arguments are no longer accepted.

### Diagnostics and recovery

**Диагностика** inspects Explorer packages and checks managed SVG files against the selected palette. It does not apply changes. **Открыть журнал** opens `%LOCALAPPDATA%\AccentColorizer\AccentColorizer.log`. One previous log is retained at the 1 MiB rotation threshold.

The settings window displays the current Windows accent and its hex value independently of the custom color field. Explorer can keep command bar icons loaded after an accent change. If an existing toolbar still shows the previous color, open a new Explorer window. Background mode does not close windows or toggle the Windows theme.

Background mode watches the Explorer accent key and checks SVG contents every 30 seconds when SVG is enabled. A failed update gets an additional retry after five seconds. Unchanged sets are left in place. If both original and live directories are present after a Windows update, inspect the conflict manually before proceeding.

If the settings window cannot open, run `AccentColorizer.exe --recover`. Confirm the native prompt. Windows may ask for elevation separately for stopping the worker and restoring resources. For legacy junctions without a target record, run the new executable from the original installation folder. This does not disable autostart.

### Hardware Vulkan for the settings window

The window uses Slint's FemtoVG renderer with the wgpu Vulkan backend. It will not switch to DirectX, OpenGL, or software rendering. If initialization fails, check that the vendor GPU driver is installed and that the current Windows session exposes a hardware Vulkan adapter.

### Restoring Windows resources

Stop background mode, then use the restore button before moving or removing the executable folder. Disable autostart separately if you no longer want it to run at sign-in.

New SVG installations save the original owner and DACL in an Administrators/SYSTEM-only machine registry journal before touching SystemApps permissions. Restoration checks the saved directory identities. Legacy installations without a journal use the previous TrustedInstaller fallback; their exact earlier permissions cannot be reconstructed.

Each package's replacement icons are prepared before publication. Publishing uses directory renames, not an atomic switch: after an interruption, the next apply can recover a retained previous set. Do not delete recovery files manually. The background process restores the SVG packages it applied when high contrast is enabled and leaves the Windows high-contrast palette alone.

New junctions and recognized existing junctions are recorded. This allows restoration to identify a broken junction even if its target is missing. An older, unrecorded broken junction is left untouched rather than guessed at.

---

## Windows validation

Run `cargo test --locked` on NTFS with permission to create temporary junctions and change test-file ACLs. Run `cargo test --locked installed_resources -- --ignored --nocapture` to benchmark isolated copies of the installed Explorer SVGs. Avoid running all ignored tests together because the desktop bitmap test changes the live theme.

Before a stable release, use disposable Windows 11 installations on multiple builds. Record junction targets, original permissions and the desktop palette. Test automatic wallpaper changes, high contrast, logon, unlock, a Windows update and interrupted publication. Compare the restored files, owners, permissions and colors with the initial state. Check both one-shot and background operation.

## 🛠️ Building from Source

### Prerequisites
* Rust 1.95 or later with the Windows MSVC toolchain.
* Windows 11 SDK (standard build environment).

### Build Command
```cmd
cd AccentColorizer-AllInOne
cargo build --locked --release
```

The resulting standalone executable will be generated at:
`target/release/AccentColorizer.exe`.

---

## 👏 Special Thanks & Credits

This project builds upon ideas and previous implementations by the Windows theming community:
* Thanks to **[@krlvm](https://github.com/krlvm)** for the original [AccentColorizer](https://github.com/krlvm/AccentColorizer) and [AccentColorizer-E11](https://github.com/krlvm/AccentColorizer-E11) projects.
* Thanks to **[@mcdenis](https://github.com/mcdenis)** for the original [AccentApplicator](https://github.com/mcdenis/AccentApplicator).
* Thanks to **[@rounk-ctrl](https://github.com/rounk-ctrl)** for reviving and updating the codebase.

* The graphical interface uses [Slint](https://slint.dev/) under its [Royalty-Free License](https://slint.dev/legal/royalty-free/). Attribution is displayed below and on the release download page.

[![Made with Slint](https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-whitebg.png)](https://slint.dev/)
