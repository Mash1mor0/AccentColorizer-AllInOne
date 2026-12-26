use std::cell::RefCell;
use std::rc::Rc;

use slint::wgpu_30::{WGPUConfiguration, WGPUSettings, wgpu};
use slint::{ComponentHandle, GraphicsAPI, RenderingState};

use crate::color::{Rgb, encode_wide};
use crate::localization::Language;
use crate::operation::{Action, Request};
use crate::settings::Settings;
use crate::system::{self, WindowsVersion};

slint::include_modules!();

pub(crate) fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut gpu = WGPUSettings::default();
    gpu.backends = wgpu::Backends::VULKAN;
    gpu.power_preference = wgpu::PowerPreference::HighPerformance;
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("femtovg-wgpu".into())
        .require_wgpu_30(WGPUConfiguration::Automatic(gpu))
        .select()?;

    let ui = AccentWindow::new()?;
    let initial_language = Language::load();
    ui.set_russian(initial_language.is_russian());
    ui.set_status(initial_language.ready().into());
    ui.set_version(env!("CARGO_PKG_VERSION").into());
    ui.set_svg_supported(system::detect_windows_version() >= WindowsVersion::Win11);
    match Settings::load() {
        Ok(s) => populate(&ui, &s),
        Err(e) => {
            populate(&ui, &Settings::default());
            ui.set_status(
                format!(
                    "{}: {e}",
                    initial_language.text("Settings could not be loaded", "Настройки не загружены")
                )
                .into(),
            );
        }
    }

    let weak = ui.as_weak();
    ui.on_language_changed(move || {
        if let Some(ui) = weak.upgrade() {
            let language = language(&ui);
            ui.set_diagnostics("".into());
            match language.save() {
                Ok(()) => ui.set_status(language.ready().into()),
                Err(e) => ui.set_status(
                    format!(
                        "{}: {e}",
                        language.text(
                            "Could not save interface language",
                            "Не удалось сохранить язык интерфейса"
                        )
                    )
                    .into(),
                ),
            }
        }
    });
    let weak = ui.as_weak();
    ui.on_preview_changed(move || {
        if let Some(ui) = weak.upgrade() {
            preview(&ui);
        }
    });
    preview(&ui);
    update_accent(&ui);
    let timer = slint::Timer::default();
    let weak = ui.as_weak();
    timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_millis(250),
        move || {
            if let Some(ui) = weak.upgrade() {
                update_accent(&ui);
            }
        },
    );

    let weak = ui.as_weak();
    ui.on_save(move || {
        if let Some(ui) = weak.upgrade() {
            match from_window(&ui).and_then(|s| s.save().map_err(|e| e.to_string())) {
                Ok(()) => ui.set_status(
                    language(&ui)
                        .text(
                            "Settings saved. Update autostart using its separate button.",
                            "Настройки сохранены. Автозапуск обновляется отдельной кнопкой.",
                        )
                        .into(),
                ),
                Err(e) => ui.set_status(e.into()),
            }
        }
    });
    let weak = ui.as_weak();
    ui.on_open_log(move || {
        crate::log_info!("Opening diagnostics");
        if let Err(e) = system::log_path()
            .and_then(|path| std::process::Command::new("notepad.exe").arg(path).spawn())
            && let Some(ui) = weak.upgrade()
        {
            ui.set_status(
                format!(
                    "{}: {e}",
                    language(&ui).text("Could not open the log", "Не удалось открыть журнал")
                )
                .into(),
            );
        }
    });
    let weak = ui.as_weak();
    ui.on_diagnose(move || {
        let Some(ui) = weak.upgrade() else { return };
        let settings = match from_window(&ui) {
            Ok(s) => s,
            Err(e) => {
                ui.set_status(e.into());
                return;
            }
        };
        ui.set_busy(true);
        let lang = language(&ui);
        let weak = ui.as_weak();
        std::thread::spawn(move || {
            let theme = crate::theme::Theme::read(settings.config.custom_accent_hex.as_deref());
            let mut lines = vec![format!(
                "{} {} / {} · {}: {}",
                lang.text("Palette", "Палитра"),
                theme.light.to_hex(),
                theme.dark.to_hex(),
                lang.text("High contrast", "Высокая контрастность"),
                if theme.high_contrast {
                    lang.text("yes", "да")
                } else {
                    lang.text("no", "нет")
                }
            )];
            let packages = crate::e11_svg::find_e11_packages();
            if packages.is_empty() {
                lines.push(
                    lang.text("No SVG packages found", "Пакеты SVG не найдены")
                        .into(),
                );
            }
            for pkg in packages {
                let state = crate::e11_svg::diagnose(&pkg, theme.light, theme.dark, lang)
                    .unwrap_or_else(|e| e);
                lines.push(format!("{}: {state}", pkg.package_name));
            }
            let _ = weak.upgrade_in_event_loop(move |ui| {
                ui.set_diagnostics(lines.join("\n").into());
                ui.set_busy(false);
            });
        });
    });
    let connect = |action| {
        let weak = ui.as_weak();
        move || {
            if let Some(ui) = weak.upgrade() {
                dispatch(&ui, action);
            }
        }
    };
    ui.on_apply(connect(Action::Apply));
    ui.on_revert(connect(Action::Revert));
    ui.on_start_background(connect(Action::Watch));
    ui.on_stop_background(connect(Action::Stop));
    ui.on_enable_autostart(connect(Action::EnableAutostart));
    ui.on_disable_autostart(connect(Action::DisableAutostart));

    let weak = ui.as_weak();
    let init_error = Rc::new(RefCell::new(None::<String>));
    let renderer_error = init_error.clone();
    ui.window()
        .set_rendering_notifier(move |state, api| {
            if !matches!(state, RenderingState::RenderingSetup) {
                return;
            }
            let GraphicsAPI::WGPU30 { device, .. } = api else {
                *renderer_error.borrow_mut() = Some(
                    initial_language
                        .text(
                            "The graphics backend is not wgpu.",
                            "Графический бэкенд не является wgpu.",
                        )
                        .into(),
                );
                let _ = slint::quit_event_loop();
                return;
            };
            let info = device.adapter_info();
            if info.backend != wgpu::Backend::Vulkan
                || !matches!(
                    info.device_type,
                    wgpu::DeviceType::IntegratedGpu | wgpu::DeviceType::DiscreteGpu
                )
            {
                *renderer_error.borrow_mut() = Some(format!(
                    "{}: {} ({:?}, {:?}).",
                    initial_language.text(
                        "A hardware Vulkan adapter is required. Detected",
                        "Нужна аппаратная видеокарта Vulkan. Обнаружено"
                    ),
                    info.name,
                    info.backend,
                    info.device_type
                ));
                let _ = slint::quit_event_loop();
                return;
            }
            let _ = weak.upgrade_in_event_loop(move |ui| {
                ui.set_gpu_ready(true);
            });
        })
        .map_err(|e| {
            format!(
                "{}: {e:?}",
                initial_language.text(
                    "Could not validate the graphics backend",
                    "Не удалось проверить графический бэкенд"
                )
            )
        })?;

    ui.run()?;
    if let Some(error) = init_error.borrow_mut().take() {
        return Err(error.into());
    }
    Ok(())
}

