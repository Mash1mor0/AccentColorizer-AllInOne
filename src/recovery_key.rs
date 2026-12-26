//! Registry storage restricted to Administrators and SYSTEM.
use crate::color::encode_wide;
use crate::security::{SNAPSHOT_SECURITY, Sddl, descriptor_sddl, win_result};
use std::io;
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_INSUFFICIENT_BUFFER};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_SET_VALUE, KEY_WOW64_64KEY, REG_BINARY,
    REG_OPTION_VOLATILE, RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegFlushKey,
    RegGetKeySecurity, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
const KEY_ACL: &str = "O:BAD:P(A;;KA;;;SY)(A;;KA;;;BA)";
const READ_CONTROL: u32 = 0x0002_0000;

pub(crate) struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            RegCloseKey(self.0);
        }
    }
}

impl Key {
    pub(crate) fn open(path: &str, create: bool, volatile: bool) -> io::Result<Option<Self>> {
        let expected = Sddl::parse(KEY_ACL)?;
        let path = encode_wide(path);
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
                    if volatile { REG_OPTION_VOLATILE } else { 0 },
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
        if size == 0 || size > 1024 * 1024 {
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
                "Recovery journal does not have the expected Administrators/SYSTEM protection",
            ));
        }
        Ok(Some(key))
    }

    pub(crate) fn read(&self, name: &[u16], max: u32) -> io::Result<Option<Vec<u8>>> {
        assert_eq!(name.last(), Some(&0));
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
        if ty != REG_BINARY || size == 0 || size > max {
            return Err(io::Error::other("Invalid Recovery journal entry"));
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
            return Err(io::Error::other("Invalid Recovery journal entry type"));
        }
        data.truncate(size as usize);
        Ok(Some(data))
    }

    pub(crate) fn write(&self, name: &[u16], data: &[u8]) -> io::Result<()> {
        assert_eq!(name.last(), Some(&0));
        win_result(unsafe {
            RegSetValueExW(
                self.0,
                name.as_ptr(),
                0,
                REG_BINARY,
                data.as_ptr(),
                data.len().try_into().map_err(io::Error::other)?,
            )
        })
    }
    pub(crate) fn delete(&self, name: &[u16]) -> io::Result<()> {
        assert_eq!(name.last(), Some(&0));
        win_result(unsafe { RegDeleteValueW(self.0, name.as_ptr()) })
    }
    pub(crate) fn flush(&self) -> io::Result<()> {
        win_result(unsafe { RegFlushKey(self.0) })
    }
}
