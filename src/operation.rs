//! The only process boundary is a private, versioned request used by the GUI
//! and its scheduled worker. There is no public command parser or console UI.
use std::io;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows_sys::Win32::System::Threading::{
    CreateEventW, EVENT_MODIFY_STATE, OpenEventW, SetEvent,
};

use crate::color::encode_wide;
use crate::e11_svg::{apply_e11_colorization, find_e11_packages, revert_e11_colorization};
use crate::listener::{apply_all_in_memory, run_listener};
use crate::settings::Settings;
use crate::system::{self, OperationLock, WindowsVersion};
use crate::theme::Theme;

const PREFIX: &str = "--accentcolorizer-worker-v1=";
const RESTORED_EVENT: &str = r"Local\AccentColorizer.Restored.v1";
const STOP_EVENT: &str = r"Local\AccentColorizer.Stop.v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Apply,
    Revert,
    Watch,
    Stop,
    EnableAutostart,
    DisableAutostart,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Request {
    pub(crate) action: Action,
    pub(crate) settings: Settings,
}

impl Request {
    pub(crate) fn argument(&self) -> String {
        let op = match self.action {
            Action::Apply => "a",
            Action::Revert => "r",
            Action::Watch => "w",
            Action::Stop => "s",
            Action::EnableAutostart => "e",
            Action::DisableAutostart => "d",
        };
        format!("{PREFIX}{op}.{}", self.settings.pack())
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        let (op, config) = s.strip_prefix(PREFIX)?.split_once('.')?;
        let action = match op {
            "a" => Action::Apply,
            "r" => Action::Revert,
            "w" => Action::Watch,
            "s" => Action::Stop,
            "e" => Action::EnableAutostart,
            "d" => Action::DisableAutostart,
            _ => return None,
        };
        Some(Self {
            action,
            settings: Settings::unpack(config)?,
        })
    }
}

#[repr(u32)]
pub(crate) enum Outcome {
    Ok = 0,
    NotElevated = 1,
    InvalidRequest = 2,
    Busy = 10,
    HighContrast = 11,
    SvgApply = 12,
    SvgRestore = 13,
    Autostart = 14,
    NotRunning = 15,
    StopTimedOut = 16,
    Background = 17,
    NoSvgPackages = 18,
    WindowsOperation = 19,
    RecoveryUnconfirmed = 20,
    RestartFailed = 21,
    Win32Recovery = 22,
}

fn failure(outcome: Outcome, error: impl std::fmt::Display) -> Outcome {
    crate::log_err!("{error}");
    outcome
}

