use super::*;
use std::os::windows::fs::OpenOptionsExt;
use std::time::Instant;

#[test]
fn repair_and_refresh() -> io::Result<()> {
    exercise(None)
}

#[test]
#[ignore = "reads installed Windows SVG originals and benchmarks a private copy"]
fn installed_resources() -> io::Result<()> {
    let source = find_e11_packages()
        .into_iter()
        .next()
        .expect("Windows Explorer SVG package");
    let path = if source.genuine_orig_dir.is_dir() {
        source.genuine_orig_dir
    } else {
        source.contrast_standard_dir
    };
    assert!(!is_reparse_point(&path));
    exercise(Some(&path))
}

fn exercise(source: Option<&Path>) -> io::Result<()> {
    let name = format!("test-{}-{}", std::process::id(), source.is_some());
    let root = std::env::temp_dir().join(&name);
    fs::create_dir(&root)?;
    let pkg = DiscoveredPackage {
        package_name: name,
        images_dir: root.clone(),
        contrast_standard_dir: root.join("contrast-standard"),
        genuine_orig_dir: root.join("contrast-standard.original"),
    };
    let active = local_storage(&pkg);
    fs::create_dir_all(active.parent().unwrap())?;
    fs::create_dir(&active)?;
    let original = &pkg.genuine_orig_dir;
    for theme in ["theme-light", "theme-dark"] {
        let dst = original.join(theme);
        fs::create_dir_all(&dst)?;
        if let Some(base) = source {
            for entry in fs::read_dir(base.join(theme))? {
                let item = entry?;
                if item.file_type()?.is_file() {
                    fs::write(dst.join(item.file_name()), fs::read(item.path())?)?;
                }
            }
        }
    }
    let test = Path::new("theme-light/test-accent.svg");
    fs::write(original.join(test), "#0078D4")?;
    fs::write(original.join("theme-dark/test-accent.svg"), "#4Cc2Ff")?;
    fs::write(original.join("extra.txt"), "preserve")?;
    create_junction(&pkg.contrast_standard_dir, &active)?;
    // First apply adopts a resolvable legacy junction without a target record.
    let apply = |color| apply_package(&pkg, color, "#998877", "#456789");
    let start = Instant::now();
    let count = apply("#112233").unwrap();
    println!("{count} SVG staged in {:?}", start.elapsed());
    assert!(read_target_record(&pkg).unwrap().is_some());
    assert_eq!(fs::read_to_string(active.join("extra.txt"))?, "preserve");
    let start = Instant::now();
    assert_eq!(apply("#112233").unwrap(), 0);
    println!("unchanged verification {:?}", start.elapsed());
    let icon = active.join(test);
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&icon)?;
    assert!(apply("#334455").is_err());
    drop(lock);
    assert_eq!(fs::read_to_string(&icon)?, "#112233");
    assert_eq!(apply("#334455").unwrap(), count);
    fs::remove_file(&icon)?;
    assert_eq!(apply("#334455").unwrap(), count);
    fs::write(original.join(test), "updated #0078D4")?;
    assert_eq!(apply("#334455").unwrap(), count);
    assert_eq!(fs::read_to_string(&icon)?, "updated #334455");
    let previous = active.with_file_name(format!(".previous-{}", pkg.package_name));
    fs::rename(&active, &previous)?;
    assert_eq!(apply("#334455").unwrap(), 0);
    fs::create_dir(&previous)?;
    assert_eq!(apply("#334455").unwrap(), 0);
    assert!(!previous.exists());
    assert!(restore_svg_directory(&pkg).unwrap());
    assert_eq!(
        fs::read_to_string(pkg.contrast_standard_dir.join(test))?,
        "updated #0078D4"
    );
    remove_generated_set(active.parent().unwrap(), &active)?;
    fs::remove_dir_all(root)
}