pub(crate) fn recover() -> i32 {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IDYES, MB_DEFBUTTON2, MB_OK, MB_YESNO, MessageBoxW,
    };
    let caption = encode_wide("AccentColorizer");
    let lang = Language::load();
    let question = encode_wide(lang.text("Stop the background worker and restore SVG icons, Win32 colors and selection shapes? For a legacy installation, run from its original folder.", "Остановить фоновый процесс и восстановить SVG, цвета и формы выделения Win32? Для старой установки запустите программу из исходной папки."));
    if unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            question.as_ptr(),
            caption.as_ptr(),
            MB_YESNO | MB_DEFBUTTON2,
        )
    } != IDYES
    {
        return 2;
    }
    for action in [Action::Stop, Action::Revert] {
        let request = Request {
            action,
            settings: Settings::default(),
        };
        let result = system::launch_worker(&request.argument(), u32::MAX);
        if action == Action::Stop && matches!(result, Ok(Some(0 | 15 | 20))) {
            continue;
        }
        let code = match &result {
            Ok(Some(code)) => *code as i32,
            _ => 1,
        };
        let text = encode_wide(&result_text(action, result, lang));
        unsafe {
            MessageBoxW(std::ptr::null_mut(), text.as_ptr(), caption.as_ptr(), MB_OK);
        }
        return code;
    }
    unreachable!()
}

