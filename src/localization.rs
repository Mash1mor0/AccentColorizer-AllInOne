//! UI-only language preference; worker request format is unchanged.
use std::{fs, io, path::PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Language {
    #[default]
    English,
    Russian,
}
impl Language {
    pub(crate) fn from_russian(russian: bool) -> Self {
        if russian {
            Self::Russian
        } else {
            Self::English
        }
    }
    pub(crate) fn is_russian(self) -> bool {
        self == Self::Russian
    }
    pub(crate) fn text<'a>(self, en: &'a str, ru: &'a str) -> &'a str {
        if self.is_russian() { ru } else { en }
    }
    fn path() -> io::Result<PathBuf> {
        Ok(crate::settings::profile_path()?.with_file_name("language.v1"))
    }
    fn parse(value: &str) -> Self {
        if value.trim() == "ru" {
            Self::Russian
        } else {
            Self::English
        }
    }
    pub(crate) fn load() -> Self {
        Self::path()
            .and_then(fs::read_to_string)
            .map(|s| Self::parse(&s))
            .unwrap_or_default()
    }
    pub(crate) fn save(self) -> io::Result<()> {
        crate::settings::write_profile(&Self::path()?, self.text("en", "ru").as_bytes())
    }
    pub(crate) fn ready(self) -> &'static str {
        self.text("Ready", "Готово к настройке")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn english_is_default_and_language_constants_round_trip() {
        assert_eq!(Language::default(), Language::English);
        assert_eq!(Language::parse(""), Language::English);
        assert_eq!(Language::parse("en"), Language::English);
        assert_eq!(Language::parse("ru\n"), Language::Russian);
        for lang in [Language::English, Language::Russian] {
            assert_eq!(Language::parse(lang.text("en", "ru")), lang);
        }
    }

    #[test]
    fn language_preference_can_be_replaced_without_changing_worker_settings() {
        let folder =
            std::env::temp_dir().join(format!("accent-language-test-{}", std::process::id()));
        let file = folder.join("language.v1");
        crate::settings::write_profile(&file, b"en").unwrap();
        assert_eq!(
            Language::parse(&std::fs::read_to_string(&file).unwrap()),
            Language::English
        );
        crate::settings::write_profile(&file, b"ru").unwrap();
        assert_eq!(
            Language::parse(&std::fs::read_to_string(&file).unwrap()),
            Language::Russian
        );
        std::fs::remove_file(file).unwrap();
        std::fs::remove_dir(folder).unwrap();
    }
}