pub(crate) fn execute(request: Request) -> Outcome {
    if !system::is_elevated() {
        return Outcome::NotElevated;
    }
    crate::log_info!("Worker {:?}", request.action);
    match request.action {
        Action::Stop => return stop_background(),
        Action::EnableAutostart => {
            let scheduled = Request {
                action: Action::Watch,
                settings: request.settings,
            };
            return match system::setup_autostart_task(&scheduled.argument()) {
                Ok(()) => Outcome::Ok,
                Err(e) => failure(Outcome::Autostart, e),
            };
        }
        Action::DisableAutostart => {
            return match system::remove_autostart_task() {
                Ok(()) => Outcome::Ok,
                Err(e) => failure(Outcome::Autostart, e),
            };
        }
        _ => {}
    }

    let _lock = match OperationLock::acquire() {
        Ok(lock) => lock,
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Outcome::Busy,
        Err(e) => return failure(Outcome::WindowsOperation, e),
    };
    let config = request.settings.config;
    let version = system::detect_windows_version();
    match request.action {
        Action::Apply => {
            let theme = Theme::read(config.custom_accent_hex.as_deref());
            if theme.high_contrast {
                return Outcome::HighContrast;
            }
            let svg = config.colorize_e11_svg && version >= WindowsVersion::Win11;
            let mut changed = false;
            if svg {
                let packages = find_e11_packages();
                if packages.is_empty() {
                    return Outcome::NoSvgPackages;
                }
                changed = match apply_e11_colorization(&packages, theme.light, theme.dark) {
                    Ok(n) => n > 0,
                    Err(e) => return failure(Outcome::SvgApply, e),
                };
            }
            if let Err(e) = apply_all_in_memory(&config, version, theme) {
                return failure(Outcome::Win32Recovery, e);
            }
            if changed
                && config.restart_explorer
                && let Err(e) = system::restart_explorer()
            {
                return failure(Outcome::RestartFailed, e);
            }
            if svg || config.win32_enabled() {
                system::broadcast_theme_refresh();
            }
            Outcome::Ok
        }
        Action::Revert => {
            let win32 = crate::win32_theme::restore_defaults();
            let count = match revert_e11_colorization(&find_e11_packages()) {
                Ok(n) => n,
                Err(e) => return failure(Outcome::SvgRestore, e),
            };
            match win32 {
                Err(e) => return failure(Outcome::Win32Recovery, e),
                Ok(false) if count > 0 => crate::win32_theme::revert_user_colors(),
                _ => (),
            }
            if count > 0
                && config.restart_explorer
                && let Err(e) = system::restart_explorer()
            {
                return failure(Outcome::RestartFailed, e);
            }
            system::broadcast_theme_refresh();
            Outcome::Ok
        }
        Action::Watch => {
            let restored = match Signal::create(RESTORED_EVENT) {
                Ok(s) => s,
                Err(e) => return failure(Outcome::Background, e),
            };
            let signal = match Signal::create(STOP_EVENT) {
                Ok(s) => s,
                Err(e) => return failure(Outcome::Background, e),
            };
            match run_listener(config, signal.0) {
                Ok(()) if unsafe { SetEvent(restored.0) } != 0 => Outcome::Ok,
                Ok(()) => failure(Outcome::Background, io::Error::last_os_error()),
                Err(e) => failure(Outcome::Background, e),
            }
        }
        _ => unreachable!(),
    }
}

struct Signal(HANDLE);
impl Drop for Signal {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
impl Signal {
    fn create(event: &str) -> io::Result<Self> {
        let name = encode_wide(event);
        let handle = unsafe { CreateEventW(std::ptr::null(), 1, 0, name.as_ptr()) };
        let status = unsafe { GetLastError() };
        if handle.is_null() {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        let signal = Self(handle);
        if status == ERROR_ALREADY_EXISTS {
            return Err(io::Error::other("Stop signal already exists"));
        }
        Ok(signal)
    }
}

fn stop_background() -> Outcome {
    let name = encode_wide(STOP_EVENT);
    let handle = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr()) };
    if handle.is_null() {
        let error = io::Error::last_os_error();
        return if error.kind() == io::ErrorKind::NotFound {
            Outcome::NotRunning
        } else {
            failure(Outcome::WindowsOperation, error)
        };
    }
    let signal = Signal(handle);
    use windows_sys::Win32::System::Threading::{SYNCHRONIZATION_SYNCHRONIZE, WaitForSingleObject};
    let ack = unsafe {
        OpenEventW(
            SYNCHRONIZATION_SYNCHRONIZE,
            0,
            encode_wide(RESTORED_EVENT).as_ptr(),
        )
    };
    let restored = (!ack.is_null()).then(|| Signal(ack));
    if unsafe { SetEvent(signal.0) } == 0 {
        return failure(Outcome::WindowsOperation, io::Error::last_os_error());
    }
    // Release our event handle before waiting, so it cannot obstruct a new daemon.
    drop(signal);
    let until = Instant::now() + Duration::from_secs(15);
    loop {
        match OperationLock::acquire() {
            Ok(_) => {
                return if restored.is_some_and(|ack| unsafe {
                    WaitForSingleObject(ack.0, 0) == windows_sys::Win32::Foundation::WAIT_OBJECT_0
                }) {
                    Outcome::Ok
                } else {
                    Outcome::RecoveryUnconfirmed
                };
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Outcome::StopTimedOut,
            Err(e) => return failure(Outcome::WindowsOperation, e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_versioned_worker_requests_are_recognized() {
        let request = Request {
            action: Action::Watch,
            settings: Settings::default(),
        };
        assert_eq!(Request::parse(&request.argument()), Some(request));
        for old in [
            "apply",
            "--help",
            "autostart",
            "--no-svg",
            "--accentcolorizer-worker-v1=x.00.0.abcdef",
        ] {
            assert!(Request::parse(old).is_none(), "{old}");
        }
    }
}
