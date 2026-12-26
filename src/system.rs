use std::env;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, SYSTEMTIME, WAIT_OBJECT_0,
    WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, GetExitCodeProcess, OpenProcessToken, WaitForSingleObject,
};
use windows_sys::Win32::UI::Shell::{
    SEE_MASK_NOCLOSEPROCESS, SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify, SHELLEXECUTEINFOW,
    ShellExecuteExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, SendMessageTimeoutW};

use crate::color::encode_wide;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum WindowsVersion {
    WinVista,
    Win7,
    Win8,
    Win10,
    Win11,
}

#[repr(C)]
struct OsVersionInfoExW {
    os_version_info_size: u32,
    major_version: u32,
    minor_version: u32,
    build_number: u32,
    platform_id: u32,
    csd_version: [u16; 128],
    service_pack_major: u16,
    service_pack_minor: u16,
    suite_mask: u16,
    product_type: u8,
    reserved: u8,
}

type RtlGetVersionFn = unsafe extern "system" fn(*mut OsVersionInfoExW) -> i32;

pub fn detect_windows_version() -> WindowsVersion {
    unsafe {
        let ntdll = GetModuleHandleW(encode_wide("ntdll.dll").as_ptr());
        if !ntdll.is_null() {
            let proc = GetProcAddress(ntdll, c"RtlGetVersion".as_ptr().cast());
            if let Some(proc) = proc {
                let rtl_get_version: RtlGetVersionFn = std::mem::transmute(proc);
                let mut info: OsVersionInfoExW = std::mem::zeroed();
                info.os_version_info_size = std::mem::size_of::<OsVersionInfoExW>() as u32;
                if rtl_get_version(&mut info) == 0 {
                    if info.major_version >= 10 {
                        if info.build_number >= 22000 {
                            return WindowsVersion::Win11;
                        }
                        return WindowsVersion::Win10;
                    } else if info.major_version == 6 {
                        if info.minor_version == 2 || info.minor_version == 3 {
                            return WindowsVersion::Win8;
                        } else if info.minor_version == 1 {
                            return WindowsVersion::Win7;
                        }
                    }
                }
            }
        }
    }
    WindowsVersion::WinVista
}

pub fn is_elevated() -> bool {
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }

        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut ret_len: u32 = 0;
        let success = GetTokenInformation(
            token,
            TokenElevation,
            &mut elevation as *mut _ as *mut _,
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        );
        CloseHandle(token);

        success != 0 && elevation.TokenIsElevated != 0
    }
}

/// Returns None if the long-lived worker is still running at the observation
/// deadline. A finite mutation returns its actual exit code.
pub(crate) fn launch_worker(argument: &str, observe_ms: u32) -> std::io::Result<Option<u32>> {
    use std::os::windows::ffi::OsStrExt;
    let exe = env::current_exe()?;
    let exe: Vec<u16> = exe.as_os_str().encode_wide().chain([0]).collect();
    let argument = encode_wide(argument);
    let verb = encode_wide("runas");
    let mut request: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    request.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    request.fMask = SEE_MASK_NOCLOSEPROCESS;
    request.lpVerb = verb.as_ptr();
    request.lpFile = exe.as_ptr();
    request.lpParameters = argument.as_ptr();
    request.nShow = SW_HIDE;
    request.hwnd = std::ptr::null_mut::<std::ffi::c_void>() as HWND;
    if unsafe { ShellExecuteExW(&mut request) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    if request.hProcess.is_null() {
        return Err(std::io::Error::other(
            "Windows did not return a worker process handle",
        ));
    }
    let result = match unsafe { WaitForSingleObject(request.hProcess, observe_ms) } {
        WAIT_OBJECT_0 => {
            let mut exit = 0;
            if unsafe { GetExitCodeProcess(request.hProcess, &mut exit) } != 0 {
                Ok(Some(exit))
            } else {
                Err(std::io::Error::last_os_error())
            }
        }
        WAIT_TIMEOUT => Ok(None),
        _ => Err(std::io::Error::last_os_error()),
    };
    unsafe { CloseHandle(request.hProcess) };
    result
}

struct InstanceLock(HANDLE);

impl InstanceLock {
    fn acquire(name: &str) -> std::io::Result<Self> {
        let wide_name = encode_wide(name);
        let handle = unsafe { CreateMutexW(std::ptr::null(), 0, wide_name.as_ptr()) };
        let status = unsafe { GetLastError() };
        if handle.is_null() {
            return Err(std::io::Error::from_raw_os_error(status as i32));
        }
        let lock = Self(handle);
        if status == ERROR_ALREADY_EXISTS {
            return Err(std::io::Error::new(
                std::io::ErrorKind::WouldBlock,
                "another instance is active",
            ));
        }
        Ok(lock)
    }
}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        // The handle's lifetime, not thread ownership, is the exclusion.
        unsafe { CloseHandle(self.0) };
    }
}

