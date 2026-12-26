use std::io;
use std::path::Path;
use std::process::{Command, Stdio};
use std::os::windows::process::CommandExt;
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, HANDLE, LUID,
};
use windows_sys::Win32::Security::Authorization::{
    GetNamedSecurityInfoW, SetEntriesInAclW, SetNamedSecurityInfoW, EXPLICIT_ACCESS_W,
    GRANT_ACCESS, NO_MULTIPLE_TRUSTEE, SE_FILE_OBJECT, TRUSTEE_IS_SID,
    TRUSTEE_IS_WELL_KNOWN_GROUP,
};
use windows_sys::Win32::Security::{
    AdjustTokenPrivileges, GetFileSecurityW, GetSecurityDescriptorControl, GetSecurityDescriptorDacl,
    GetSecurityDescriptorOwner, LookupPrivilegeValueW, DACL_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
    SE_DACL_PROTECTED,
    OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, SE_PRIVILEGE_ENABLED,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
    UNPROTECTED_DACL_SECURITY_INFORMATION,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use crate::color::encode_wide;

const SID_ADMINISTRATORS: &str = "S-1-5-32-544";
const SID_TRUSTED_INSTALLER: &str =
    "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464";

const GENERIC_ALL: u32 = 0x10000000;
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[link(name = "advapi32")]
unsafe extern "system" {
    fn ConvertStringSidToSidW(
        string_sid: *const u16,
        sid: *mut *mut std::ffi::c_void,
    ) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LocalFree(hmem: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
}

struct AutoSid(*mut std::ffi::c_void);

impl Drop for AutoSid {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                LocalFree(self.0);
            }
        }
    }
}

fn get_sid(sid_str: &str) -> Option<AutoSid> {
    let wide = encode_wide(sid_str);
    let mut psid: *mut std::ffi::c_void = std::ptr::null_mut();
    unsafe {
        if ConvertStringSidToSidW(wide.as_ptr(), &mut psid) != 0 && !psid.is_null() {
            Some(AutoSid(psid))
        } else {
            None
        }
    }
}

// Keep a descriptor obtained directly from Windows, not one loaded from an
// untrusted file. Audit/SACL information is intentionally not touched.
pub(crate) const SNAPSHOT_SECURITY: u32 = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;

pub(crate) struct OwnerDaclSnapshot {
    // A word buffer also supplies the alignment required by a descriptor.
    descriptor: Vec<u32>,
    #[cfg(test)]
    protected: bool,
}

impl OwnerDaclSnapshot {
    pub(crate) fn capture(path: &Path) -> io::Result<Self> {
        use std::os::windows::ffi::OsStrExt;
        let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut needed = 0;
        unsafe {
            GetFileSecurityW(
                name.as_ptr(), SNAPSHOT_SECURITY, std::ptr::null_mut(), 0, &mut needed,
            );
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32) || needed == 0 {
            return Err(error);
        }
        let mut descriptor = vec![0u32; (needed as usize).div_ceil(size_of::<u32>())];
        if unsafe {
            GetFileSecurityW(
                name.as_ptr(), SNAPSHOT_SECURITY, descriptor.as_mut_ptr().cast(), needed, &mut needed,
            )
        } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            #[cfg(test)]
            protected: descriptor_protected(descriptor.as_mut_ptr().cast())?,
            descriptor,
        })
    }

    #[cfg(test)]
    pub(crate) fn restore(&self, path: &Path) -> io::Result<()> {
        restore_descriptor(path, self.descriptor.as_ptr().cast_mut().cast(), self.protected)
    }

    pub(crate) fn to_sddl(&self) -> io::Result<String> {
        descriptor_sddl(self.descriptor.as_ptr().cast_mut().cast())
    }
}

pub(crate) fn restore_sddl(path: &Path, value: &str) -> io::Result<()> {
    let sddl = Sddl::parse(value)?;
    restore_descriptor(path, sddl.as_ptr(), descriptor_protected(sddl.as_ptr())?)
}

