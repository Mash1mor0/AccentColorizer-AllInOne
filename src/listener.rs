use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use windows_sys::Win32::Foundation::{
    CloseHandle, HANDLE, HWND, LPARAM, LRESULT, WAIT_OBJECT_0, WPARAM,
};
use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, KEY_NOTIFY, REG_NOTIFY_CHANGE_LAST_SET, RegCloseKey,
    RegNotifyChangeKeyValue, RegOpenKeyExW,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, WaitForMultipleObjects, WaitForSingleObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilter, ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW,
    DispatchMessageW, GetMessageW, KillTimer, MSG, MSGFLT_ADD, MSGFLT_ALLOW, PostMessageW,
    PostQuitMessage, RegisterClassExW, SetTimer, TranslateMessage, WM_DESTROY, WM_DPICHANGED,
    WNDCLASSEXW,
};

use crate::color::{Rgb, encode_wide};
use crate::e11_svg::{
    DiscoveredPackage, apply_e11_colorization, find_e11_packages, revert_e11_colorization,
};
use crate::system::{WindowsVersion, detect_windows_version};
use crate::theme::{PERSONALIZE, Theme};
use crate::win32_theme::{modify_styles, modify_sys_colors};
use crate::{log_err, log_info};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppConfig {
    pub colorize_menus: bool,
    pub colorize_progress_bar: bool,
    pub colorize_e11_svg: bool,
    pub colorize_explorer_selection: bool,
    pub colorize_desktop_selection: bool,
    pub restart_explorer: bool,
    pub custom_accent_hex: Option<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            colorize_menus: true,
            colorize_progress_bar: true,
            colorize_e11_svg: false,
            colorize_explorer_selection: true,
            colorize_desktop_selection: true,
            restart_explorer: false,
            custom_accent_hex: None,
        }
    }
}

const WM_SETTINGCHANGE: u32 = 0x001A;
const WM_DWMCOLORIZATIONCOLORCHANGED: u32 = 0x0320;
const WM_THEMECHANGED: u32 = 0x031A;
const WM_WTSSESSION_CHANGE: u32 = 0x02B1;
const WM_TIMER: u32 = 0x0113;
const WM_CLOSE: u32 = 0x0010;
const WM_QUERYENDSESSION: u32 = 0x0011;
const WM_SYSCOLORCHANGE: u32 = 0x0015;
const WM_ENDSESSION: u32 = 0x0016;

const WTS_SESSION_UNLOCK: usize = 0x8;
const NOTIFY_FOR_THIS_SESSION: u32 = 0;
const TIMER_TRAILING_CHECK: usize = 1002;
const TIMER_RETRY: usize = 1005;
const TIMER_VERIFY: usize = 1004;
const TIMER_STOP_CHECK: usize = 1003;
static STOP_SIGNAL: AtomicUsize = AtomicUsize::new(0);

static RUNNING: AtomicBool = AtomicBool::new(true);
static IS_APPLYING: AtomicBool = AtomicBool::new(false);
const WM_REGISTRY_CHANGE: u32 = 0x8001; // WM_APP + 1
static PENDING_REFRESH: AtomicBool = AtomicBool::new(false);
// Serialize control-handler cleanup with updates on the window thread.
#[derive(Default)]
struct Session {
    config: Option<AppConfig>,
    theme: Option<Theme>,
    packages: Vec<DiscoveredPackage>,
    palette: Option<(Rgb, Rgb)>,
}

static SESSION: Mutex<Session> = Mutex::new(Session {
    config: None,
    theme: None,
    packages: Vec::new(),
    palette: None,
});

impl AppConfig {
    pub fn win32_enabled(&self) -> bool {
        self.colorize_menus
            || self.colorize_progress_bar
            || self.colorize_explorer_selection
            || self.colorize_desktop_selection
    }
}

type FnWTSRegisterSessionNotification = unsafe extern "system" fn(HWND, u32) -> i32;
type FnWTSUnRegisterSessionNotification = unsafe extern "system" fn(HWND) -> i32;

pub fn cleanup_on_exit() {
    RUNNING.store(false, Ordering::SeqCst);
    let mut session = SESSION.lock().unwrap();
    let Some(config) = session.config.take() else {
        return;
    };
    if config.win32_enabled() {
        crate::win32_theme::restore_sys_colors();
    }
    restore_session_svg(&mut session);
}

fn restore_session_svg(session: &mut Session) {
    session.palette = None;
    session.packages.retain(
        |pkg| match revert_e11_colorization(std::slice::from_ref(pkg)) {
            Ok(_) => false,
            Err(e) => {
                log_err!("[E11 SVG] Restore failed for {}: {e}", pkg.package_name);
                true
            }
        },
    );
}

