use std::fs;
use std::io::{self, Write};
use std::os::windows::fs::MetadataExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::acl_journal::Entry as AclEntry;
use crate::color::{blend_colors, Rgb};
use crate::system::get_exe_dir;

const DEFAULT_LIGHT_HEX: &str = "#0078D4";
const DEFAULT_DARK_HEX: &str = "#4CC2FF";
const SPOTLIGHT_DARK_BASE: &str = "#251840";
const SPOTLIGHT_DEFAULT_LIGHT: &str = "#0C59A4";

const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x00000400;
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Debug, Clone)]
pub struct DiscoveredPackage {
    pub package_name: String,
    pub images_dir: PathBuf,
    pub contrast_standard_dir: PathBuf,
    pub genuine_orig_dir: PathBuf,
}

#[derive(Clone)]
struct SvgTemplate {
    rel_path: PathBuf,
    content: String,
}

pub fn is_reparse_point(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|m| (m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0)
        .unwrap_or(false)
}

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

fn grant_app_packages_read(dir: &Path) -> io::Result<()> {
    for trustee in ["*S-1-15-2-1:(OI)(CI)(RX)", "*S-1-5-32-545:(OI)(CI)(RX)"] {
        let status = Command::new("icacls.exe")
            .arg(dir)
            .args(["/grant", trustee, "/Q"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
        if !status.success() {
            return Err(io::Error::other(format!("icacls failed for {trustee}: {status}")));
        }
    }
    Ok(())
}

pub fn find_e11_packages() -> Vec<DiscoveredPackage> {
    let mut packages = Vec::new();

    let win_dir = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
    let sys_apps = Path::new(&win_dir).join("SystemApps");

    if !sys_apps.exists() {
        return packages;
    }

    let mut scan_dirs = vec![sys_apps.clone()];
    let sxs = sys_apps.join("SxS");
    if sxs.exists() {
        scan_dirs.push(sxs);
    }

    for base_dir in scan_dirs {
        if let Ok(entries) = fs::read_dir(&base_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_dir() {
                    continue;
                }

                let images_dir = path
                    .join("FileExplorerExtensions")
                    .join("Assets")
                    .join("images");
                let contrast_standard_dir = images_dir.join("contrast-standard");
                let genuine_orig_dir = images_dir.join("contrast-standard.original");

                if contrast_standard_dir.exists() || genuine_orig_dir.exists() {
                    let name = entry.file_name().to_string_lossy().to_string();
                    packages.push(DiscoveredPackage {
                        package_name: name,
                        images_dir,
                        contrast_standard_dir,
                        genuine_orig_dir,
                    });
                }
            }
        }
    }

    packages
}

fn themed_svg(relative: &Path) -> bool {
    matches!(relative.parent().and_then(Path::to_str), Some("theme-light" | "theme-dark"))
        && relative.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("svg"))
}

