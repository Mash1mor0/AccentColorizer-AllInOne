#![windows_subsystem = "windows"]

mod acl_journal;
mod color;
mod e11_svg;
mod listener;
mod localization;
mod operation;
mod recovery_key;
mod security;
mod settings;
mod system;
mod theme;
mod ui;
mod win32_theme;

fn main() {
    let mut args = std::env::args_os().skip(1);
    if let Some(argument) = args.next() {
        if argument == "--recover" && args.len() == 0 {
            std::process::exit(ui::recover());
        }
        let outcome = if let (Some(request), None) = (
            argument.to_str().and_then(operation::Request::parse),
            args.next(),
        ) {
            operation::execute(request)
        } else {
            operation::Outcome::InvalidRequest
        };
        std::process::exit(outcome as i32);
    }
    if let Err(error) = ui::run() {
        ui::show_startup_error(error.as_ref());
        std::process::exit(1);
    }
}