pub(crate) fn show_startup_error(error: &dyn std::error::Error) {
    let caption = encode_wide("AccentColorizer");
    let lang = Language::load();
    let text = encode_wide(&format!(
        "{}\n\n{error}\n\n{}",
        lang.text(
            "Could not start the window with hardware Vulkan.",
            "Не удалось запустить окно с аппаратным Vulkan."
        ),
        lang.text(
            "For recovery, run AccentColorizer.exe --recover",
            "Для восстановления запустите AccentColorizer.exe --recover"
        )
    ));
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            caption.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

fn language(ui: &AccentWindow) -> Language {
    Language::from_russian(ui.get_russian())
}

fn populate(ui: &AccentWindow, s: &Settings) {
    let c = &s.config;
    ui.set_custom_color(c.custom_accent_hex.is_some());
    ui.set_hex_color(s.hex.as_str().into());
    ui.set_menus(c.colorize_menus);
    ui.set_progress_bars(c.colorize_progress_bar);
    ui.set_explorer_selection(c.colorize_explorer_selection);
    ui.set_desktop_selection(c.colorize_desktop_selection);
    ui.set_svg_icons(ui.get_svg_supported() && c.colorize_e11_svg);
    ui.set_restart_explorer(c.restart_explorer);
}

fn update_accent(ui: &AccentWindow) {
    let color = crate::color::get_current_system_accent();
    let swatch = slint::Color::from_rgb_u8(color.r, color.g, color.b);
    if ui.get_system_color() != swatch {
        ui.set_system_color(swatch);
        ui.set_system_hex(color.to_hex().into());
    }
}

fn preview(ui: &AccentWindow) {
    if let Some(color) = Rgb::from_hex(&ui.get_hex_color()) {
        ui.set_preview_color(slint::Color::from_rgb_u8(color.r, color.g, color.b));
    }
}

fn from_window(ui: &AccentWindow) -> Result<Settings, String> {
    let bits = u8::from(ui.get_menus())
        | u8::from(ui.get_progress_bars()) << 1
        | u8::from(ui.get_explorer_selection()) << 2
        | u8::from(ui.get_desktop_selection()) << 3
        | u8::from(ui.get_svg_icons() && ui.get_svg_supported()) << 4
        | u8::from(ui.get_restart_explorer()) << 5;
    Settings::from_fields(bits, ui.get_custom_color(), &ui.get_hex_color()).ok_or_else(|| {
        language(ui)
            .text(
                "Enter a color in #RRGGBB format, for example #0078D4.",
                "Введите цвет в формате #RRGGBB, например #0078D4.",
            )
            .into()
    })
}

fn dispatch(ui: &AccentWindow, action: Action) {
    if ui.get_busy() || !ui.get_gpu_ready() {
        return;
    }
    let settings = if matches!(
        action,
        Action::Apply | Action::Watch | Action::EnableAutostart
    ) {
        match from_window(ui).and_then(|s| {
            s.save().map_err(|e| e.to_string())?;
            Ok(s)
        }) {
            Ok(settings) => settings,
            Err(e) => {
                ui.set_status(e.into());
                return;
            }
        }
    } else {
        // Recovery is always available, even with an invalid unsaved color.
        let mut s = Settings::default();
        s.config.restart_explorer = ui.get_restart_explorer();
        s
    };

    ui.set_busy(true);
    let lang = language(ui);
    ui.set_status(
        lang.text(
            "Waiting for Windows confirmation and the result…",
            "Ожидаю подтверждения Windows и результата…",
        )
        .into(),
    );
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let request = Request { action, settings };
        let timeout = if action == Action::Watch {
            1_500
        } else {
            u32::MAX
        };
        let result = system::launch_worker(&request.argument(), timeout);
        let message = result_text(action, result, lang);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_busy(false);
            ui.set_status(message.into());
        });
    });
}