fn descriptor_protected(desc: PSECURITY_DESCRIPTOR) -> io::Result<bool> {
    let (mut control, mut revision) = (0, 0);
    if unsafe { GetSecurityDescriptorControl(desc, &mut control, &mut revision) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(control & SE_DACL_PROTECTED != 0)
}

fn restore_descriptor(path: &Path, desc: PSECURITY_DESCRIPTOR, protected: bool) -> io::Result<()> {
        use std::os::windows::ffi::OsStrExt;
        enable_security_privileges();
        let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let inheritance = if protected {
            PROTECTED_DACL_SECURITY_INFORMATION
        } else {
            UNPROTECTED_DACL_SECURITY_INFORMATION
        };
        let (mut owner, mut dacl) = (std::ptr::null_mut(), std::ptr::null_mut());
        let (mut owner_defaulted, mut dacl_present, mut dacl_defaulted) = (0, 0, 0);
        if unsafe { GetSecurityDescriptorOwner(desc, &mut owner, &mut owner_defaulted) } == 0
            || unsafe { GetSecurityDescriptorDacl(desc, &mut dacl_present, &mut dacl, &mut dacl_defaulted) } == 0
        {
            return Err(io::Error::last_os_error());
        }
        if owner.is_null() || dacl_present == 0 {
            return Err(io::Error::other("Snapshot is missing a file owner or DACL"));
        }
        let result = unsafe {
            SetNamedSecurityInfoW(
                name.as_ptr(), SE_FILE_OBJECT, SNAPSHOT_SECURITY | inheritance,
                owner, std::ptr::null_mut(), dacl, std::ptr::null_mut(),
            )
        };
        if result != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(result as i32));
        }
        Ok(())
}

/// Step 1: Enable required privileges in process token
fn enable_security_privileges() -> bool {
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        ) == 0
        {
            return false;
        }

        let priv_names = [
            "SeTakeOwnershipPrivilege\0",
            "SeRestorePrivilege\0",
            "SeBackupPrivilege\0",
            "SeSecurityPrivilege\0",
        ];

        for name in priv_names {
            let mut luid: LUID = std::mem::zeroed();
            let name_wide: Vec<u16> = name.encode_utf16().collect();
            if LookupPrivilegeValueW(std::ptr::null(), name_wide.as_ptr(), &mut luid) != 0 {
                let mut tp: TOKEN_PRIVILEGES = std::mem::zeroed();
                tp.PrivilegeCount = 1;
                tp.Privileges[0].Luid = luid;
                tp.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;

                AdjustTokenPrivileges(
                    token,
                    0,
                    &tp,
                    std::mem::size_of::<TOKEN_PRIVILEGES>() as u32,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                );
            }
        }

        CloseHandle(token);
        true
    }
}

/// Grant temporary rights to this directory only; do not change child owners
/// or add an inheritable ACE. The caller must have saved a durable snapshot.
pub(crate) fn grant_directory_admin(path: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    enable_security_privileges();
    let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let admin = get_sid(SID_ADMINISTRATORS).ok_or_else(|| io::Error::other("Cannot resolve Administrators SID"))?;
    let mut descriptor = std::ptr::null_mut();
    let mut old_acl = std::ptr::null_mut();
    let status = unsafe {
        GetNamedSecurityInfoW(name.as_ptr(), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(), std::ptr::null_mut(), &mut old_acl, std::ptr::null_mut(), &mut descriptor)
    };
    let _descriptor = AutoSid(descriptor);
    win_result(status)?;
    if old_acl.is_null() {
        return Err(io::Error::other("Refusing to change a directory with a null DACL"));
    }
    let mut access: EXPLICIT_ACCESS_W = unsafe { std::mem::zeroed() };
    access.grfAccessPermissions = GENERIC_ALL;
    access.grfAccessMode = GRANT_ACCESS;
    access.Trustee.MultipleTrusteeOperation = NO_MULTIPLE_TRUSTEE;
    access.Trustee.TrusteeForm = TRUSTEE_IS_SID;
    access.Trustee.TrusteeType = TRUSTEE_IS_WELL_KNOWN_GROUP;
    access.Trustee.ptstrName = admin.0.cast();
    let mut acl = std::ptr::null_mut();
    win_result(unsafe { SetEntriesInAclW(1, &access, old_acl, &mut acl) })?;
    let _acl = AutoSid(acl.cast());
    if acl.is_null() {
        return Err(io::Error::other("Got an empty administrators ACL"));
    }
    win_result(unsafe {
        SetNamedSecurityInfoW(name.as_ptr(), SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION,
            admin.0, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut())
    })?;
    win_result(unsafe {
        SetNamedSecurityInfoW(name.as_ptr(), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(), std::ptr::null_mut(), acl, std::ptr::null_mut())
    })
}

pub(crate) fn win_result(status: u32) -> io::Result<()> {
    if status == ERROR_SUCCESS { Ok(()) } else { Err(io::Error::from_raw_os_error(status as i32)) }
}