unsafe extern "system" fn ctrl_handler(_ctrl_type: u32) -> i32 {
    cleanup_on_exit();
    0
}

pub fn run_listener(config: AppConfig, stop: HANDLE) -> std::io::Result<()> {
    STOP_SIGNAL.store(stop as usize, Ordering::SeqCst);
    unsafe {
        SetConsoleCtrlHandler(Some(ctrl_handler), 1);
    }

    let verify_svg = config.colorize_e11_svg;
    SESSION.lock().unwrap().config = Some(config);

    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let class_name = encode_wide("ACCENTCOLORIZER_RUST_LISTENER");

        let mut wcex: WNDCLASSEXW = std::mem::zeroed();
        wcex.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
        wcex.lpfnWndProc = Some(wndproc);
        wcex.hInstance = instance;
        wcex.lpszClassName = class_name.as_ptr();

        if RegisterClassExW(&wcex) == 0 {
            return Err(std::io::Error::last_os_error());
        }

        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            std::ptr::null(),
            0,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        );

        if hwnd.is_null() {
            return Err(std::io::Error::last_os_error());
        }

        // CRITICAL FOR ELEVATED DAEMON (UIPI Bypass):
        // Allow broadcast messages from medium/lower integrity processes (e.g. explorer.exe, SystemSettings.exe)
        const ALLOWED_MESSAGES: [u32; 6] = [
            WM_SETTINGCHANGE,
            WM_THEMECHANGED,
            WM_DWMCOLORIZATIONCOLORCHANGED,
            WM_SYSCOLORCHANGE,
            WM_DPICHANGED,
            WM_WTSSESSION_CHANGE,
        ];

        for &m in &ALLOWED_MESSAGES {
            ChangeWindowMessageFilter(m, MSGFLT_ADD);
            ChangeWindowMessageFilterEx(hwnd, m, MSGFLT_ALLOW, std::ptr::null_mut());
        }

        if SetTimer(hwnd, TIMER_STOP_CHECK, 250, None) == 0 {
            return Err(std::io::Error::last_os_error());
        }
        if verify_svg && SetTimer(hwnd, TIMER_VERIFY, 30_000, None) == 0 {
            return Err(std::io::Error::last_os_error());
        }
        sync_theme(hwnd, true, "startup", true);
        if SESSION
            .lock()
            .unwrap()
            .theme
            .is_some_and(|theme| !theme.high_contrast)
        {
            IS_APPLYING.store(true, Ordering::SeqCst);
            crate::system::broadcast_theme_refresh();
            IS_APPLYING.store(false, Ordering::SeqCst);
        }
        SetTimer(hwnd, TIMER_TRAILING_CHECK, 200, None);

        // Secondary bulletproof mechanism: Monitor Windows Theme & Personalization registry keys
        let hwnd_raw = hwnd as usize;
        std::thread::spawn(move || {
            watch_registry_changes(hwnd_raw);
        });

        // Register session notification (lock/unlock)
        let wts_mod = LoadLibraryW(encode_wide("wtsapi32.dll").as_ptr());
        if !wts_mod.is_null()
            && let Some(proc) =
                GetProcAddress(wts_mod, c"WTSRegisterSessionNotification".as_ptr().cast())
        {
            let register: FnWTSRegisterSessionNotification = std::mem::transmute(proc);
            register(hwnd, NOTIFY_FOR_THIS_SESSION);
        }

        log_info!("[Listener] Message loop active. Listening for Windows theme & color events...");

        let mut msg: MSG = std::mem::zeroed();
        while RUNNING.load(Ordering::SeqCst)
            && GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0
        {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        // Cleanup WTS registration
        if !wts_mod.is_null()
            && let Some(proc) =
                GetProcAddress(wts_mod, c"WTSUnRegisterSessionNotification".as_ptr().cast())
        {
            let unregister: FnWTSUnRegisterSessionNotification = std::mem::transmute(proc);
            unregister(hwnd);
        }

        cleanup_on_exit();
        if !SESSION.lock().unwrap().packages.is_empty() {
            return Err(std::io::Error::other("SVG restoration incomplete"));
        }
    }
    Ok(())
}

