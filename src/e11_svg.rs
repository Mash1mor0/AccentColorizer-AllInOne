#[cfg(test)]
mod integration;
mod junction;
use junction::*;
mod templates;
use std::fs;
use std::io::{self, Write};
use std::os::windows::fs::MetadataExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use templates::*;

use crate::acl_journal::Entry as AclEntry;
use crate::color::{Rgb, blend_colors};
use crate::system::get_exe_dir;

const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x00000400;
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Debug, Clone)]
pub struct DiscoveredPackage {
    pub package_name: String,
    pub images_dir: PathBuf,
    pub contrast_standard_dir: PathBuf,
    pub genuine_orig_dir: PathBuf,
}

pub fn is_reparse_point(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|m| (m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0)
        .unwrap_or(false)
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
            return Err(io::Error::other(format!(
                "icacls failed for {trustee}: {status}"
            )));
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

fn copy_other_assets(root: &Path, src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if is_reparse_point(&from) {
            return Err(io::Error::other(format!(
                "Refusing to copy a reparse point: {}",
                from.display()
            )));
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
    get_exe_dir()
        .join("contrast-standard")
        .join(&pkg.package_name)
}

pub(crate) fn diagnose(
    pkg: &DiscoveredPackage,
    light: Rgb,
    dark: Rgb,
    lang: crate::localization::Language,
) -> Result<String, String> {
    let live = &pkg.contrast_standard_dir;
    if !is_reparse_point(live) {
        return if pkg.genuine_orig_dir.exists() || read_target_record(pkg)?.is_some() {
            Err(lang
                .text(
                    "Directory conflict or incomplete restoration",
                    "Конфликт папок или незавершённое восстановление",
                )
                .into())
        } else {
            Ok(lang
                .text("Original Windows folder", "Штатная папка Windows")
                .into())
        };
    }
    if !pkg.genuine_orig_dir.is_dir() || is_reparse_point(&pkg.genuine_orig_dir) {
        return Err(lang
            .text(
                "Original directory is unavailable",
                "Исходный каталог недоступен",
            )
            .into());
    }
    let target = fs::read_link(live).map_err(|e| e.to_string())?;
    if read_target_record(pkg)?.is_none() {
        return Ok(format!(
            "{}: {}",
            lang.text(
                "Junction without a recorded target. Check the previous installation",
                "Ссылка без записи о цели. Проверьте прежнюю установку"
            ),
            target.display()
        ));
    }
    let active = restore_target(pkg)?;
    if !active.is_dir() || is_reparse_point(&active) {
        return Err(lang
            .text(
                "Resource folder is unavailable",
                "Папка ресурсов недоступна",
            )
            .into());
    }
    if normal_dos_path(&active) != normal_dos_path(&local_storage(pkg)) {
        return Ok(format!(
            "{}: {}",
            lang.text("Different installation", "Другая установка"),
            active.display()
        ));
    }
    let light = light.to_hex();
    let templates = load_templates(
        pkg,
        &light,
        &dark.to_hex(),
        &blend_colors(SPOTLIGHT_DARK_BASE, &light, 82),
    )?;
    let matches = matches_templates(&active, &templates).map_err(|e| e.to_string())?;
    Ok(format!(
        "{} SVG · {}",
        templates.len(),
        if matches {
            lang.text(
                "match the selected palette",
                "соответствуют выбранной палитре",
            )
        } else {
            lang.text(
                "differ from the selected palette",
                "есть отличия от выбранной палитры",
            )
        }
    ))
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
        let started = std::time::Instant::now();
        let written = apply_package(
            pkg,
            &target_light_hex,
            &target_dark_hex,
            &target_spotlight_hex,
        )?;
        if written > 0 {
            crate::log_info!(
                "{}: published {written} SVG in {:?}",
                pkg.package_name,
                started.elapsed()
            );
        }
        total_modified += written;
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
            return Err(io::Error::other(
                "An older resource set still needs cleanup",
            ));
        }
        fs::rename(active, previous)?;
    }
    if let Err(error) = fs::rename(stage, active) {
        if had_active && let Err(rollback) = fs::rename(previous, active) {
            return Err(io::Error::other(format!(
                "{error}; rollback failed: {rollback}"
            )));
        }
        return Err(error);
    }
    Ok(())
}

fn remove_generated_set(root: &Path, dir: &Path) -> io::Result<()> {
    // Only delete a direct, non-reparse child of the verified resource root.
    if dir.parent() != Some(root)
        || is_reparse_point(root)
        || is_reparse_point(dir)
        || fs::canonicalize(dir)?.parent() != Some(fs::canonicalize(root)?.as_path())
    {
        return Err(io::Error::other("Unsafe resource cleanup path"));
    }
    fs::remove_dir_all(dir)
}