pub(crate) struct OperationLock {
    _machine: InstanceLock,
    _legacy: InstanceLock,
}

impl OperationLock {
    pub(crate) fn acquire() -> std::io::Result<Self> {
        Self::with_name("ACCENTCOLORIZER_ALLINONE_MUTEX")
    }

    fn with_name(name: &str) -> std::io::Result<Self> {
        // Explorer resources are machine-wide. Retain the old session name
        // as well so a daemon from the previous release is detected locally.
        Ok(Self {
            _machine: InstanceLock::acquire(&format!(r"Global\{name}"))?,
            _legacy: InstanceLock::acquire(name)?,
        })
    }
}

pub fn restart_explorer() -> std::io::Result<()> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(GetShellWindow(), &mut pid);
    }
    if pid == 0 {
        return Err(std::io::Error::other("No desktop shell"));
    }
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    // Taskkill explorer.exe
    let status = Command::new("taskkill")
        .args([
            "/F",
            "/PID",
            &pid.to_string(),
            "/FI",
            "IMAGENAME eq explorer.exe",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if !status.success() {
        return Err(std::io::Error::other(format!("taskkill: {status}")));
    }

    // Small delay
    std::thread::sleep(std::time::Duration::from_millis(500));

    // Spawn new explorer.exe
    Command::new("explorer.exe")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    Ok(())
}

// Explorer can consume the Windows color event before the SVG directory is ready.
// Target its existing windows only, without rebroadcasting to our own listener.
pub(crate) fn refresh_explorer() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowExW, PostMessageW, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE, WM_THEMECHANGED,
    };
    let class = encode_wide("CabinetWClass");
    let setting = encode_wide("ImmersiveColorSet");
    let mut window = std::ptr::null_mut();
    let mut count = 0;
    unsafe {
        SHChangeNotify(
            SHCNE_ASSOCCHANGED as i32,
            SHCNF_IDLIST,
            std::ptr::null(),
            std::ptr::null(),
        );
        loop {
            window = FindWindowExW(
                std::ptr::null_mut(),
                window,
                class.as_ptr(),
                std::ptr::null(),
            );
            if window.is_null() {
                break;
            }
            SendMessageTimeoutW(
                window,
                WM_SETTINGCHANGE,
                0,
                setting.as_ptr() as isize,
                SMTO_ABORTIFHUNG,
                100,
                std::ptr::null_mut(),
            );
            if PostMessageW(window, WM_THEMECHANGED, 0, 0) != 0 {
                count += 1;
            }
        }
    }
    crate::log_info!("Explorer refresh requested for {count} window(s)");
}

pub fn broadcast_theme_refresh() {
    const HWND_BROADCAST: windows_sys::Win32::Foundation::HWND =
        0xFFFF as windows_sys::Win32::Foundation::HWND;
    const SMTO_ABORTIFHUNG: u32 = 0x0002;
    const WM_SETTINGCHANGE: u32 = 0x001A;
    const WM_THEMECHANGED: u32 = 0x031A;
    const WM_SYSCOLORCHANGE: u32 = 0x0015;

    unsafe {
        let mut result = 0usize;
        let immersive_param = encode_wide("ImmersiveColorSet");
        let theme_param = encode_wide("WindowsThemeElement");

        // 1. Notify Windows Shell of association/icon change
        SHChangeNotify(
            SHCNE_ASSOCCHANGED as i32,
            SHCNF_IDLIST,
            std::ptr::null(),
            std::ptr::null(),
        );

        // 2. Broadcast ImmersiveColorSet setting change
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            immersive_param.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            150,
            &mut result,
        );

        // 3. Broadcast WindowsThemeElement setting change
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            theme_param.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            150,
            &mut result,
        );

        // 4. Broadcast WM_THEMECHANGED to refresh visual styles & XAML resources
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_THEMECHANGED,
            0,
            0,
            SMTO_ABORTIFHUNG,
            150,
            &mut result,
        );

        // 5. Broadcast WM_SYSCOLORCHANGE
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SYSCOLORCHANGE,
            0,
            0,
            SMTO_ABORTIFHUNG,
            150,
            &mut result,
        );

        // 6. Invalidate desktop view so icon selection plates pick up the new style immediately
        let progman = windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW(
            encode_wide("Progman").as_ptr(),
            std::ptr::null(),
        );
        if !progman.is_null() {
            let def_view = windows_sys::Win32::UI::WindowsAndMessaging::FindWindowExW(
                progman,
                std::ptr::null_mut(),
                encode_wide("SHELLDLL_DefView").as_ptr(),
                std::ptr::null(),
            );
            if !def_view.is_null() {
                let list_view = windows_sys::Win32::UI::WindowsAndMessaging::FindWindowExW(
                    def_view,
                    std::ptr::null_mut(),
                    encode_wide("SysListView32").as_ptr(),
                    std::ptr::null(),
                );
                if !list_view.is_null() {
                    windows_sys::Win32::Graphics::Gdi::InvalidateRect(
                        list_view,
                        std::ptr::null(),
                        1,
                    );
                }
                windows_sys::Win32::Graphics::Gdi::InvalidateRect(def_view, std::ptr::null(), 1);
            }
        }
    }
}

