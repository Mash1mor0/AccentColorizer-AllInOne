//! Persistent Win32 defaults, separate from the per-logon undo journal.
//! One immutable original per logical resource; another Windows build/mode gets its own profile.
use super::{Colors, Key, LIMIT, Resource, encode_wide};
use std::collections::HashMap;
use std::io;
use std::sync::OnceLock;
use windows_sys::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
};

const PATH: &str = r"SOFTWARE\AccentColorizer-Win32-Default-v1";
type Data = (Colors, Vec<Vec<u8>>, HashMap<Resource, usize>);
const COMMON_DEFAULTS: &[u8] = include_bytes!("../../assets/Win32Defaults.bin");
static COMMON: OnceLock<Option<(Data, Data)>> = OnceLock::new();

fn decode_common(bytes: &[u8]) -> io::Result<(Data, Data)> {
    let invalid = || io::Error::other("Invalid bundled Win32 defaults");
    if bytes.get(..8) != Some(b"ACWDv2\0\0") {
        return Err(invalid());
    }
    let len = u32::from_le_bytes(
        bytes
            .get(8..12)
            .ok_or_else(invalid)?
            .try_into()
            .map_err(|_| invalid())?,
    ) as usize;
    let rest = bytes.get(12..).ok_or_else(invalid)?;
    let (light, dark) = rest.split_at_checked(len).ok_or_else(invalid)?;
    Ok((decode(light)?, decode(dark)?))
}

fn common_defaults(dark: bool) -> io::Result<&'static Data> {
    let value = COMMON
        .get_or_init(|| decode_common(COMMON_DEFAULTS).ok())
        .as_ref()
        .ok_or_else(|| io::Error::other("Invalid bundled Win32 defaults"))?;
    Ok(if dark { &value.1 } else { &value.0 })
}

fn compatible_original<'a>(common: &'a Data, resource: &Resource, local: &'a [u8]) -> &'a [u8] {
    // Class/part/state/property and dimensions must match. A build or theme can still use
    // a different raster of the same size, so never overwrite local pixels on that basis alone.
    common
        .2
        .get(resource)
        .and_then(|&i| common.1.get(i))
        .map(Vec::as_slice)
        .filter(|&pixels| pixels == local)
        .unwrap_or(local)
}

fn profile_id() -> io::Result<String> {
    let path = encode_wide(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
    let mut build = [0u16; 32];
    let mut len = size_of_val(&build) as u32;
    let mut ubr = 0u32;
    let mut ubr_len = size_of::<u32>() as u32;
    unsafe {
        crate::security::win_result(RegGetValueW(
            HKEY_LOCAL_MACHINE,
            path.as_ptr(),
            encode_wide("CurrentBuild").as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            build.as_mut_ptr().cast(),
            &mut len,
        ))?;
        crate::security::win_result(RegGetValueW(
            HKEY_LOCAL_MACHINE,
            path.as_ptr(),
            encode_wide("UBR").as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&raw mut ubr).cast(),
            &mut ubr_len,
        ))?;
    }
    let build = String::from_utf16_lossy(&build);
    let build = build.trim_end_matches('\0');
    if build.is_empty() || !build.bytes().all(|n| n.is_ascii_digit()) {
        return Err(io::Error::other("Invalid Windows build ID"));
    }
    let mode = if crate::theme::Theme::read(None).apps_dark {
        "dark"
    } else {
        "light"
    };
    Ok(format!("{build}.{ubr}-{mode}"))
}

fn decode(data: &[u8]) -> io::Result<Data> {
    let (value, used) = bincode::decode_from_slice::<Data, _>(
        data,
        bincode::config::standard().with_limit::<LIMIT>(),
    )
    .map_err(io::Error::other)?;
    if used != data.len()
        || value.0.iter().any(|&color| color > 0xFF_FFFF)
        || value.2.iter().any(|((class, _, _, _, w, h), index)| {
            class.is_empty()
                || class.contains('\0')
                || !value.1.get(*index).is_some_and(|bits| {
                    !bits.is_empty()
                        && w.checked_mul(*h).and_then(|n| n.checked_mul(4)) == Some(bits.len())
                })
        })
    {
        return Err(io::Error::other("Invalid Win32 defaults"));
    }
    Ok(value)
}

fn remember(data: &mut Data, resource: &Resource, bits: &[u8]) -> bool {
    if data.2.contains_key(resource) {
        return false;
    }
    let index = data.1.iter().position(|v| v == bits).unwrap_or_else(|| {
        data.1.push(bits.to_vec());
        data.1.len() - 1
    });
    data.2.insert(resource.clone(), index);
    true
}

