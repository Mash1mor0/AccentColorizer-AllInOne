# AccentColorizer — All-in-One

**A portable Windows accent colorizer with a native Rust GUI and hardware Vulkan rendering.**

AccentColorizer brings the Windows accent color (or a custom RGB color) to classic Win32 controls, desktop and File Explorer selections, and optional Windows 11 Explorer SVG icons. It runs without a browser engine, external UI runtime, or a public command-line interface.

[![Download AccentColorizer](https://img.shields.io/badge/Download-latest%20release-0078D4)](https://github.com/Mash1mor0/AccentColorizer-AllInOne/releases/latest)
[![Made with Slint](https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-whitebg.png)](https://slint.dev/)

> [!IMPORTANT]
> AccentColorizer changes Windows visual-style resources. The current version was developed and verified on a specific Windows 11 build. It is not a guarantee of compatibility with other builds, Insider channels, Windows updates, or Windows 10. Explorer SVG recoloring is optional and disabled by default.

## Download and start

1. Download **AccentColorizer.exe** from [Releases](https://github.com/Mash1mor0/AccentColorizer-AllInOne/releases).
2. Keep the executable in a folder you can retain (especially when SVG recoloring is enabled).
3. Double-click it to open the settings window. English is the default; choose English or Русский from the language selector. The language preference is saved separately. Choose the system accent or enter your own hexadecimal color.
4. Select the Windows elements you want to recolor and click **Apply**.

There is no installer. The shared light/dark Win32 default reference is embedded in the executable; no separate BIN file is required. The window uses Slint with FemtoVG/wgpu and **hardware Vulkan only**. DirectX, OpenGL, and software rendering are not fallbacks. Administrator rights are requested only for operations that require them.

## Features

| Feature | Behavior |
| --- | --- |
| System or custom accent | The live Windows accent is displayed independently from the custom color editor. |
| Classic Win32 controls | Recolors context menus, traditional controls, and progress indicators in memory. |
| Selection appearance | Recolors File Explorer and desktop selection plates, including rounded corners, borders and opacity. |
| Explorer SVG icons | Optional recoloring of themed SVGs in Windows 11, preserving originals and recording recovery information. |
| Background mode | Responds to actual changes in Windows theme and accent; avoids repeated application of unchanged styles. |
| Autostart | Registers or removes the background worker through the Windows Task Scheduler. |
| Diagnostics | Displays SVG package health; opens the log of application and recovery operations. |

## Using the application

| English / Russian interface | Action |
| --- | --- |
| **Apply / Применить** | Apply selected settings once. |
| **Restore / Восстановить** | Restore original Win32 colors, pixels, shapes and managed SVG resources. |
| **Save / Сохранить** | Save preferences without applying them. |
| **Start / Stop · Запустить / Остановить** | Start or stop the background worker. Stopping restores the worker's recorded changes. |
| **Enable / update autostart · Включить / обновить автозапуск** | Enable or update startup with the current settings. |
| **Disable autostart / Отключить автозапуск** | Remove the scheduled startup task. |
| **Diagnostics / Open log · Диагностика / Открыть журнал** | Check current SVG resources or inspect the diagnostic log. |

Closing the settings window does not stop the background worker. The scheduled worker starts approximately 30 seconds after sign-in. Stop it before running a manual apply or restore. If upgrading an old CLI-based installation, recreate its startup task through the GUI.

## How restoration works

### Win32

The [shared default reference](assets/Win32Defaults.md) is stored in **assets/Win32Defaults.bin** and embedded at build time. It contains independent light and dark raster profiles, with the original BGRA pixel data and standard blue Windows system palette. The resource identity and dimensions are checked against the local state. A different resource is backed up locally before editing rather than assuming that all Windows versions use identical images.

Protected persistent default profiles are retained separately from the per-logon undo journal. Repeated accent changes do not replace previously captured original pixels. Manual Restore uses the appropriate default profile; background Stop restores its recorded changes. Recovery is deferred during high contrast.

### SVG resources

The SVG option uses directory junctions and stages complete replacement icon sets before publication. Original resources remain available for restoration. The worker records directory identities and saves original ownership and DACL information in protected registry storage. This allows rollback after interrupted updates and recognized broken junctions.

The SVG option changes how Explorer resolves resources in SystemApps. Use Restore before moving or deleting the executable folder. Legacy installations without recovery data cannot always have their exact earlier permissions reconstructed. SFC/DISM and Windows update compatibility are not guaranteed.

> [!WARNING]
> The command bar in an already open Explorer window can retain cached SVG images even after the icon files are updated. Open a new Explorer window to see the current colors. AccentColorizer does not repeatedly send repaint messages, toggle the system theme, or restart Explorer in background mode. Manual Explorer restart is optional; close active file operations first.

The investigation, including resource-index and ETW results, is documented in [Explorer glyph refresh](docs/explorer-glyph-refresh.md).

## Recovery and troubleshooting

- If the graphical window fails to initialize, verify that a hardware Vulkan-capable GPU and driver are available in the current Windows session.
- The emergency recovery entry point **AccentColorizer.exe --recover** opens a native confirmation dialog without initializing Slint/Vulkan. It stops the worker and restores managed resources; disabling autostart remains a separate operation.
- Settings and rotating logs are stored under **%LOCALAPPDATA%\AccentColorizer**.
- A clean Windows restart before first use of the new recovery mechanism is important when an older version has already modified in-memory Win32 resources.
- High contrast remains controlled by Windows. The application does not overwrite that palette.

## Architecture and build

The executable is implemented in Rust. The Slint window is in `ui/main.slint`, the Win32 renderer and recovery code in `src/win32_theme`, SVG publication/junction handling in `src/e11_svg`, and the background listener and elevated worker in `src/listener.rs` and `src/operation.rs`.

Build on Windows with the stable Rust MSVC toolchain and Windows SDK:

```powershell
cargo build --locked --release
```

The resulting standalone binary is `target/release/AccentColorizer.exe`.

Run the safe automated tests with `cargo test --locked` and static checks with `cargo clippy --locked --all-targets -- -D warnings`. Do not run every ignored test at once; the ignored desktop bitmap test changes live visual styles. Disposable Windows 11 installations are recommended for cross-build, high-contrast, interrupted-update and rollback verification.

## Credits and licenses

- [krlvm](https://github.com/krlvm) — original AccentColorizer and AccentColorizer-E11.
- [mcdenis](https://github.com/mcdenis) — original AccentApplicator.
- [rounk-ctrl](https://github.com/rounk-ctrl) — updates to the original codebase.
- [Slint](https://slint.dev/) — native GUI toolkit; [Royalty-Free License](https://slint.dev/legal/royalty-free/).
- The project's source is distributed under the [MIT License](LICENSE). Windows-derived reference resources retain their respective rights.

[![Made with Slint](https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-whitebg.png)](https://slint.dev/)
