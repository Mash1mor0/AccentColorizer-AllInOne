//! Durable ACL recovery for the two directories whose permissions we change.
//! Never deserialize permissions from the executable folder or junction target.
use std::fs::{self, OpenOptions};
use std::io;
use std::os::windows::{
    ffi::OsStrExt,
    fs::{MetadataExt, OpenOptionsExt},
    io::AsRawHandle,
};
use std::path::Path;

use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_INSUFFICIENT_BUFFER};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    GetFileInformationByHandle,
};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_SET_VALUE, KEY_WOW64_64KEY, REG_BINARY,
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegFlushKey, RegGetKeySecurity, RegOpenKeyExW,
    RegQueryValueExW, RegSetValueExW,
};

use crate::color::encode_wide;
use crate::security::{
    self, OwnerDaclSnapshot, SNAPSHOT_SECURITY, Sddl, descriptor_sddl, win_result,
};

const KEY_PATH: &str = r"SOFTWARE\AccentColorizer-AllInOne-AclRecovery-v1";
const KEY_ACL: &str = "O:BAD:P(A;;KA;;;SY)(A;;KA;;;BA)";
const MAX_RECORD: u32 = 1024 * 1024;
const READ_CONTROL: u32 = 0x0002_0000;

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            RegCloseKey(self.0);
        }
    }
}

impl Key {
    fn open(create: bool) -> io::Result<Option<Self>> {
        let expected = Sddl::parse(KEY_ACL)?;
        let path = encode_wide(KEY_PATH);
        let mut handle = std::ptr::null_mut();
        let rights = KEY_QUERY_VALUE | KEY_SET_VALUE | KEY_WOW64_64KEY | READ_CONTROL;
        let status = unsafe {
            if create {
                let attributes = SECURITY_ATTRIBUTES {
                    nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                    lpSecurityDescriptor: expected.as_ptr(),
                    bInheritHandle: 0,
                };
                RegCreateKeyExW(
                    HKEY_LOCAL_MACHINE,
                    path.as_ptr(),
                    0,
                    std::ptr::null(),
                    0,
                    rights,
                    &attributes,
                    &mut handle,
                    std::ptr::null_mut(),
                )
            } else {
                RegOpenKeyExW(HKEY_LOCAL_MACHINE, path.as_ptr(), 0, rights, &mut handle)
            }
        };
        if !create && status == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        win_result(status)?;
        let key = Self(handle);
        let mut size = 0;
        let status =
            unsafe { RegGetKeySecurity(key.0, SNAPSHOT_SECURITY, std::ptr::null_mut(), &mut size) };
        if status != ERROR_INSUFFICIENT_BUFFER {
            return Err(io::Error::other("Cannot inspect journal permissions"));
        }
        if size == 0 || size > MAX_RECORD {
            return Err(io::Error::other(
                "Invalid journal security descriptor length",
            ));
        }
        let mut words = vec![0u32; (size as usize).div_ceil(size_of::<u32>())];
        win_result(unsafe {
            RegGetKeySecurity(
                key.0,
                SNAPSHOT_SECURITY,
                words.as_mut_ptr().cast(),
                &mut size,
            )
        })?;
        if descriptor_sddl(words.as_mut_ptr().cast())? != descriptor_sddl(expected.as_ptr())? {
            return Err(io::Error::other(
                "ACL journal does not have the expected Administrators/SYSTEM protection",
            ));
        }
        Ok(Some(key))
    }