pub fn get_timestamp() -> String {
    unsafe {
        let mut st: SYSTEMTIME = std::mem::zeroed();
        GetLocalTime(&mut st);
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
        )
    }
}

pub(crate) fn log_path() -> std::io::Result<PathBuf> {
    Ok(crate::settings::profile_path()?.with_file_name("AccentColorizer.log"))
}

pub(crate) fn log(level: &str, message: std::fmt::Arguments<'_>) {
    use std::io::Write;
    let line = format!(
        "[{}] [{level}] [{}] {message}",
        get_timestamp(),
        std::process::id()
    );
    let write = || -> std::io::Result<()> {
        let path = log_path()?;
        std::fs::create_dir_all(path.parent().unwrap())?;
        if path.metadata().is_ok_and(|m| m.len() >= 1024 * 1024) {
            std::fs::rename(&path, path.with_extension("old.log"))?;
        }
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?;
        writeln!(file, "{line}")
    };
    if let Err(e) = write() {
        eprintln!("{line} (log unavailable: {e})");
    }
}

#[macro_export]
macro_rules! log_info {
    ($($arg:tt)*) => {
        $crate::system::log("INFO", format_args!($($arg)*))
    };
}

#[macro_export]
macro_rules! log_err {
    ($($arg:tt)*) => {
        $crate::system::log("ERROR", format_args!($($arg)*))
    };
}

pub const CREATE_NO_WINDOW: u32 = 0x08000000;

pub fn get_exe_dir() -> PathBuf {
    if let Ok(exe_path) = env::current_exe()
        && let Some(parent) = exe_path.parent()
    {
        return parent.to_path_buf();
    }
    PathBuf::from(".")
}