pub(crate) struct Sddl(AutoSid);

impl Sddl {
    pub(crate) fn parse(s: &str) -> io::Result<Self> {
        use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
        if s.contains('\0') {
            return Err(io::Error::other("Invalid NUL in SDDL"));
        }
        let mut descriptor = std::ptr::null_mut();
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                encode_wide(s).as_ptr(), 1, &mut descriptor, std::ptr::null_mut())
        } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(AutoSid(descriptor)))
    }

    pub(crate) fn as_ptr(&self) -> PSECURITY_DESCRIPTOR {
        self.0.0
    }
}

pub(crate) fn descriptor_sddl(desc: PSECURITY_DESCRIPTOR) -> io::Result<String> {
    use windows_sys::Win32::Security::Authorization::ConvertSecurityDescriptorToStringSecurityDescriptorW;
    let mut ptr = std::ptr::null_mut();
    if unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            desc, 1, SNAPSHOT_SECURITY, &mut ptr, std::ptr::null_mut())
    } == 0 {
        return Err(io::Error::last_os_error());
    }
    let _text = AutoSid(ptr.cast());
    // The successful API returns an allocated, NUL-terminated UTF-16 string.
    let mut len = 0;
    unsafe {
        while *ptr.add(len) != 0 {
            len += 1;
        }
        String::from_utf16(std::slice::from_raw_parts(ptr, len)).map_err(io::Error::other)
    }
}

/// Step 3: Restore ownership back to NT SERVICE\TrustedInstaller and reset DACL
pub fn restore_trusted_installer(path: &Path) -> Result<(), io::Error> {
    enable_security_privileges();

    let path_str = path.to_string_lossy().to_string();
    let path_wide = encode_wide(&path_str);

    let ti_sid = get_sid(SID_TRUSTED_INSTALLER).ok_or_else(|| {
        io::Error::other("Failed to resolve TrustedInstaller SID")
    })?;

    // 1. Native API: Set owner back to TrustedInstaller and reset DACL inheritance
    let owner_res = unsafe {
        SetNamedSecurityInfoW(
            path_wide.as_ptr() as *mut u16,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | UNPROTECTED_DACL_SECURITY_INFORMATION,
            ti_sid.0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };

    // 2. Extra insurance: icacls reset and setowner with SID string (language-independent)
    let _ = Command::new("icacls.exe")
        .args([&path_str, "/reset", "/C", "/Q"])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();

    let _ = Command::new("icacls.exe")
        .args([
            &path_str,
            "/setowner",
            &format!("*{}", SID_TRUSTED_INSTALLER),
            "/C",
            "/Q",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();

    // If SID form is rejected by some older Windows builds, try standard service name as fallback
    let _ = Command::new("icacls.exe")
        .args([
            &path_str,
            "/setowner",
            "NT SERVICE\\TrustedInstaller",
            "/C",
            "/Q",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();

    if owner_res != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(owner_res as i32));
    }

    Ok(())
}

/// Recursively restore TrustedInstaller ownership to directory and all files inside
pub fn restore_trusted_installer_recursive(dir: &Path) {
    if dir.is_dir()
        && let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                let _ = restore_trusted_installer(&p);
            }
        }
    let _ = restore_trusted_installer(dir);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_restores_original_inheritance_on_a_temporary_file() -> io::Result<()> {
        let path = std::env::temp_dir().join(format!("accent-acl-{}.txt", std::process::id()));
        let file = std::fs::OpenOptions::new().create_new(true).write(true).open(&path)?;
        drop(file);
        let result = (|| {
            let original = OwnerDaclSnapshot::capture(&path)?;
            let different = OwnerDaclSnapshot {
                descriptor: original.descriptor.clone(),
                protected: !original.protected,
            };
            different.restore(&path)?;
            let changed = OwnerDaclSnapshot::capture(&path)?;
            assert_ne!(original.protected, changed.protected);
            original.restore(&path)?;
            assert_eq!(original.descriptor, OwnerDaclSnapshot::capture(&path)?.descriptor);
            different.restore(&path)?;
            restore_sddl(&path, &original.to_sddl()?)?;
            let restored = OwnerDaclSnapshot::capture(&path)?;
            assert_eq!(original.protected, restored.protected);
            assert_eq!(original.descriptor, restored.descriptor);
            Ok(())
        })();
        let cleanup = std::fs::remove_file(&path);
        result.and(cleanup)
    }
}