    fn read(&self, name: &[u16]) -> io::Result<Option<Vec<u8>>> {
        let (mut size, mut ty) = (0, 0);
        let status = unsafe {
            RegQueryValueExW(
                self.0,
                name.as_ptr(),
                std::ptr::null(),
                &mut ty,
                std::ptr::null_mut(),
                &mut size,
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        win_result(status)?;
        if ty != REG_BINARY || size == 0 || size > MAX_RECORD {
            return Err(io::Error::other("Invalid ACL journal entry"));
        }
        let mut data = vec![0; size as usize];
        win_result(unsafe {
            RegQueryValueExW(
                self.0,
                name.as_ptr(),
                std::ptr::null(),
                &mut ty,
                data.as_mut_ptr(),
                &mut size,
            )
        })?;
        if ty != REG_BINARY {
            return Err(io::Error::other("Invalid ACL journal entry type"));
        }
        data.truncate(size as usize);
        Ok(Some(data))
    }
}

fn value_name(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

fn directory_id(path: &Path) -> io::Result<String> {
    // Never apply a saved descriptor to a link, a replaced directory, or a path
    // with a reparse ancestor. The identity is unchanged by our directory rename.
    for part in path.ancestors() {
        let meta = fs::symlink_metadata(part)?;
        if !meta.is_dir() || meta.file_attributes() & 0x400 != 0 {
            return Err(io::Error::other(format!(
                "Not a plain directory: {}",
                part.display()
            )));
        }
    }
    let file = OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if info.dwFileAttributes & 0x400 != 0 {
        return Err(io::Error::other("Opened directory is a reparse point"));
    }
    Ok(format!(
        "{:08x}:{:08x}{:08x}:{:08x}{:08x}",
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
        info.ftCreationTime.dwHighDateTime,
        info.ftCreationTime.dwLowDateTime
    ))
}

pub(crate) struct Entry {
    parent_id: String,
    original_id: String,
    parent_acl: String,
    original_acl: String,
}

impl Entry {
    fn capture(parent: &Path, original: &Path) -> io::Result<Self> {
        Ok(Self {
            parent_id: directory_id(parent)?,
            original_id: directory_id(original)?,
            parent_acl: OwnerDaclSnapshot::capture(parent)?.to_sddl()?,
            original_acl: OwnerDaclSnapshot::capture(original)?.to_sddl()?,
        })
    }

    fn encode(&self) -> String {
        format!(
            "1\n{}\n{}\n{}\n{}",
            self.parent_id, self.original_id, self.parent_acl, self.original_acl
        )
    }

    fn decode(bytes: &[u8]) -> io::Result<Self> {
        let decoded = std::str::from_utf8(bytes).map_err(io::Error::other)?;
        let mut lines = decoded.split('\n');
        match (
            lines.next(),
            lines.next(),
            lines.next(),
            lines.next(),
            lines.next(),
            lines.next(),
        ) {
            (Some("1"), Some(p), Some(o), Some(pa), Some(oa), None)
                if [p, o, pa, oa]
                    .iter()
                    .all(|s| !s.is_empty() && !s.contains('\0')) =>
            {
                Ok(Self {
                    parent_id: p.into(),
                    original_id: o.into(),
                    parent_acl: pa.into(),
                    original_acl: oa.into(),
                })
            }
            _ => Err(io::Error::other("Invalid ACL journal entry")),
        }
    }

    pub(crate) fn save(parent: &Path, original: &Path) -> io::Result<()> {
        let entry = Self::capture(parent, original)?;
        let key =
            Key::open(true)?.ok_or_else(|| io::Error::other("ACL journal key unavailable"))?;
        let name = value_name(parent);
        if key.read(&name)?.is_some() {
            return Err(io::Error::other(
                "ACL recovery already pending; run revert first",
            ));
        }
        let data = entry.encode();
        if data.len() > MAX_RECORD as usize {
            return Err(io::Error::other("ACL journal entry is too large"));
        }
        win_result(unsafe {
            RegSetValueExW(
                key.0,
                name.as_ptr(),
                0,
                REG_BINARY,
                data.as_ptr(),
                data.len() as u32,
            )
        })?;
        win_result(unsafe { RegFlushKey(key.0) })
    }

    pub(crate) fn load(parent: &Path) -> io::Result<Option<Self>> {
        let Some(key) = Key::open(false)? else {
            return Ok(None);
        };
        key.read(&value_name(parent))?
            .as_deref()
            .map(Self::decode)
            .transpose()
    }

    pub(crate) fn verify(&self, parent: &Path, original: &Path) -> io::Result<()> {
        if directory_id(parent)? != self.parent_id || directory_id(original)? != self.original_id {
            return Err(io::Error::other(
                "ACL journal does not match these directories",
            ));
        }
        // Validate both before mutating either of the directories.
        let _ = Sddl::parse(&self.parent_acl)?;
        let _ = Sddl::parse(&self.original_acl)?;
        Ok(())
    }

    pub(crate) fn restore(&self, parent: &Path, original: &Path) -> io::Result<()> {
        self.verify(parent, original)?;
        security::restore_sddl(original, &self.original_acl)?;
        security::restore_sddl(parent, &self.parent_acl)?;
        let key =
            Key::open(false)?.ok_or_else(|| io::Error::other("ACL journal key disappeared"))?;
        win_result(unsafe { RegDeleteValueW(key.0, value_name(parent).as_ptr()) })?;
        win_result(unsafe { RegFlushKey(key.0) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_round_trips_and_rejects_a_different_directory() -> io::Result<()> {
        let tmp = std::env::temp_dir().join(format!("accent-acl-id-{}", std::process::id()));
        fs::create_dir(&tmp)?;
        let source = tmp.join("source");
        let renamed = tmp.join("renamed");
        fs::create_dir(&source)?;
        let entry = Entry::capture(&tmp, &source)?;
        let decoded = Entry::decode(entry.encode().as_bytes())?;
        fs::rename(&source, &renamed)?;
        fs::create_dir(&source)?;
        assert!(decoded.verify(&tmp, &source).is_err());
        decoded.verify(&tmp, &renamed)?;
        assert!(Entry::decode(b"1\npartial").is_err());
        fs::remove_dir(source)?;
        fs::remove_dir(renamed)?;
        fs::remove_dir(tmp)
    }
}