fn watch_registry_changes(hwnd_raw: usize) {
    let hwnd = hwnd_raw as HWND;
    let keys_to_watch = [
        PERSONALIZE,
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent",
        r"Software\Microsoft\Windows\DWM",
        r"Control Panel\Desktop",
    ];

    let mut opened_keys = Vec::new();
    let mut events: Vec<HANDLE> = Vec::new();

    unsafe {
        for subkey in &keys_to_watch {
            let wide_key = encode_wide(subkey);
            let mut hkey = std::ptr::null_mut();
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                wide_key.as_ptr(),
                0,
                KEY_NOTIFY,
                &mut hkey,
            ) == 0
            {
                let event = CreateEventW(std::ptr::null(), 0, 0, std::ptr::null());
                if !event.is_null() {
                    opened_keys.push(hkey);
                    events.push(event);
                } else {
                    RegCloseKey(hkey);
                }
            }
        }

        if events.is_empty() {
            return;
        }

        for i in 0..events.len() {
            RegNotifyChangeKeyValue(opened_keys[i], 1, REG_NOTIFY_CHANGE_LAST_SET, events[i], 1);
        }

        while RUNNING.load(Ordering::SeqCst) {
            let res = WaitForMultipleObjects(events.len() as u32, events.as_ptr(), 0, 1000);

            if res < WAIT_OBJECT_0 + events.len() as u32 {
                let idx = (res - WAIT_OBJECT_0) as usize;
                // Re-register notification for this key
                RegNotifyChangeKeyValue(
                    opened_keys[idx],
                    1,
                    REG_NOTIFY_CHANGE_LAST_SET,
                    events[idx],
                    1,
                );
                PostMessageW(hwnd, WM_REGISTRY_CHANGE, 0, 0);
            }
        }

        for hkey in opened_keys {
            RegCloseKey(hkey);
        }
        for ev in events {
            CloseHandle(ev);
        }
    }
}

pub fn apply_all_in_memory(config: &AppConfig, win_ver: WindowsVersion, theme: Theme) {
    if theme.high_contrast || !config.win32_enabled() {
        return;
    }
    let accent_h = theme.light.to_hsv().h;
    if config.colorize_menus {
        modify_sys_colors(accent_h);
    }
    modify_styles(
        accent_h,
        win_ver,
        config.colorize_menus,
        config.colorize_progress_bar,
        config.colorize_explorer_selection,
        config.colorize_desktop_selection,
        theme.apps_dark,
    );
}