fn result_text(action: Action, result: std::io::Result<Option<u32>>, lang: Language) -> String {
    let t = |en, ru| lang.text(en, ru).to_string();
    match result {
        Err(e) if e.raw_os_error() == Some(1223) => t(
            "Administrator request cancelled.",
            "Запрос прав администратора отменён.",
        ),
        Err(e) => format!(
            "{}: {e}",
            lang.text(
                "Windows could not start the operation",
                "Windows не запустил операцию"
            )
        ),
        Ok(None) if action == Action::Watch => t(
            "The background worker is running.",
            "Фоновый процесс запущен и продолжает работать.",
        ),
        Ok(Some(0)) => match action {
            Action::Apply => t("Settings applied.", "Настройки применены."),
            Action::Revert => t(
                "Restoration complete. Restart Explorer if needed.",
                "Восстановление выполнено. При необходимости перезапустите Проводник.",
            ),
            Action::Watch => t(
                "The background worker finished.",
                "Фоновый процесс завершился.",
            ),
            Action::Stop => t(
                "The background worker stopped.",
                "Фоновый процесс остановлен.",
            ),
            Action::EnableAutostart => t(
                "Autostart configured with current settings.",
                "Автозапуск настроен с текущими параметрами.",
            ),
            Action::DisableAutostart => t("Autostart disabled.", "Автозапуск отключён."),
        },
        Ok(Some(1)) => t(
            "Administrator privileges are required.",
            "Необходимы права администратора.",
        ),
        Ok(Some(2)) => t("Invalid worker request.", "Некорректный запрос операции."),
        Ok(Some(10)) => t(
            "AccentColorizer is already running. Stop the background worker and try again.",
            "AccentColorizer уже работает. Остановите фоновый процесс и повторите.",
        ),
        Ok(Some(11)) => t(
            "Windows is using high contrast. Colors were not changed.",
            "Windows использует высокую контрастность. Цвета не изменены.",
        ),
        Ok(Some(12)) => t(
            "Could not apply SVG changes. Click Restore if needed.",
            "Не удалось применить SVG. При необходимости нажмите «Восстановить».",
        ),
        Ok(Some(13)) => t(
            "Could not fully restore SVG files. The recovery journal is retained if it was created.",
            "Не удалось полностью восстановить SVG. Журнал восстановления сохранён, если он был создан.",
        ),
        Ok(Some(14)) => t(
            "Could not complete autostart setup. The task may be partially saved; retry or disable autostart.",
            "Не удалось завершить настройку автозапуска. Задача могла сохраниться частично; повторите операцию или отключите автозапуск.",
        ),
        Ok(Some(15)) => t(
            "No new-version background worker was found in this session.",
            "Фоновый процесс новой версии в этом сеансе не найден.",
        ),
        Ok(Some(16)) => t(
            "Stop requested, but the background worker has not finished.",
            "Остановка запрошена, но фоновый процесс ещё не завершился.",
        ),
        Ok(Some(17)) => t(
            "Could not start or fully stop the background worker.",
            "Не удалось запустить или полностью завершить фоновый процесс.",
        ),
        Ok(Some(18)) => t(
            "No File Explorer SVG packages found on this PC.",
            "На этом ПК не найдены пакеты SVG Проводника.",
        ),
        Ok(Some(19)) => t(
            "A Windows operation failed. Check the log.",
            "Ошибка операции Windows. Проверьте журнал.",
        ),
        Ok(Some(20)) => t(
            "Worker stopped. Full restoration was not confirmed. Check the log and click Restore.",
            "Процесс остановлен. Полное восстановление не подтверждено. Проверьте журнал и нажмите «Восстановить».",
        ),
        Ok(Some(21)) => t(
            "Resources changed. Restart File Explorer manually.",
            "Ресурсы изменены. Перезапустите Проводник вручную.",
        ),
        Ok(Some(22)) => t(
            "Win32 operation incomplete. Check the log and retry restoration in a standard theme.",
            "Операция Win32 не завершена. Проверьте журнал и повторите восстановление в обычной теме.",
        ),
        Ok(Some(code)) => format!(
            "{} {code}.",
            lang.text(
                "Windows operation ended with code",
                "Операция Windows завершилась с кодом"
            )
        ),
        Ok(None) => t(
            "The operation is still running.",
            "Операция ещё выполняется.",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn worker_results_are_available_in_both_languages() {
        assert_eq!(
            result_text(Action::Apply, Ok(Some(0)), Language::English),
            "Settings applied."
        );
        assert_eq!(
            result_text(Action::Apply, Ok(Some(0)), Language::Russian),
            "Настройки применены."
        );
        for code in [1, 2, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22] {
            let en = result_text(Action::Revert, Ok(Some(code)), Language::English);
            let ru = result_text(Action::Revert, Ok(Some(code)), Language::Russian);
            assert!(en.is_ascii() && ru.chars().any(|ch| ('А'..='я').contains(&ch)));
            assert_ne!(en, ru);
        }
    }
}
