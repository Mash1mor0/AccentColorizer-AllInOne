use std::cell::RefCell;
use std::rc::Rc;

use slint::wgpu_30::{WGPUConfiguration, WGPUSettings, wgpu};
use slint::{ComponentHandle, GraphicsAPI, RenderingState};

use crate::color::{Rgb, encode_wide};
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
    ui.set_version(concat!("Версия ", env!("CARGO_PKG_VERSION")).into());
    ui.set_svg_supported(system::detect_windows_version() >= WindowsVersion::Win11);
    match Settings::load() {
        Ok(s) => populate(&ui, &s),
        Err(e) => {
            populate(&ui, &Settings::default());
            ui.set_status(format!("Настройки не загружены: {e}").into());
        }
    }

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
                    "Настройки сохранены. Автозапуск обновляется отдельной кнопкой.".into(),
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
            ui.set_status(format!("Не удалось открыть журнал: {e}").into());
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
        let weak = ui.as_weak();
        std::thread::spawn(move || {
            let theme = crate::theme::Theme::read(settings.config.custom_accent_hex.as_deref());
            let mut lines = vec![format!(
                "Палитра {} / {} · Высокая контрастность: {}",
                theme.light.to_hex(),
                theme.dark.to_hex(),
                if theme.high_contrast {
                    "да"
                } else {
                    "нет"
                }
            )];
            let packages = crate::e11_svg::find_e11_packages();
            if packages.is_empty() {
                lines.push("Пакеты SVG не найдены".into());
            }
            for pkg in packages {
                let state =
                    crate::e11_svg::diagnose(&pkg, theme.light, theme.dark).unwrap_or_else(|e| e);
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
                *renderer_error.borrow_mut() = Some("Графический бэкенд не является wgpu.".into());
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
                    "Нужна аппаратная видеокарта Vulkan. Обнаружено: {} ({:?}, {:?}).",
                    info.name, info.backend, info.device_type
                ));
                let _ = slint::quit_event_loop();
                return;
            }
            let _ = weak.upgrade_in_event_loop(move |ui| {
                ui.set_gpu_ready(true);
            });
        })
        .map_err(|e| format!("Не удалось проверить графический бэкенд: {e:?}"))?;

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
    let question = encode_wide(
        "Остановить фоновый процесс и восстановить SVG, цвета и формы выделения Win32? Для старой установки запустите программу из исходной папки.",
    );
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
        let text = encode_wide(&result_text(action, result));
        unsafe {
            MessageBoxW(std::ptr::null_mut(), text.as_ptr(), caption.as_ptr(), MB_OK);
        }
        return code;
    }
    unreachable!()
}

pub(crate) fn show_startup_error(error: &dyn std::error::Error) {
    let caption = encode_wide("AccentColorizer");
    let text = encode_wide(&format!(
        "Не удалось запустить окно с аппаратным Vulkan.\n\n{error}\n\nДля восстановления запустите AccentColorizer.exe --recover"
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
    Settings::from_fields(bits, ui.get_custom_color(), &ui.get_hex_color())
        .ok_or_else(|| "Введите цвет в формате #RRGGBB, например #0078D4.".into())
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
    ui.set_status("Ожидаю подтверждения Windows и результата…".into());
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let request = Request { action, settings };
        let timeout = if action == Action::Watch {
            1_500
        } else {
            u32::MAX
        };
        let result = system::launch_worker(&request.argument(), timeout);
        let message = result_text(action, result);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_busy(false);
            ui.set_status(message.into());
        });
    });
}

fn result_text(action: Action, result: std::io::Result<Option<u32>>) -> String {
    match result {
        Err(e) if e.raw_os_error() == Some(1223) => "Запрос прав администратора отменён.".into(),
        Err(e) => format!("Windows не запустил операцию: {e}"),
        Ok(None) if action == Action::Watch => "Фоновый процесс запущен и продолжает работать.".into(),
        Ok(Some(0)) => match action {
            Action::Apply => "Настройки применены.",
            Action::Revert => "Восстановление выполнено. При необходимости перезапустите Проводник.",
            Action::Watch => "Фоновый процесс завершился.",
            Action::Stop => "Фоновый процесс остановлен.",
            Action::EnableAutostart => "Автозапуск настроен с текущими параметрами.",
            Action::DisableAutostart => "Автозапуск отключён.",
        }.into(),
        Ok(Some(10)) => "AccentColorizer уже работает. Остановите фоновый процесс и повторите.".into(),
        Ok(Some(11)) => "Windows использует высокую контрастность. Цвета не изменены.".into(),
        Ok(Some(12)) => "Не удалось применить SVG. При необходимости нажмите «Восстановить».".into(),
        Ok(Some(13)) => "Не удалось полностью восстановить SVG. Журнал восстановления сохранён, если он был создан.".into(),
        Ok(Some(14)) => "Не удалось завершить настройку автозапуска. Задача могла сохраниться частично; повторите операцию или отключите автозапуск.".into(),
        Ok(Some(15)) => "Фоновый процесс новой версии в этом сеансе не найден.".into(),
        Ok(Some(16)) => "Остановка запрошена, но фоновый процесс ещё не завершился.".into(),
        Ok(Some(17)) => "Не удалось запустить или полностью завершить фоновый процесс.".into(),
        Ok(Some(18)) => "На этом ПК не найдены пакеты SVG Проводника.".into(),
        Ok(Some(20)) => "Процесс остановлен. Полное восстановление не подтверждено. Проверьте журнал и нажмите «Восстановить».".into(),
        Ok(Some(21)) => "Ресурсы изменены. Перезапустите Проводник вручную.".into(),
        Ok(Some(22)) => "Операция Win32 не завершена. Проверьте журнал и повторите восстановление в обычной теме.".into(),
        Ok(Some(code)) => format!("Операция Windows завершилась с кодом {code}."),
        Ok(None) => "Операция ещё выполняется.".into(),
    }
}
