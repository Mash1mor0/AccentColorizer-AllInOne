//! Commit a whole recovery snapshot before touching shared theme pixels.
//! Reopen by logical resource ID. GDI handles are not persistent identities.
use super::*;
use crate::recovery_key::Key;
#[path = "reference.rs"]
mod reference;
use reference::Reference;
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::Security::{
    GetTokenInformation, TOKEN_QUERY, TOKEN_STATISTICS, TokenStatistics,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

const PATH: &str = r"SOFTWARE\AccentColorizer-Win32-v1";
const LIMIT: usize = 32 * 1024 * 1024;
type Resource = (String, i32, i32, i32, usize, usize);
// Before a repeated apply can finish, either the previous or the next
// pixels may be present. Both must lead back to the first original.
type Change<T> = (T, T, T); // original, previous, next
type Snapshot = (Option<Change<Colors>>, HashMap<Resource, Change<Vec<u8>>>);

fn logon_name() -> io::Result<Vec<u16>> {
    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut info: TOKEN_STATISTICS = std::mem::zeroed();
        let mut size = 0;
        let ok = GetTokenInformation(
            token,
            TokenStatistics,
            (&raw mut info).cast(),
            size_of::<TOKEN_STATISTICS>() as u32,
            &mut size,
        );
        let error = io::Error::last_os_error();
        CloseHandle(token);
        if ok == 0 {
            return Err(error);
        }
        let id = info.AuthenticationId;
        Ok(encode_wide(&format!(
            "{:08x}{:08x}",
            id.HighPart, id.LowPart
        )))
    }
}
fn decode(data: &[u8]) -> io::Result<Snapshot> {
    let (snapshot, used) = bincode::decode_from_slice::<Snapshot, _>(
        data,
        bincode::config::standard().with_limit::<LIMIT>(),
    )
    .map_err(io::Error::other)?;
    if used != data.len()
        || snapshot.1.iter().any(|((_, _, _, _, w, h), (a, b, c))| {
            w.checked_mul(*h).and_then(|n| n.checked_mul(4)) != Some(a.len())
                || a.is_empty()
                || a.len() != b.len()
                || b.len() != c.len()
        })
    {
        return Err(io::Error::other("Invalid Win32 snapshot"));
    }
    Ok(snapshot)
}

pub(super) struct Batch {
    key: Key,
    name: Vec<u16>,
    snapshot: Snapshot,
    pending: HashMap<usize, Resource>,
    set_colors: bool,
    defaults: Reference,
    capture_only: bool,
    restore_reference: bool,
}
fn current() -> Colors {
    SYS_ELEMENTS.map(|el| unsafe { GetSysColor(el as i32) })
}
fn set_colors(colors: Colors) -> io::Result<()> {
    if current() != colors
        && unsafe {
            SetSysColors(
                SYS_ELEMENTS.len() as i32,
                SYS_ELEMENTS.as_ptr().cast(),
                colors.as_ptr(),
            )
        } == 0
    {
        return Err(io::Error::other("SetSysColors failed"));
    }
    Ok(())
}
fn baseline(saved: Option<Change<Colors>>, now: Colors) -> Colors {
    let Some((original, previous, next)) = saved else {
        return now;
    };
    std::array::from_fn(|i| {
        if now[i] == previous[i] || now[i] == next[i] {
            original[i]
        } else {
            now[i]
        }
    })
}
fn pixels(hbm: HBITMAP) -> io::Result<(usize, usize, Vec<u8>)> {
    unsafe {
        let mut bm: BITMAP = std::mem::zeroed();
        if GetObjectW(hbm, size_of::<BITMAP>() as i32, (&raw mut bm).cast()) == 0
            || bm.bmBitsPixel != 32
            || bm.bmWidth <= 0
            || bm.bmHeight <= 0
        {
            return Err(io::Error::other("Unsupported theme bitmap"));
        }
        let (w, h) = (bm.bmWidth as usize, bm.bmHeight as usize);
        let n = w
            .checked_mul(h)
            .and_then(|n| n.checked_mul(4))
            .filter(|n| *n <= LIMIT)
            .ok_or_else(|| io::Error::other("Oversized theme bitmap"))?;
        let mut bits = vec![0; n];
        if GetBitmapBits(hbm, n as i32, bits.as_mut_ptr().cast()) != n as i32 {
            return Err(io::Error::other("Incomplete bitmap read"));
        }
        Ok((w, h, bits))
    }
}
fn bitmap(theme: HTHEME, part: i32, state: i32, prop: i32) -> Option<HBITMAP> {
    let mut h = std::ptr::null_mut();
    (unsafe { GetThemeBitmap(theme, part, state, prop, GBF_DIRECT, &mut h) } == 0 && !h.is_null())
        .then_some(h)
}
fn original_pixels<'a>(saved: Option<&'a Change<Vec<u8>>>, now: &'a [u8]) -> &'a [u8] {
    match saved {
        Some((original, prev, next)) if now == prev || now == next => original,
        _ => now,
    }
}
impl ThemeSession<'_> {
    pub(super) fn edit(
        &mut self,
        part: i32,
        state: i32,
        prop: i32,
        edit: impl FnOnce(&mut [u8], usize, usize),
    ) {
        let Some(hbm) = bitmap(self.theme, part, state, prop) else {
            return;
        };
        if let Some(key) = self.batch.pending.get(&(hbm as usize)) {
            if !self.batch.restore_reference {
                let (_, _, bits) = self.batch.snapshot.1.get_mut(key).unwrap();
                edit(bits, key.4, key.5);
            }
            return;
        }
        let Ok((w, h, now)) = pixels(hbm) else { return };
        let key = (self.class_name.clone(), part, state, prop, w, h);
        if self.batch.restore_reference {
            // Explicit Reset restores the captured BGRA bytes, including alpha and geometry.
            // Never fabricate a default for a missing/mismatched resource.
            if let Some(original) = self.batch.defaults.pixels(&key)
                && original != now
            {
                let original = original.to_vec();
                self.batch.pending.insert(hbm as usize, key.clone());
                self.batch
                    .snapshot
                    .1
                    .insert(key, (original.clone(), now, original));
            }
            return;
        }
        // A persistent default is never replaced by already recolored pixels.
        let prior = original_pixels(self.batch.snapshot.1.get(&key), &now);
        self.batch.defaults.remember(&key, prior);
        if self.batch.capture_only {
            return;
        }
        let original = self.batch.defaults.pixels(&key).unwrap_or(prior).to_vec();
        let mut next = original.clone();
        edit(&mut next, w, h);
        if next == now {
            return;
        }
        self.batch.pending.insert(hbm as usize, key.clone());
        self.batch.snapshot.1.insert(key, (original, now, next));
    }
}