fn command_result(step: &str, result: std::io::Result<Output>) -> Result<(), String> {
    let out = result.map_err(|e| format!("{step}: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let detail = if stderr.trim().is_empty() {
        stdout.trim()
    } else {
        stderr.trim()
    };
    if detail.is_empty() {
        Err(format!("{step} ({})", out.status))
    } else {
        Err(format!("{step} ({}): {detail}", out.status))
    }
}

pub(crate) fn setup_autostart_task(worker_argument: &str) -> Result<(), String> {
    let exe_path = env::current_exe().map_err(|e| format!("Cannot locate executable: {e}"))?;
    let exe_dir = exe_path
        .parent()
        .ok_or("Executable has no parent directory")?;
    let lnk_path = exe_dir.join("AccentColorizer.lnk");

    // Task Scheduler starts the private worker. The ordinary shortcut opens the GUI.
    let task_run = format!("\"{}\" {}", exe_path.display(), worker_argument);

    let sch_status = Command::new("schtasks.exe")
        .args([
            "/Create",
            "/TN",
            "AccentColorizer",
            "/TR",
            &task_run,
            "/SC",
            "ONLOGON",
            "/DELAY",
            "0000:30",
            "/RL",
            "HIGHEST",
            "/F",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output();

    command_result("Could not register the AccentColorizer task", sch_status)?;

    // 2. Create shortcut (.lnk) and remove battery/power restrictions from Task Scheduler
    let script = format!(
        r#"$ErrorActionPreference = 'Stop';
$ws = New-Object -ComObject WScript.Shell;
$s = $ws.CreateShortcut('{lnk}');
$s.TargetPath = '{exe}';
$s.Arguments = '';
$s.WorkingDirectory = '{dir}';
$s.Save();
try {{
    $ts = New-Object -ComObject Schedule.Service;
    $ts.Connect();
    $t = $ts.GetFolder('\').GetTask('AccentColorizer');
    $d = $t.Definition;
    $d.Settings.DisallowStartIfOnBatteries = $false;
    $d.Settings.StopIfGoingOnBatteries = $false;
    $d.Settings.ExecutionTimeLimit = 'PT0S';
    $null = $ts.GetFolder('\').RegisterTaskDefinition('AccentColorizer', $d, 6, $null, $null, $d.Principal.LogonType);
}} catch {{
    $null = Set-ScheduledTask -TaskName 'AccentColorizer' -Settings (New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit 0) -ErrorAction Stop;
}}
exit 0;"#,
        lnk = lnk_path.to_string_lossy().replace('\'', "''"),
        exe = exe_path.to_string_lossy().replace('\'', "''"),
        dir = exe_dir.to_string_lossy().replace('\'', "''"),
    );

    let result = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    command_result("Task registered but shortcut or power setup failed", result)
}

fn remove_shortcut(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Ok(()) => {
            log_info!("[Shortcut] Removed shortcut: {}", path.display());
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Could not remove shortcut {}: {e}", path.display())),
    }
}

fn task_already_missing(out: &Output) -> bool {
    // schtasks has no distinct exit code for this case. Keep the legacy
    // English/Russian recognition; unknown diagnoses remain visible errors.
    [&out.stderr, &out.stdout].iter().any(|bytes| {
        let message = String::from_utf8_lossy(bytes).to_lowercase();
        message.contains("cannot find") || message.contains("не удается найти")
    })
}

pub fn remove_autostart_task() -> Result<(), String> {
    let exe_path = env::current_exe().map_err(|e| format!("Cannot locate executable: {e}"))?;
    let exe_dir = exe_path
        .parent()
        .ok_or("Executable has no parent directory")?;
    let shortcut = remove_shortcut(&exe_dir.join("AccentColorizer.lnk"));

    let result = Command::new("schtasks.exe")
        .args(["/Delete", "/TN", "AccentColorizer", "/F"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    let task = match &result {
        Ok(out) if !out.status.success() && task_already_missing(out) => Ok(()),
        _ => command_result("Could not delete the AccentColorizer task", result),
    };

    match (shortcut, task) {
        (Err(a), Err(b)) => Err(format!("{a}; {b}")),
        (Err(e), _) | (_, Err(e)) => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod autostart_tests {
    use super::*;

    #[test]
    fn external_command_failure_is_not_success() {
        fn run(line: &str) -> std::io::Result<Output> {
            Command::new("cmd.exe")
                .args(["/d", "/c"])
                .raw_arg(line)
                .creation_flags(CREATE_NO_WINDOW)
                .output()
        }
        assert!(command_result("setup", run("exit /b 0")).is_ok());
        let message =
            command_result("setup", run("echo simulated failure & exit /b 7")).unwrap_err();
        assert!(
            message.contains("setup") && message.contains("simulated failure"),
            "{message}"
        );
        assert!(command_result("setup", run("exit /b 7")).is_err());
        assert!(command_result("setup", Err(std::io::ErrorKind::NotFound.into())).is_err());
    }

    #[test]
    fn shortcut_removal_distinguishes_missing_shortcut_from_failure() {
        let dir = env::temp_dir().join(format!("accentcolorizer-shortcut-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("AccentColorizer.lnk");
        assert!(remove_shortcut(&path).is_ok());
        std::fs::create_dir(&path).unwrap();
        assert!(remove_shortcut(&path).is_err());
        assert!(path.is_dir());
        std::fs::remove_dir(&path).unwrap();
        std::fs::write(&path, b"test").unwrap();
        assert!(remove_shortcut(&path).is_ok());
        assert!(!path.exists());
        std::fs::remove_dir(&dir).unwrap();
    }
}

#[cfg(test)]
mod instance_tests {
    use super::*;

    #[test]
    fn manual_and_background_operations_exclude_each_other() -> std::io::Result<()> {
        const CHILD_NAME: &str = "ACCENT_TEST_EXISTING_MUTEX";
        if let Ok(name) = env::var(CHILD_NAME) {
            assert!(matches!(OperationLock::with_name(&name),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock));
            return Ok(());
        }
        let name = format!("ACCENTCOLORIZER_TEST_{}", std::process::id());
        let legacy = InstanceLock::acquire(&name)?;
        assert!(matches!(OperationLock::with_name(&name),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock));
        drop(legacy);

        let current = OperationLock::with_name(&name)?;
        assert!(matches!(InstanceLock::acquire(&name),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock));
        let output = Command::new(env::current_exe()?)
            .args([
                "--exact",
                "system::instance_tests::manual_and_background_operations_exclude_each_other",
            ])
            .env(CHILD_NAME, &name)
            .creation_flags(0x08000000) // CREATE_NO_WINDOW
            .output()?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        drop(current);
        assert!(OperationLock::with_name(&name).is_ok());
        Ok(())
    }
}
