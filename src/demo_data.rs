//! Dane demonstracyjne (tryb bez konta) z możliwością nadpisania przez dystrybucję.
//!
//! Wbudowany zestaw żyje w `data/demo.conf` i jest aktualizowany razem z
//! LunaDesktop. Dystrybucja może położyć własny plik tylko z wybranymi kluczami;
//! brakujące pola dalej pochodzą z wbudowanego zestawu, więc aktualizacje
//! aplikacji nie kasują brandingu ani treści dystrybucji.

use std::collections::HashMap;
use std::path::PathBuf;

use libluna_core::config;

/// Wbudowany zestaw demo — aktualizowany razem z aplikacją.
pub const EMBEDDED_DEMO: &str = include_str!("../data/demo.conf");

/// Nadpisania danych demo (klucz → wartość).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DemoData {
    values: HashMap<String, String>,
}

impl DemoData {
    /// Wbudowany zestaw bez czytania plików systemowych (testy/podglądy).
    pub fn builtin() -> Self {
        Self::parse(EMBEDDED_DEMO)
    }

    /// Wbudowany zestaw + pliki dystrybucji/użytkownika (od najniższego priorytetu).
    pub fn load() -> Self {
        let mut data = Self::builtin();
        for path in search_paths().iter().rev() {
            if let Ok(text) = std::fs::read_to_string(path) {
                data.overlay(&text);
            }
        }
        data
    }

    pub fn parse(src: &str) -> Self {
        let mut data = Self::default();
        data.overlay(src);
        data
    }

    /// Nakłada kolejną warstwę `klucz = wartość`; puste/nieznane klucze są ignorowane.
    pub fn overlay(&mut self, src: &str) {
        for (key, value) in config::parse_pairs(src) {
            if key.is_empty() {
                continue;
            }
            self.values.insert(key, unescape(&value));
        }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    pub fn field(&self, id: &str, name: &str) -> String {
        self.get(&format!("{id}.{name}"))
            .unwrap_or_default()
            .to_owned()
    }

    pub fn me(&self, name: &str) -> String {
        self.get(&format!("me.{name}"))
            .unwrap_or_default()
            .to_owned()
    }
}

/// Pliki nadpisujące dane demo, od najwyższego priorytetu.
pub fn search_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(custom) = std::env::var_os("LUNA_EMAIL_DEMO").filter(|value| !value.is_empty()) {
        paths.push(PathBuf::from(custom));
    }
    if let Some(data) = std::env::var_os("XDG_DATA_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|value| !value.is_empty())
                .map(|home| PathBuf::from(home).join(".local/share"))
        })
    {
        paths.push(data.join("luna/email/demo.conf"));
    }
    paths.push(PathBuf::from("/etc/luna/email-demo.conf"));
    paths.push(PathBuf::from("/usr/local/share/luna/email/demo.conf"));
    if let Some(dirs) = std::env::var_os("XDG_DATA_DIRS").filter(|value| !value.is_empty()) {
        for dir in std::env::split_paths(&dirs) {
            paths.push(dir.join("luna/email/demo.conf"));
        }
    }
    paths.push(PathBuf::from("/usr/share/luna/email/demo.conf"));
    paths
}

/// Wczytuje warstwy z podanych ścieżek (pomaga w testach).
pub fn load_from_paths(paths: &[PathBuf]) -> DemoData {
    let mut data = DemoData::builtin();
    for path in paths.iter().rev() {
        if let Ok(text) = std::fs::read_to_string(path) {
            data.overlay(&text);
        }
    }
    data
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_demo_is_a_single_lorem_ipsum_message() {
        let data = DemoData::builtin();
        assert_eq!(data.field("demo-1", "from_name"), "Lorem Ipsum");
        assert_eq!(data.field("demo-1", "from_addr"), "lorem@example.org");
        assert_eq!(data.field("demo-1", "subject"), "Lorem Ipsum");
        assert!(data
            .field("demo-1", "body")
            .to_lowercase()
            .contains("lorem ipsum"));
        for id in [
            "demo-2", "demo-3", "demo-4", "demo-5", "sent-1", "trash-1", "arch-1",
        ] {
            assert!(
                data.field(id, "subject").is_empty(),
                "{id} nie powinno być w demo"
            );
        }
    }

    #[test]
    fn overlay_keeps_builtin_fields_for_omitted_keys() {
        let mut data = DemoData::builtin();
        let old_subject = data.field("demo-1", "subject");
        data.overlay(
            "demo-2.from_name = Gamindese\ndemo-1.subject = Nasze wydanie\ndemo-1.body = Pierwsza linia\\nDruga linia",
        );
        assert_eq!(data.field("demo-2", "from_name"), "Gamindese");
        assert_eq!(data.field("demo-1", "subject"), "Nasze wydanie");
        assert_eq!(data.field("demo-1", "body"), "Pierwsza linia\nDruga linia");
        assert!(!old_subject.is_empty());
        assert_eq!(data.field("demo-4", "from_name"), "");
    }

    #[test]
    fn search_paths_include_distro_and_user_override() {
        let paths = search_paths();
        let joined: Vec<String> = paths
            .iter()
            .map(|path| path.display().to_string())
            .collect();
        assert!(joined
            .iter()
            .any(|path| path == "/etc/luna/email-demo.conf"));
        assert!(joined
            .iter()
            .any(|path| path == "/usr/share/luna/email/demo.conf"));
        assert!(joined
            .iter()
            .any(|path| path.ends_with("luna/email/demo.conf") && path.contains(".local/share")));
    }

    #[test]
    fn load_from_paths_applies_higher_priority_last() {
        let dir = std::env::temp_dir().join(format!("luna-email-demo-{}", std::process::id()));
        let low = dir.join("low.conf");
        let high = dir.join("high.conf");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&low, "demo-5.from_name = Low\ndemo-4.from_name = Z low\n").unwrap();
        std::fs::write(&high, "demo-5.from_name = High\n").unwrap();
        // `search_paths`/`load_from_paths` mają kolejność od najwyższego priorytetu.
        let data = load_from_paths(&[high, low]);
        assert_eq!(data.field("demo-5", "from_name"), "High");
        assert_eq!(data.field("demo-4", "from_name"), "Z low");
        let _ = std::fs::remove_dir_all(dir);
    }
}
