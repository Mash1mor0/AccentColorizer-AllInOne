use super::*;

const DEFAULT_LIGHT_HEX: &str = "#0078D4";
pub(super) const DEFAULT_DARK_HEX: &str = "#4CC2FF";
pub(super) const SPOTLIGHT_DARK_BASE: &str = "#251840";
const SPOTLIGHT_DEFAULT_LIGHT: &str = "#0C59A4";

#[derive(Clone)]
pub(super) struct SvgTemplate {
    pub(super) rel_path: PathBuf,
    pub(super) content: String,
}

pub(super) fn themed_svg(relative: &Path) -> bool {
    matches!(
        relative.parent().and_then(Path::to_str),
        Some("theme-light" | "theme-dark")
    ) && relative
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"))
}

pub(super) fn load_templates(
    pkg: &DiscoveredPackage,
    light: &str,
    dark: &str,
    spotlight: &str,
) -> Result<Vec<SvgTemplate>, String> {
    let src_root = if pkg.genuine_orig_dir.exists() {
        &pkg.genuine_orig_dir
    } else {
        &pkg.contrast_standard_dir
    };

    let mut list = Vec::new();
    for (theme_name, theme_dir_name) in [("light", "theme-light"), ("dark", "theme-dark")] {
        let theme_path = src_root.join(theme_dir_name);
        if is_reparse_point(&theme_path) {
            return Err(format!("Unexpected link: {}", theme_path.display()));
        }
        let entries =
            fs::read_dir(&theme_path).map_err(|e| format!("{}: {e}", theme_path.display()))?;
        for entry in entries {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            if is_reparse_point(&path) {
                return Err(format!("Unexpected link: {}", path.display()));
            }
            if themed_svg(path.strip_prefix(src_root).unwrap()) {
                let content =
                    fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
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
        return Err(format!(
            "No SVG templates found in '{}'",
            src_root.display()
        ));
    }

    Ok(list)
}

pub(super) fn matches_templates(active: &Path, templates: &[SvgTemplate]) -> io::Result<bool> {
    let mut count = 0;
    for theme in ["theme-light", "theme-dark"] {
        let dir = active.join(theme);
        if is_reparse_point(&dir) {
            return Err(io::Error::other("Unexpected theme link"));
        }
        if !dir.try_exists()? {
            return Ok(false);
        }
        for item in fs::read_dir(dir)? {
            let item = item?;
            if themed_svg(&Path::new(theme).join(item.file_name())) {
                if is_reparse_point(&item.path()) {
                    return Err(io::Error::other("Unexpected SVG link"));
                }
                count += 1;
            }
        }
    }
    if count != templates.len() {
        return Ok(false);
    }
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

pub(super) fn replace_color_ignore_case(src: &str, old_hex: &str, new_hex: &str) -> String {
    let mut result = String::with_capacity(src.len());
    let mut start = 0;
    for (i, _) in src.match_indices('#') {
        let end = i + old_hex.len();
        if src
            .get(i..end)
            .is_some_and(|s| s.eq_ignore_ascii_case(old_hex))
        {
            result.push_str(&src[start..i]);
            result.push_str(new_hex);
            start = end;
        }
    }
    result.push_str(&src[start..]);
    result
}
