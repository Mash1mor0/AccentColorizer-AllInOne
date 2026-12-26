use super::*;

pub fn create_junction(junction: &Path, target: &Path) -> io::Result<()> {
    let junction_str = junction.to_string_lossy();
    let target_str = target.to_string_lossy();
    let status = Command::new("cmd.exe")
        .args(["/C", "mklink", "/J", &junction_str, &target_str])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "mklink /J failed with exit code: {:?}",
            status.code()
        )))
    }
}

fn check_junction(pkg: &DiscoveredPackage) -> Result<(), String> {
    let target = fs::canonicalize(&pkg.contrast_standard_dir).map_err(|e| e.to_string())?;
    if target != fs::canonicalize(local_storage(pkg)).map_err(|e| e.to_string())? {
        return Err(format!("Unexpected junction target: {}", target.display()));
    }
    Ok(())
}

pub(super) fn target_record(pkg: &DiscoveredPackage) -> PathBuf {
    pkg.images_dir
        .join("contrast-standard.accentcolorizer-target")
}

pub(super) fn read_target_record(pkg: &DiscoveredPackage) -> Result<Option<PathBuf>, String> {
    let path = target_record(pkg);
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_file() && !is_reparse_point(&path) && meta.len() <= 128 * 1024 => {}
        Ok(_) => return Err(format!("Invalid junction record: {}", path.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Cannot inspect {}: {e}", path.display())),
    }
    let target = PathBuf::from(fs::read_to_string(&path).map_err(|e| e.to_string())?);
    if !target.is_absolute() {
        return Err(format!("Invalid junction target in {}", path.display()));
    }
    Ok(Some(target))
}

pub(super) fn record_target(pkg: &DiscoveredPackage, target: &Path) -> Result<(), String> {
    let path = target_record(pkg);
    let value = target
        .to_str()
        .ok_or("Cannot record a non-Unicode junction path")?;
    if !target.is_absolute() {
        return Err("Cannot record a relative junction path".into());
    }
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|e| format!("Cannot create {}: {e}", path.display()))?;
    if let Err(error) = file
        .write_all(value.as_bytes())
        .and_then(|()| file.sync_all())
    {
        drop(file);
        if let Err(cleanup) = fs::remove_file(&path) {
            return Err(format!(
                "Cannot record {}: {error}; cleanup failed: {cleanup}",
                path.display()
            ));
        }
        return Err(format!("Cannot record {}: {error}", path.display()));
    }
    Ok(())
}

// Windows may return a junction target with a verbatim path prefix.
pub(super) fn normal_dos_path(path: &Path) -> &Path {
    use std::path::{Component, Prefix};
    match path.components().next() {
        Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::VerbatimDisk(_)) => path
            .to_str()
            .and_then(|value| value.strip_prefix(r"\\?\"))
            .map_or(path, Path::new),
        _ => path,
    }
}

pub(super) fn restore_target(pkg: &DiscoveredPackage) -> Result<PathBuf, String> {
    match read_target_record(pkg)? {
        Some(expected) => {
            let actual = fs::read_link(&pkg.contrast_standard_dir)
                .map_err(|e| format!("Cannot read {}: {e}", pkg.contrast_standard_dir.display()))?;
            if normal_dos_path(&actual) != normal_dos_path(&expected) {
                return Err(format!("Unexpected junction target: {}", actual.display()));
            }
            Ok(expected)
        }
        None => {
            // Legacy installations can only be identified while their original target
            // still resolves to this executable's storage directory.
            check_junction(pkg).map_err(|e| {
                format!(
                    "Legacy junction: run recovery from the original installation directory. {e}"
                )
            })?;
            Ok(local_storage(pkg))
        }
    }
}

pub fn ensure_junction_setup(pkg: &DiscoveredPackage) -> Result<PathBuf, String> {
    let storage = local_storage(pkg);
    let live = &pkg.contrast_standard_dir;
    let original = &pkg.genuine_orig_dir;
    let linked = is_reparse_point(live);
    if is_reparse_point(original) || (linked && !original.is_dir()) {
        return Err(format!(
            "Missing or invalid original: {}",
            original.display()
        ));
    }
    if linked {
        check_junction(pkg)?;
        if read_target_record(pkg)?.is_none() {
            let target = fs::read_link(live).map_err(|e| e.to_string())?;
            record_target(pkg, normal_dos_path(&target))?;
        } else {
            restore_target(pkg)?;
        }
    } else if live.exists() && original.exists() {
        return Err(format!(
            "Both original and active folders exist. Preserving both: {}",
            live.display()
        ));
    } else if read_target_record(pkg)?.is_some() {
        return Err(format!(
            "An incomplete change exists in {}. Run revert first.",
            pkg.images_dir.display()
        ));
    }

    if !storage.is_dir() || is_reparse_point(&storage) {
        return Err(format!("Missing prepared resources: {}", storage.display()));
    }
    if !linked {
        if original.exists() {
            return Err("Original exists without a junction; run revert first".into());
        }
        AclEntry::save(&pkg.images_dir, live)
            .map_err(|e| format!("Cannot save original ACL: {e}"))?;
        let install = (|| -> Result<(), String> {
            crate::security::grant_directory_admin(&pkg.images_dir).map_err(|e| e.to_string())?;
            crate::security::grant_directory_admin(live).map_err(|e| e.to_string())?;
            fs::rename(live, original)
                .map_err(|e| format!("Cannot back up {}: {e}", live.display()))?;
            record_target(pkg, &storage)?;
            create_junction(live, &storage).map_err(|e| format!("Cannot create junction: {e}"))
        })();
        if let Err(error) = install {
            if let Err(rollback) = revert_e11_colorization(std::slice::from_ref(pkg)) {
                return Err(format!(
                    "{error}; rollback failed: {rollback}. ACL journal retained."
                ));
            }
            return Err(error);
        }
    }
    Ok(storage)
}

pub(super) fn restore_svg_directory(pkg: &DiscoveredPackage) -> Result<bool, String> {
    let live = &pkg.contrast_standard_dir;
    let original = &pkg.genuine_orig_dir;
    let linked = is_reparse_point(live);
    if !original.is_dir() || is_reparse_point(original) {
        if linked {
            return Err(format!(
                "Missing or invalid original: {}",
                original.display()
            ));
        }
        return Ok(false);
    }
    let previous_target = if linked {
        let target = restore_target(pkg)?;
        fs::remove_dir(live).map_err(|e| e.to_string())?;
        Some(target)
    } else if live.exists() {
        return Err(format!("Refusing to replace directory: {}", live.display()));
    } else {
        None
    };
    if let Err(error) = fs::rename(original, live) {
        if let Some(target) = previous_target {
            create_junction(live, &target).map_err(|rollback| {
                format!("Restore failed: {error}. Junction rollback failed: {rollback}")
            })?;
        }
        return Err(format!("Cannot restore {}: {}", live.display(), error));
    }
    Ok(true)
}