impl Batch {
    pub(super) fn load() -> io::Result<Self> {
        let name = logon_name()?;
        let key = Key::open(PATH, true, true)?
            .ok_or_else(|| io::Error::other("Missing Win32 journal"))?;
        let snapshot = key
            .read(&name, LIMIT as u32)?
            .as_deref()
            .map(decode)
            .transpose()?
            .unwrap_or_default();
        let colors = baseline(snapshot.0, current());
        let defaults = Reference::load(Some(colors))?
            .ok_or_else(|| io::Error::other("Missing Win32 defaults"))?;
        Ok(Self {
            key,
            name,
            snapshot,
            pending: HashMap::new(),
            set_colors: false,
            defaults,
            capture_only: false,
            restore_reference: false,
        })
    }
    pub(super) fn needs_capture(&self) -> bool {
        self.defaults.is_empty()
    }
    pub(super) fn capture_only(&mut self, enabled: bool) {
        self.capture_only = enabled;
    }
    pub(super) fn colors(&mut self, hue: f64) {
        let now = current();
        let original = self.defaults.colors();
        self.snapshot.0 = Some((original, now, recolored(original, hue)));
        self.set_colors = true;
    }
    pub(super) fn commit(&self) -> io::Result<()> {
        // Persist the immutable baseline before committing any session journal or changing pixels.
        self.defaults.persist()?;
        if self.pending.is_empty() && !self.set_colors {
            return Ok(());
        }
        let data = bincode::encode_to_vec(&self.snapshot, bincode::config::standard())
            .map_err(io::Error::other)?;
        if data.len() > LIMIT {
            return Err(io::Error::other("Win32 snapshot too large"));
        }
        self.key.write(&self.name, &data)?;
        if self.set_colors
            && let Some((_, now, next)) = self.snapshot.0
        {
            let actual = current();
            if actual != now && actual != next {
                return Err(io::Error::other(
                    "System colors changed during Win32 operation",
                ));
            }
            set_colors(next)?;
        }
        for key in self.pending.values() {
            write(key, &self.snapshot.1[key], false)?;
        }
        crate::log_info!(
            "Win32 snapshot: {} bitmaps, {} bytes",
            self.snapshot.1.len(),
            data.len()
        );
        Ok(())
    }
}
fn write(key: &Resource, change: &Change<Vec<u8>>, restore: bool) -> io::Result<bool> {
    let (class, part, state, prop, w, h) = key;
    let theme = unsafe { OpenThemeData(std::ptr::null_mut(), encode_wide(class).as_ptr()) };
    if theme == 0 {
        return Err(io::Error::other(format!("Cannot open {class}")));
    }
    let result = (|| {
        let hbm = bitmap(theme, *part, *state, *prop)
            .ok_or_else(|| io::Error::other(format!("Missing {key:?}")))?;
        let (width, height, now) = pixels(hbm)?;
        if (width, height) != (*w, *h) {
            return if restore {
                Ok(false)
            } else {
                Err(io::Error::other(format!(
                    "Win32 dimensions changed for {key:?}"
                )))
            };
        }
        let target = if restore {
            original_pixels(Some(change), &now)
        } else if now == change.1 || now == change.2 {
            &change.2
        } else {
            return Err(io::Error::other(format!(
                "Win32 pixels changed during operation for {key:?}"
            )));
        };
        if target == now {
            return Ok(false);
        }
        if unsafe { SetBitmapBits(hbm, target.len() as u32, target.as_ptr().cast()) }
            != target.len() as i32
            || pixels(hbm)?.2 != target
        {
            return Err(io::Error::other(format!("Win32 write failed for {key:?}")));
        }
        Ok(true)
    })();
    unsafe { CloseThemeData(theme) };
    result
}
pub fn restore() -> io::Result<bool> {
    let name = logon_name()?;
    let Some(key) = Key::open(PATH, false, true)? else {
        return Ok(false);
    };
    let Some(data) = key.read(&name, LIMIT as u32)? else {
        return Ok(false);
    };
    let (colors, images) = decode(&data)?;
    if crate::theme::high_contrast() {
        return Err(io::Error::other(
            "Win32 recovery deferred during high contrast",
        ));
    }
    init_dark_mode();
    let mut result = Ok(());
    let mut count = 0;
    for (id, change) in &images {
        match write(id, change, true) {
            Ok(true) => count += 1,
            Ok(false) => (),
            Err(e) => result = Err(e),
        }
    }
    if colors.is_some() {
        set_colors(baseline(colors, current()))?
    }
    crate::log_info!("Win32 restored {count}/{} recorded bitmaps", images.len());
    result?;
    key.delete(&name)?;
    Ok(true)
}