fn copy_other_assets(root: &Path, src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if is_reparse_point(&from) {
            return Err(io::Error::other(format!("Refusing to copy a reparse point: {}", from.display())));
        }
        if ty.is_dir() {
            copy_other_assets(root, &from, &to)?;
        } else if !themed_svg(from.strip_prefix(root).unwrap()) {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

fn local_storage(pkg: &DiscoveredPackage) -> PathBuf {
    get_exe_dir().join("contrast-standard").join(&pkg.package_name)
}

fn check_junction(pkg: &DiscoveredPackage) -> Result<(), String> {
    let target = fs::canonicalize(&pkg.contrast_standard_dir).map_err(|e| e.to_string())?;
    if target != fs::canonicalize(local_storage(pkg)).map_err(|e| e.to_string())? {
        return Err(format!("Unexpected junction target: {}", target.display()));
    }
    Ok(())
}

fn target_record(pkg: &DiscoveredPackage) -> PathBuf {
    pkg.images_dir.join("contrast-standard.accentcolorizer-target")
}

fn read_target_record(pkg: &DiscoveredPackage) -> Result<Option<PathBuf>, String> {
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

fn record_target(pkg: &DiscoveredPackage, target: &Path) -> Result<(), String> {
    let path = target_record(pkg);
    let value = target.to_str().ok_or("Cannot record a non-Unicode junction path")?;
    if !target.is_absolute() {
        return Err("Cannot record a relative junction path".into());
    }
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&path)
        .map_err(|e| format!("Cannot create {}: {e}", path.display()))?;
    if let Err(error) = file.write_all(value.as_bytes()).and_then(|()| file.sync_all()) {
        drop(file);
        if let Err(cleanup) = fs::remove_file(&path) {
            return Err(format!("Cannot record {}: {error}; cleanup failed: {cleanup}", path.display()));
        }
        return Err(format!("Cannot record {}: {error}", path.display()));
    }
    Ok(())
}

// Windows may return a junction target with a verbatim path prefix.
fn normal_dos_path(path: &Path) -> &Path {
    use std::path::{Component, Prefix};
    match path.components().next() {
        Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::VerbatimDisk(_)) =>
            path.to_str()
                .and_then(|value| value.strip_prefix(r"\\?\"))
                .map_or(path, Path::new),
        _ => path,
    }
}

fn restore_target(pkg: &DiscoveredPackage) -> Result<PathBuf, String> {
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
            check_junction(pkg).map_err(|e| format!("Legacy junction: run recovery from the original installation directory. {e}"))?;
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
        return Err(format!("Missing or invalid original: {}", original.display()));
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
        return Err(format!("Both original and active folders exist. Preserving both: {}", live.display()));
    } else if read_target_record(pkg)?.is_some() {
        return Err(format!("An incomplete change exists in {}. Run revert first.", pkg.images_dir.display()));
    }

    if !storage.is_dir() || is_reparse_point(&storage) {
        return Err(format!("Missing prepared resources: {}", storage.display()));
    }
    if !linked {
        if original.exists() {
            return Err("Original exists without a junction; run revert first".into());
        }
        AclEntry::save(&pkg.images_dir, live).map_err(|e| format!("Cannot save original ACL: {e}"))?;
        let install = (|| -> Result<(), String> {
            crate::security::grant_directory_admin(&pkg.images_dir).map_err(|e| e.to_string())?;
            crate::security::grant_directory_admin(live).map_err(|e| e.to_string())?;
            fs::rename(live, original).map_err(|e| format!("Cannot back up {}: {e}", live.display()))?;
            record_target(pkg, &storage)?;
            create_junction(live, &storage).map_err(|e| format!("Cannot create junction: {e}"))
        })();
        if let Err(error) = install {
            if let Err(rollback) = revert_e11_colorization(std::slice::from_ref(pkg)) {
                return Err(format!("{error}; rollback failed: {rollback}. ACL journal retained."));
            }
            return Err(error);
        }
    }
    Ok(storage)
}

fn load_templates(pkg: &DiscoveredPackage, light: &str, dark: &str, spotlight: &str) -> Result<Vec<SvgTemplate>, String> {
    let src_root = if pkg.genuine_orig_dir.exists() {
        &pkg.genuine_orig_dir
    } else {
        &pkg.contrast_standard_dir
    };

    let mut list = Vec::new();
    for (theme_name, theme_dir_name) in [("light", "theme-light"), ("dark", "theme-dark")] {
        let theme_path = src_root.join(theme_dir_name);
        if is_reparse_point(&theme_path) { return Err(format!("Unexpected link: {}", theme_path.display())); }
        let entries = fs::read_dir(&theme_path).map_err(|e| format!("{}: {e}", theme_path.display()))?;
        for entry in entries {
                let entry = entry.map_err(|e| e.to_string())?;
                let path = entry.path();
                if is_reparse_point(&path) { return Err(format!("Unexpected link: {}", path.display())); }
                if themed_svg(path.strip_prefix(src_root).unwrap()) {
                        let content = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                        let file_name = entry.file_name();
                        let rel_path = PathBuf::from(theme_dir_name).join(file_name);
                        list.push(SvgTemplate {
                            rel_path,
                            content: if theme_name == "light" {
                                let c = replace_color_ignore_case(&content, DEFAULT_LIGHT_HEX, light);
                                replace_color_ignore_case(&c, SPOTLIGHT_DEFAULT_LIGHT, spotlight)
                            } else {
                                replace_color_ignore_case(&content, DEFAULT_DARK_HEX, dark)
                            },
                        });
                    }
            }
    }

    if list.is_empty() {
        return Err(format!("No SVG templates found in '{}'", src_root.display()));
    }

    Ok(list)
}

pub fn apply_e11_colorization(
    packages: &[DiscoveredPackage],
    light_rgb: Rgb,
    dark_rgb: Rgb,
) -> Result<usize, String> {
    let target_light_hex = light_rgb.to_hex();
    let target_dark_hex = dark_rgb.to_hex();
    let target_spotlight_hex = blend_colors(SPOTLIGHT_DARK_BASE, &target_light_hex, 82);

    let mut total_modified = 0;

    for pkg in packages {
        total_modified += apply_package(pkg, &target_light_hex, &target_dark_hex, &target_spotlight_hex)?;
    }

    Ok(total_modified)
}

fn rename_staged_set(stage: &Path, active: &Path, previous: &Path) -> io::Result<()> {
    if is_reparse_point(stage) || is_reparse_point(active) || is_reparse_point(previous) {
        return Err(io::Error::other("Refusing to rename a reparse point"));
    }
    let had_active = active.is_dir();
    if had_active {
        if previous.exists() {
            return Err(io::Error::other("An older resource set still needs cleanup"));
        }
        fs::rename(active, previous)?;
    }
    if let Err(error) = fs::rename(stage, active) {
        if had_active && let Err(rollback) = fs::rename(previous, active) {
            return Err(io::Error::other(format!("{error}; rollback failed: {rollback}")));
        }
        return Err(error);
    }
    Ok(())
}

fn remove_generated_set(root: &Path, dir: &Path) -> io::Result<()> {
    // Only delete a direct, non-reparse child of the verified resource root.
    if dir.parent() != Some(root) || is_reparse_point(root) || is_reparse_point(dir)
        || fs::canonicalize(dir)?.parent() != Some(fs::canonicalize(root)?.as_path())
    {
        return Err(io::Error::other("Unsafe resource cleanup path"));
    }
    fs::remove_dir_all(dir)
}

fn matches_templates(active: &Path, templates: &[SvgTemplate]) -> io::Result<bool> {
    let mut count = 0;
    for theme in ["theme-light", "theme-dark"] {
        let dir = active.join(theme);
        if is_reparse_point(&dir) { return Err(io::Error::other("Unexpected theme link")); }
        if !dir.try_exists()? { return Ok(false); }
        for item in fs::read_dir(dir)? {
            let item = item?;
            if themed_svg(&Path::new(theme).join(item.file_name())) {
                if is_reparse_point(&item.path()) { return Err(io::Error::other("Unexpected SVG link")); }
                count += 1;
            }
        }
    }
    if count != templates.len() { return Ok(false); }
    for template in templates {
        match fs::read(active.join(&template.rel_path)) {
            Ok(bytes) if bytes != template.content.as_bytes() => return Ok(false),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e),
            _ => {}
        }
    }
    Ok(true)
}

fn apply_package(pkg: &DiscoveredPackage, light: &str, dark: &str, spotlight: &str) -> Result<usize, String> {
    let live = &pkg.contrast_standard_dir;
    let original = &pkg.genuine_orig_dir;
    if is_reparse_point(original) || (live.exists() && !is_reparse_point(live) && original.exists()) {
        return Err(format!("Unexpected original or active directory: {}", live.display()));
    }
    let active = local_storage(pkg);
    let root = active.parent().ok_or("Missing resource root")?;
    if is_reparse_point(root) || is_reparse_point(&active) {
        return Err("Unexpected link in local SVG resource storage".into());
    }
    let previous = root.join(format!(".previous-{}", pkg.package_name));
    let linked = is_reparse_point(live);
    if linked {
        // Validate the link before recovering or changing local resource files.
        let target = restore_target(pkg)?;
        if normal_dos_path(&target) != normal_dos_path(&active) {
            return Err("SVG resources belong to another executable location; run revert first".into());
        }
        if !active.exists() && previous.is_dir() && !is_reparse_point(&previous) {
            fs::rename(&previous, &active).map_err(|e| format!("Cannot recover previous resources: {e}"))?;
        }
        if !original.is_dir() { return Err("Missing original SVG directory".into()); }
        if active.exists() { ensure_junction_setup(pkg)?; }
    } else if read_target_record(pkg)?.is_some() {
        return Err("An incomplete change exists; run revert first".into());
    }
    let templates = load_templates(pkg, light, dark, spotlight)?;
    if linked && matches_templates(&active, &templates).map_err(|e| format!("Cannot verify SVG: {e}"))? {
        return Ok(0);
    }
    let source = if original.is_dir() { original } else { live };
    fs::create_dir_all(root).map_err(|e| e.to_string())?;
    if previous.exists() {
        if !active.is_dir() {
            return Err(format!("Previous resources preserved at {}", previous.display()));
        }
        remove_generated_set(root, &previous).map_err(|e| e.to_string())?;
    }

    static STAGE_ID: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let stage = root.join(format!(".stage-{}-{}", std::process::id(),
        STAGE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    fs::create_dir(&stage).map_err(|e| e.to_string())?;
    let result = (|| -> Result<usize, String> {
        grant_app_packages_read(&stage).map_err(|e| format!("Cannot grant access to staged resources: {e}"))?;
        copy_other_assets(source, source, &stage).map_err(|e| format!("Cannot stage {}: {e}", source.display()))?;
        for t in templates.iter() {
            let path = stage.join(&t.rel_path);
            fs::File::create(&path).and_then(|mut f| {
                f.write_all(t.content.as_bytes())?;
                f.sync_all()
            }).map_err(|e| format!("Cannot stage {}: {e}", path.display()))?;
        }
        rename_staged_set(&stage, &active, &previous)
            .map_err(|e| format!("Cannot publish {}: {e}", pkg.package_name))?;
        if let Err(error) = ensure_junction_setup(pkg) {
            // On a failed first installation, put the unpublished local set
            // back as well, unless a surviving junction is still using it.
            if !is_reparse_point(live) {
                fs::rename(&active, &stage).map_err(|e| format!("{error}; cannot roll back local resources: {e}"))?;
                if previous.is_dir() {
                    fs::rename(&previous, &active).map_err(|e| format!("{error}; previous resources retained: {e}"))?;
                }
            }
            return Err(error);
        }
        Ok(templates.len())
    })();

    if let Err(e) = result {
        if stage.is_dir() && let Err(cleanup) = remove_generated_set(root, &stage) {
            return Err(format!("{e}; stage cleanup failed: {cleanup}"));
        }
        return Err(e);
    }
    if previous.is_dir() && let Err(e) = remove_generated_set(root, &previous) {
        crate::log_err!("[E11 SVG] Previous resources kept at {}: {e}", previous.display());
    }
    result
}

fn restore_svg_directory(pkg: &DiscoveredPackage) -> Result<bool, String> {
    let live = &pkg.contrast_standard_dir;
    let original = &pkg.genuine_orig_dir;
    let linked = is_reparse_point(live);
    if !original.is_dir() || is_reparse_point(original) {
        if linked {
            return Err(format!("Missing or invalid original: {}", original.display()));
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

pub fn revert_e11_colorization(packages: &[DiscoveredPackage]) -> Result<usize, String> {
    let mut restored_count = 0;

    for pkg in packages {
        let live = &pkg.contrast_standard_dir;
        let original = &pkg.genuine_orig_dir;
        if live.exists() && !is_reparse_point(live) && original.exists() {
            return Err(format!("Refusing to replace directory: {}", live.display()));
        }
        let acl = AclEntry::load(&pkg.images_dir).map_err(|e| format!("Cannot read ACL journal: {e}"))?;
        if let Some(entry) = &acl {
            let identity_path = if original.exists() { original } else { live };
            entry.verify(&pkg.images_dir, identity_path).map_err(|e| format!("Cannot validate ACL journal: {e}"))?;
        }
        if !restore_svg_directory(pkg)? && acl.is_none() {
            continue;
        }
        let record_cleanup = match fs::remove_file(target_record(pkg)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        };
        record_cleanup.map_err(|e| format!("Cannot remove junction record: {e}"))?;
        if let Some(entry) = acl {
            entry.restore(&pkg.images_dir, live).map_err(|e| format!("Cannot restore original ACL: {e}"))?;
        } else {
            // Legacy installs never recorded their original descriptor.
            crate::log_info!("Legacy installation: restoring inherited permissions for {}", live.display());
            crate::security::restore_legacy_directory(live).map_err(|e| e.to_string())?;
            crate::security::restore_trusted_installer(&pkg.images_dir).map_err(|e| e.to_string())?;
        }
        restored_count += 1;
    }

    Ok(restored_count)
}

fn replace_color_ignore_case(src: &str, old_hex: &str, new_hex: &str) -> String {
    let mut result = String::with_capacity(src.len());
    let mut start = 0;
    for (i, _) in src.match_indices('#') {
        let end = i + old_hex.len();
        if src.get(i..end).is_some_and(|s| s.eq_ignore_ascii_case(old_hex)) {
            result.push_str(&src[start..i]);
            result.push_str(new_hex);
            start = end;
        }
    }
    result.push_str(&src[start..]);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_missing_changed_and_obsolete_icons() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("accent-verify-{}", std::process::id()));
        fs::create_dir(&root)?;
        fs::create_dir(root.join("theme-light"))?;
        fs::create_dir(root.join("theme-dark"))?;
        let templates = [SvgTemplate { rel_path: "theme-light/a.svg".into(), content: "correct".into() }];
        let icon = root.join(&templates[0].rel_path);
        assert!(!matches_templates(&root, &templates)?);
        fs::write(&icon, "corrupt")?;
        assert!(!matches_templates(&root, &templates)?);
        fs::write(&icon, "correct")?;
        assert!(matches_templates(&root, &templates)?);
        fs::write(root.join("theme-dark/obsolete.svg"), "old")?;
        assert!(!matches_templates(&root, &templates)?);
        fs::remove_dir_all(root)
    }

    #[test]
    fn mixed_case_colors_preserve_unicode() {
        assert_eq!(replace_color_ignore_case("А #4Cc2Ff #4cc2FF #я", DEFAULT_DARK_HEX, "#123456"),
            "А #123456 #123456 #я");
    }

    #[test]
    fn restores_our_broken_junction_but_leaves_a_foreign_one_alone() {
        let root = std::env::temp_dir().join(format!("accent-junction-{}", std::process::id()));
        let pkg = DiscoveredPackage {
            package_name: "test".into(),
            contrast_standard_dir: root.join("contrast-standard"),
            genuine_orig_dir: root.join("contrast-standard.original"),
            images_dir: root.clone(),
        };
        fs::create_dir(&root).unwrap();
        fs::create_dir(&pkg.genuine_orig_dir).unwrap();
        fs::write(pkg.genuine_orig_dir.join("sample.svg"), "original").unwrap();
        let ours = root.join("old-install");
        let foreign = root.join("foreign");
        fs::create_dir(&ours).unwrap();
        fs::create_dir(&foreign).unwrap();
        fs::write(foreign.join("keep.txt"), "untouched").unwrap();
        record_target(&pkg, &ours).unwrap();

        create_junction(&pkg.contrast_standard_dir, &foreign).unwrap();
        assert!(restore_svg_directory(&pkg).is_err());
        assert_eq!(fs::read_to_string(pkg.contrast_standard_dir.join("keep.txt")).unwrap(), "untouched");
        fs::remove_dir(&pkg.contrast_standard_dir).unwrap();

        create_junction(&pkg.contrast_standard_dir, &ours).unwrap();
        fs::remove_dir(&ours).unwrap();
        assert!(!pkg.contrast_standard_dir.exists());
        fs::remove_file(target_record(&pkg)).unwrap();
        assert!(restore_svg_directory(&pkg).is_err());
        assert!(is_reparse_point(&pkg.contrast_standard_dir));
        record_target(&pkg, &ours).unwrap();
        assert!(restore_svg_directory(&pkg).unwrap());
        assert!(!pkg.genuine_orig_dir.exists());
        assert_eq!(fs::read_to_string(pkg.contrast_standard_dir.join("sample.svg")).unwrap(), "original");

        fs::remove_file(target_record(&pkg)).unwrap();
        fs::remove_file(pkg.contrast_standard_dir.join("sample.svg")).unwrap();
        fs::remove_dir(pkg.contrast_standard_dir).unwrap();
        fs::remove_file(foreign.join("keep.txt")).unwrap();
        fs::remove_dir(foreign).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn staged_swap_preserves_previous_set_and_rolls_back_on_failure() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("accent-stage-{}", std::process::id()));
        fs::create_dir(&root)?;
        let stage = root.join("stage");
        let active = root.join("active");
        let previous = root.join("previous");
        fs::create_dir(&active)?;
        fs::write(active.join("icon.svg"), "old")?;
        assert!(rename_staged_set(&stage, &active, &previous).is_err());
        assert_eq!(fs::read_to_string(active.join("icon.svg"))?, "old");
        assert!(!previous.exists());
        fs::create_dir(&stage)?;
        fs::write(stage.join("icon.svg"), "new")?;
        rename_staged_set(&stage, &active, &previous)?;
        assert_eq!(fs::read_to_string(active.join("icon.svg"))?, "new");
        assert_eq!(fs::read_to_string(previous.join("icon.svg"))?, "old");
        remove_generated_set(&root, &active)?;
        remove_generated_set(&root, &previous)?;
        fs::remove_dir(root)
    }

    #[test]
    fn preserve_both_directories_after_windows_update() {
        let root = std::env::temp_dir().join(format!("accent-conflict-{}", std::process::id()));
        let pkg = DiscoveredPackage {
            package_name: "test".into(),
            contrast_standard_dir: root.join("contrast-standard"),
            genuine_orig_dir: root.join("contrast-standard.original"),
            images_dir: root.clone(),
        };
        fs::create_dir(&root).unwrap();
        fs::create_dir(&pkg.contrast_standard_dir).unwrap();
        fs::create_dir(&pkg.genuine_orig_dir).unwrap();
        let icon = pkg.contrast_standard_dir.join("new.svg");
        fs::write(&icon, "new").unwrap();
        assert!(ensure_junction_setup(&pkg).is_err());
        assert!(revert_e11_colorization(std::slice::from_ref(&pkg)).is_err());
        assert_eq!(fs::read_to_string(&icon).unwrap(), "new");
        fs::remove_file(icon).unwrap();
        fs::remove_dir(pkg.contrast_standard_dir).unwrap();
        fs::remove_dir(pkg.genuine_orig_dir).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