fn apply_package(
    pkg: &DiscoveredPackage,
    light: &str,
    dark: &str,
    spotlight: &str,
) -> Result<usize, String> {
    let live = &pkg.contrast_standard_dir;
    let original = &pkg.genuine_orig_dir;
    if is_reparse_point(original) || (live.exists() && !is_reparse_point(live) && original.exists())
    {
        return Err(format!(
            "Unexpected original or active directory: {}",
            live.display()
        ));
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
            return Err(
                "SVG resources belong to another executable location; run revert first".into(),
            );
        }
        if !active.exists() && previous.is_dir() && !is_reparse_point(&previous) {
            fs::rename(&previous, &active)
                .map_err(|e| format!("Cannot recover previous resources: {e}"))?;
        }
        if !original.is_dir() {
            return Err("Missing original SVG directory".into());
        }
        if active.exists() {
            ensure_junction_setup(pkg)?;
        }
    } else if read_target_record(pkg)?.is_some() {
        return Err("An incomplete change exists; run revert first".into());
    }
    let templates = load_templates(pkg, light, dark, spotlight)?;
    if linked
        && matches_templates(&active, &templates).map_err(|e| format!("Cannot verify SVG: {e}"))?
    {
        if previous.exists() {
            remove_generated_set(root, &previous)
                .map_err(|e| format!("Cannot clean previous SVG: {e}"))?;
        }
        return Ok(0);
    }
    let source = if original.is_dir() { original } else { live };
    fs::create_dir_all(root).map_err(|e| e.to_string())?;
    if previous.exists() {
        if !active.is_dir() {
            return Err(format!(
                "Previous resources preserved at {}",
                previous.display()
            ));
        }
        remove_generated_set(root, &previous).map_err(|e| e.to_string())?;
    }

    static STAGE_ID: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let stage = root.join(format!(
        ".stage-{}-{}",
        std::process::id(),
        STAGE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    fs::create_dir(&stage).map_err(|e| e.to_string())?;
    let result = (|| -> Result<usize, String> {
        grant_app_packages_read(&stage)
            .map_err(|e| format!("Cannot grant access to staged resources: {e}"))?;
        copy_other_assets(source, source, &stage)
            .map_err(|e| format!("Cannot stage {}: {e}", source.display()))?;
        for t in templates.iter() {
            let path = stage.join(&t.rel_path);
            // Staged icons are disposable. Keep durable writes for recovery records only.
            fs::write(&path, &t.content)
                .map_err(|e| format!("Cannot stage {}: {e}", path.display()))?;
        }
        rename_staged_set(&stage, &active, &previous)
            .map_err(|e| format!("Cannot publish {}: {e}", pkg.package_name))?;
        if let Err(error) = ensure_junction_setup(pkg) {
            // On a failed first installation, put the unpublished local set
            // back as well, unless a surviving junction is still using it.
            if !is_reparse_point(live) {
                fs::rename(&active, &stage)
                    .map_err(|e| format!("{error}; cannot roll back local resources: {e}"))?;
                if previous.is_dir() {
                    fs::rename(&previous, &active)
                        .map_err(|e| format!("{error}; previous resources retained: {e}"))?;
                }
            }
            return Err(error);
        }
        Ok(templates.len())
    })();

    if let Err(e) = result {
        if stage.is_dir()
            && let Err(cleanup) = remove_generated_set(root, &stage)
        {
            return Err(format!("{e}; stage cleanup failed: {cleanup}"));
        }
        return Err(e);
    }
    if previous.is_dir()
        && let Err(e) = remove_generated_set(root, &previous)
    {
        crate::log_err!(
            "[E11 SVG] Previous resources kept at {}: {e}",
            previous.display()
        );
    }
    result
}

pub fn revert_e11_colorization(packages: &[DiscoveredPackage]) -> Result<usize, String> {
    let mut restored_count = 0;

    for pkg in packages {
        let live = &pkg.contrast_standard_dir;
        let original = &pkg.genuine_orig_dir;
        if live.exists() && !is_reparse_point(live) && original.exists() {
            return Err(format!("Refusing to replace directory: {}", live.display()));
        }
        let acl =
            AclEntry::load(&pkg.images_dir).map_err(|e| format!("Cannot read ACL journal: {e}"))?;
        if let Some(entry) = &acl {
            let identity_path = if original.exists() { original } else { live };
            entry
                .verify(&pkg.images_dir, identity_path)
                .map_err(|e| format!("Cannot validate ACL journal: {e}"))?;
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
            entry
                .restore(&pkg.images_dir, live)
                .map_err(|e| format!("Cannot restore original ACL: {e}"))?;
        } else {
            // Legacy installs never recorded their original descriptor.
            crate::log_info!(
                "Legacy installation: restoring inherited permissions for {}",
                live.display()
            );
            crate::security::restore_legacy_directory(live).map_err(|e| e.to_string())?;
            crate::security::restore_trusted_installer(&pkg.images_dir)
                .map_err(|e| e.to_string())?;
        }
        restored_count += 1;
    }

    Ok(restored_count)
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
        let templates = [SvgTemplate {
            rel_path: "theme-light/a.svg".into(),
            content: "correct".into(),
        }];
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
        assert_eq!(
            replace_color_ignore_case("А #4Cc2Ff #4cc2FF #я", DEFAULT_DARK_HEX, "#123456"),
            "А #123456 #123456 #я"
        );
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
        assert_eq!(
            fs::read_to_string(pkg.contrast_standard_dir.join("keep.txt")).unwrap(),
            "untouched"
        );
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
        assert_eq!(
            fs::read_to_string(pkg.contrast_standard_dir.join("sample.svg")).unwrap(),
            "original"
        );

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