fn apply_e11_if_needed(session: &mut Session, theme: Theme, verify: bool) -> bool {
    let palette = theme.palette();
    if !verify && session.palette == Some(palette) {
        return false;
    }
    let packages = find_e11_packages();
    if packages.is_empty() {
        session.palette = None;
        log_err!("No Explorer SVG packages found");
        return false;
    }
    session.palette = None;
    let mut count = 0;
    let mut all_applied = true;
    for pkg in packages {
        match apply_e11_colorization(std::slice::from_ref(&pkg), theme.light, theme.dark) {
            Ok(written) => {
                count += written;
                let applied = &mut session.packages;
                if !applied.iter().any(|p| p.images_dir == pkg.images_dir) {
                    applied.push(pkg);
                }
            }
            Err(e) => {
                all_applied = false;
                log_err!("[E11 SVG] {}: {e}", pkg.package_name);
            }
        }
    }
    if all_applied {
        session.palette = Some(palette);
    }
    if count > 0 {
        log_info!("[E11 SVG] Patched {} SVG glyph(s).", count);
    }
    count > 0
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_REGISTRY_CHANGE
        | WM_DWMCOLORIZATIONCOLORCHANGED
        | WM_DPICHANGED
        | WM_THEMECHANGED
        | WM_SETTINGCHANGE
        | WM_SYSCOLORCHANGE => {
            // Coalesce native theme reloads, including reloads with the same accent.
            // Ignore our own SetSysColors notification.
            if !RUNNING.load(Ordering::SeqCst)
                || (msg == WM_SYSCOLORCHANGE && IS_APPLYING.load(Ordering::SeqCst))
            {
                return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
            }
            if matches!(msg, WM_THEMECHANGED | WM_DPICHANGED | WM_SYSCOLORCHANGE) {
                PENDING_REFRESH.store(true, Ordering::SeqCst);
            }
            unsafe {
                SetTimer(hwnd, TIMER_TRAILING_CHECK, 50, None);
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_WTSSESSION_CHANGE => {
            if wparam == WTS_SESSION_UNLOCK {
                PENDING_REFRESH.store(true, Ordering::SeqCst);
                unsafe {
                    SetTimer(hwnd, TIMER_TRAILING_CHECK, 200, None);
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_TIMER => {
            if wparam == TIMER_STOP_CHECK {
                let signal = STOP_SIGNAL.load(Ordering::SeqCst) as HANDLE;
                if !signal.is_null() && unsafe { WaitForSingleObject(signal, 0) } == WAIT_OBJECT_0 {
                    RUNNING.store(false, Ordering::SeqCst);
                    unsafe {
                        PostQuitMessage(0);
                    }
                }
                return 0;
            }
            if wparam == TIMER_RETRY && !IS_APPLYING.load(Ordering::SeqCst) {
                unsafe {
                    KillTimer(hwnd, TIMER_RETRY);
                }
                sync_theme(hwnd, false, "retry", true);
            }
            if wparam == TIMER_VERIFY && !IS_APPLYING.load(Ordering::SeqCst) {
                sync_theme(hwnd, false, "verification", true);
            }
            if wparam == TIMER_TRAILING_CHECK && !IS_APPLYING.load(Ordering::SeqCst) {
                unsafe {
                    KillTimer(hwnd, TIMER_TRAILING_CHECK);
                }
                let force = PENDING_REFRESH.swap(false, Ordering::SeqCst);
                sync_theme(hwnd, force, "Windows", force);
            }
            0
        }
        WM_QUERYENDSESSION => 1,
        WM_ENDSESSION => {
            if wparam != 0 {
                RUNNING.store(false, Ordering::SeqCst);
                unsafe {
                    PostQuitMessage(0);
                }
            }
            0
        }
        WM_CLOSE | WM_DESTROY => {
            RUNNING.store(false, Ordering::SeqCst);
            unsafe {
                KillTimer(hwnd, TIMER_TRAILING_CHECK);
                PostQuitMessage(0);
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn sync_theme(hwnd: HWND, force: bool, source: &str, verify: bool) {
    let mut session = SESSION.lock().unwrap();
    if !RUNNING.load(Ordering::SeqCst) || IS_APPLYING.swap(true, Ordering::SeqCst) {
        return;
    }

    let config = match session.config.clone() {
        Some(c) => c,
        None => {
            IS_APPLYING.store(false, Ordering::SeqCst);
            return;
        }
    };
    let win_ver = detect_windows_version();

    let theme = Theme::read(config.custom_accent_hex.as_deref());
    let previous = session.theme.replace(theme);
    if needs_refresh(previous, theme, force) {
        log_info!("[Listener] {} theme: {:?}", source, theme);
        if theme.high_contrast {
            // Windows owns the high-contrast palette; don't write saved normal colors into it.
            crate::win32_theme::suspend_for_high_contrast();
        } else if previous.is_some_and(|old| old.apps_dark != theme.apps_dark || old.high_contrast)
        {
            crate::win32_theme::invalidate_bitmap_cache();
        }
        apply_all_in_memory(&config, win_ver, theme);
    }
    let mut refresh = false;
    if theme.high_contrast {
        restore_session_svg(&mut session);
    } else if config.colorize_e11_svg && win_ver >= WindowsVersion::Win11 {
        let published = apply_e11_if_needed(&mut session, theme, verify);
        refresh = previous.is_some_and(|old| {
            published || old.apps_dark != theme.apps_dark || old.system_dark != theme.system_dark
        });
        if session.palette.is_none() && source != "retry" {
            unsafe {
                SetTimer(hwnd, TIMER_RETRY, 5_000, None);
            }
        } else {
            unsafe {
                KillTimer(hwnd, TIMER_RETRY);
            }
        }
    }
    drop(session);
    if refresh {
        crate::system::refresh_explorer();
    }
    IS_APPLYING.store(false, Ordering::SeqCst);
}

fn needs_refresh(previous: Option<Theme>, current: Theme, force: bool) -> bool {
    force || previous != Some(current)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIGHT: Theme = Theme {
        apps_dark: false,
        system_dark: false,
        high_contrast: false,
        light: Rgb::new(0, 120, 212),
        dark: Rgb::new(76, 194, 255),
    };

    #[test]
    fn switches_without_accent_change() {
        for next in [
            Theme {
                apps_dark: true,
                ..LIGHT
            },
            Theme {
                system_dark: true,
                ..LIGHT
            },
            Theme {
                high_contrast: true,
                ..LIGHT
            },
        ] {
            assert!(needs_refresh(Some(LIGHT), next, false));
            assert!(needs_refresh(Some(next), LIGHT, false));
            assert_eq!(LIGHT.palette(), next.palette());
        }
    }

    #[test]
    fn unchanged_theme_only_refreshes_on_reload() {
        assert!(needs_refresh(None, LIGHT, false));
        assert!(!needs_refresh(Some(LIGHT), LIGHT, false));
        assert!(needs_refresh(Some(LIGHT), LIGHT, true));
    }

    #[test]
    fn dark_accent_alone_changes_svg_palette() {
        let next = Theme {
            dark: Rgb::new(42, 42, 42),
            ..LIGHT
        };
        assert_ne!(LIGHT.palette(), next.palette());
        assert!(needs_refresh(Some(LIGHT), next, false));
    }
}