pub(super) struct Reference {
    key: Key,
    name: Vec<u16>,
    data: Data,
    dirty: bool,
    dark: bool,
}
impl Reference {
    pub(super) fn load(_fallback: Option<Colors>) -> io::Result<Option<Self>> {
        let id = profile_id()?;
        let dark = id.ends_with("-dark");
        let name = encode_wide(&id);
        let seed =
            crate::settings::profile_path()?.with_file_name(format!("win32-default-{id}.bin"));
        let common = common_defaults(dark)?;
        let key = Key::open(PATH, true, false)?;
        let Some(key) = key else { return Ok(None) };
        if let Some(bytes) = key.read(&name, LIMIT as u32)? {
            return Ok(Some(Self {
                key,
                name,
                data: decode(&bytes)?,
                dirty: false,
                dark,
            }));
        }
        // Import a captured profile only when no protected copy exists. The file is bounded
        // and contains pixels/colors only; it cannot select a path or execute any command.
        let data = match std::fs::File::open(seed) {
            Ok(file) => {
                use std::io::Read;
                let mut bytes = Vec::new();
                file.take(LIMIT as u64 + 1).read_to_end(&mut bytes)?;
                if bytes.len() > LIMIT {
                    return Err(io::Error::other("Win32 default file too large"));
                }
                decode(&bytes)?
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                // One common standard palette; local resource originals are captured before
                // mutation rather than assuming every raster is identical on every build.
                (common.0, Vec::new(), HashMap::new())
            }
            Err(e) => return Err(e),
        };
        Ok(Some(Self {
            key,
            name,
            data,
            dirty: true,
            dark,
        }))
    }
    pub(super) fn colors(&self) -> Colors {
        self.data.0
    }
    pub(super) fn is_empty(&self) -> bool {
        self.data.2.is_empty()
    }
    pub(super) fn pixels(&self, resource: &Resource) -> Option<&[u8]> {
        self.data
            .2
            .get(resource)
            .and_then(|&i| self.data.1.get(i))
            .map(Vec::as_slice)
    }
    pub(super) fn remember(&mut self, resource: &Resource, bits: &[u8]) {
        let common = common_defaults(self.dark).expect("validated when reference is loaded");
        let original = compatible_original(common, resource, bits);
        self.dirty |= remember(&mut self.data, resource, original);
    }
    pub(super) fn persist(&self) -> io::Result<()> {
        if self.dirty {
            let data = bincode::encode_to_vec(&self.data, bincode::config::standard())
                .map_err(io::Error::other)?;
            if data.len() > LIMIT {
                return Err(io::Error::other("Win32 defaults too large"));
            }
            self.key.write(&self.name, &data)?;
            self.key.flush()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bundled_defaults_are_valid_and_do_not_override_different_local_rasters() {
        let common = common_defaults(false).unwrap();
        let dark = common_defaults(true).unwrap();
        assert_eq!(common.0, dark.0);
        assert_eq!(common.2.len(), 15013);
        assert_eq!(dark.2.len(), 14741);
        assert!(
            common
                .2
                .iter()
                .any(|(key, &i)| dark.2.get(key).is_some_and(|&j| common.1[i] != dark.1[j]))
        );
        assert_eq!(common.0[2], 0xD47800);
        assert_eq!(common.0[3], 0xCC6600);
        let (key, &index) = common.2.iter().next().unwrap();
        let original = &common.1[index];
        assert_eq!(compatible_original(common, key, original), original);
        let mut different = original.clone();
        different[0] ^= 0xFF;
        assert_eq!(compatible_original(common, key, &different), different);
    }

    #[test]
    fn original_is_retained_and_aliases_share_pixels() {
        let a = ("Desktop::ListView".into(), 1, 2, 2, 1, 1);
        let b = ("Desktop::ListView".into(), 1, 3, 2, 1, 1);
        let mut data = ([0xD47800; 5], Vec::new(), HashMap::new());
        assert!(remember(&mut data, &a, &[1, 2, 3, 4]));
        assert!(!remember(&mut data, &a, &[5, 6, 7, 8]));
        assert!(remember(&mut data, &b, &[1, 2, 3, 4]));
        assert_eq!(data.1.len(), 1);
        let bytes = bincode::encode_to_vec(&data, bincode::config::standard()).unwrap();
        let data = decode(&bytes).unwrap();
        assert_eq!(data.1[data.2[&a]], [1, 2, 3, 4]);
        assert_eq!(data.0, [0xD47800; 5]);
    }
    #[test]
    fn captured_profile_decodes_without_touching_windows() {
        let Some(path) = std::env::var_os("ACCENTCOLORIZER_TEST_REFERENCE") else {
            return;
        };
        let data = decode(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(data.0[2], 0xD47800);
        assert_eq!(data.0[3], 0xCC6600);
        assert!(data.2.keys().any(|key| key.0 == "Desktop::ListView"));
        assert!(data.2.keys().any(|key| key.0 == "Explorer::ListView"));
        println!(
            "Verified {} resources and {} distinct pixel arrays",
            data.2.len(),
            data.1.len()
        );
    }

    #[test]
    fn rejects_invalid_index_dimensions_and_trailing_bytes() {
        let r: Resource = ("Header".into(), 1, 2, 2, 2, 2);
        let data = ([0; 5], vec![vec![1, 2, 3, 4]], HashMap::from([(r, 0usize)]));
        assert!(
            decode(&bincode::encode_to_vec(&data, bincode::config::standard()).unwrap()).is_err()
        );
    }
}