// Explicit Restore uses all captured defaults, even if an old app left changes behind
// without a session journal. The background stop still restores only its journal.
pub fn restore_defaults() -> io::Result<bool> {
    if crate::theme::high_contrast() {
        return Err(io::Error::other(
            "Win32 restore deferred during high contrast",
        ));
    }
    let restored = restore()?;
    if let Some(defaults) = Reference::load(None)? {
        init_dark_mode();
        let name = logon_name()?;
        let key = Key::open(PATH, true, true)?
            .ok_or_else(|| io::Error::other("Missing Win32 journal"))?;
        let colors = defaults.colors();
        let mut batch = Batch {
            key,
            name,
            snapshot: (Some((colors, current(), colors)), HashMap::new()),
            pending: HashMap::new(),
            set_colors: true,
            defaults,
            capture_only: false,
            restore_reference: true,
        };
        visit_all_styles(&mut batch, 0.0, crate::system::detect_windows_version());
        batch.commit()?;
        // If a write failed the temporary recovery journal remains available for retry.
        batch.key.delete(&batch.name)?;
        return Ok(true);
    }
    Ok(restored)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_survives_repeated_apply_and_partial_writes() {
        let first = (vec![0, 1, 2, 255], vec![0, 1, 2, 255], vec![4, 5, 6, 0]);
        let second = (
            original_pixels(Some(&first), &first.2).to_vec(),
            first.2.clone(),
            vec![7, 8, 9, 76],
        );
        let key = ("Desktop::ListView".into(), 1, 3, 2, 1, 1);
        let snapshot: Snapshot = (
            Some(([1; 5], [2; 5], [3; 5])),
            HashMap::from([(key.clone(), second.clone())]),
        );
        let bytes = bincode::encode_to_vec(snapshot, bincode::config::standard()).unwrap();
        let (colors, images) = decode(&bytes).unwrap();
        let saved = images.get(&key);
        for current in [&second.1, &second.2] {
            assert_eq!(original_pixels(saved, current), first.0);
        }
        assert_eq!(baseline(colors, [1, 2, 3, 4, 5]), [1, 1, 1, 4, 5]);
        let external = [7, 8, 9, 255];
        assert_eq!(original_pixels(saved, &external), external);
        assert!(decode(&bytes[..bytes.len() - 1]).is_err());
    }

    #[test]
    fn reject_mismatched_pixel_dimensions() {
        let key = ("ItemsView".into(), 1, 3, 2, 7, 7);
        let bad: Snapshot = (
            None,
            HashMap::from([(key, (vec![0; 4], vec![1; 4], vec![2; 4]))]),
        );
        assert!(
            decode(&bincode::encode_to_vec(bad, bincode::config::standard()).unwrap()).is_err()
        );
    }
}
