//! Preferencje aplikacji Mail (`~/.config/luna/email-prefs.conf`).
//!
//! Plik jest tekstowy (`klucz = wartość`), bez haseł — konta i hasła dalej
//! mieszkają w `email.conf` (`account.rs`).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use libluna_core::config;

/// Domyślny odstęp sprawdzania nowej poczty.
pub const DEFAULT_POLL_SECONDS: u64 = 60;
/// Najmniejszy/dopuszczalny odstęp sprawdzania poczty.
pub const MIN_POLL_SECONDS: u64 = 15;
pub const MAX_POLL_SECONDS: u64 = 3600;

/// Ustawienia aplikacji (wspólne dla wszystkich kont).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailPrefs {
    /// Automatyczny podpis dopisywany do nowych wiadomości, odpowiedzi i przekazań.
    pub signature: String,
    /// Powiadomienia systemowe o nowej poczcie.
    pub notifications: bool,
    /// Automatyczne pobieranie zdalnych obrazów w wiadomościach.
    pub load_remote_images: bool,
    /// Nazwa folderu „Wysłane”; puste = wykryj automatycznie.
    pub sent_folder: String,
    /// Nazwa folderu „Archiwum”; puste = wykryj automatycznie.
    pub archive_folder: String,
    /// Co ile sekund sprawdzać nową pocztę (tło).
    pub poll_seconds: u64,
}

impl Default for MailPrefs {
    fn default() -> Self {
        Self {
            signature: String::new(),
            notifications: true,
            load_remote_images: false,
            sent_folder: String::new(),
            archive_folder: String::new(),
            poll_seconds: DEFAULT_POLL_SECONDS,
        }
    }
}

impl MailPrefs {
    pub fn path() -> Option<PathBuf> {
        config::config_file("email-prefs.conf")
    }

    pub fn load() -> Self {
        Self::path()
            .and_then(|path| Self::load_from(&path))
            .unwrap_or_default()
    }

    pub fn load_from(path: &Path) -> Option<Self> {
        let text = fs::read_to_string(path).ok()?;
        let mut prefs = Self::default();
        for (key, value) in config::parse_pairs(&text) {
            match key.as_str() {
                "signature" => prefs.signature = unescape(&value),
                "notifications" => prefs.notifications = parse_bool(&value).unwrap_or(true),
                "load_remote_images" => {
                    prefs.load_remote_images = parse_bool(&value).unwrap_or(false)
                }
                "sent_folder" => prefs.sent_folder = value,
                "archive_folder" => prefs.archive_folder = value,
                "poll_seconds" => {
                    if let Ok(seconds) = value.parse::<u64>() {
                        prefs.poll_seconds = seconds;
                    }
                }
                _ => {}
            }
        }
        prefs.clamp();
        Some(prefs)
    }

    pub fn save(&self) -> io::Result<()> {
        let Some(path) = Self::path() else {
            return Ok(());
        };
        self.save_to(&path)
    }

    pub fn save_to(&self, path: &Path) -> io::Result<()> {
        let mut prefs = self.clone();
        prefs.clamp();
        let text = format!(
            "# Mail — ustawienia aplikacji\n\
             signature = {}\n\
             notifications = {}\n\
             load_remote_images = {}\n\
             sent_folder = {}\n\
             archive_folder = {}\n\
             poll_seconds = {}\n",
            escape(&prefs.signature),
            prefs.notifications,
            prefs.load_remote_images,
            prefs.sent_folder.trim(),
            prefs.archive_folder.trim(),
            prefs.poll_seconds,
        );
        config::save_atomic(path, &text)
    }

    /// Ogranicza interwał do bezpiecznego zakresu.
    pub fn clamp(&mut self) {
        self.poll_seconds = self.poll_seconds.clamp(MIN_POLL_SECONDS, MAX_POLL_SECONDS);
    }

    pub fn poll_interval(&self) -> Duration {
        Duration::from_secs(self.poll_seconds.clamp(MIN_POLL_SECONDS, MAX_POLL_SECONDS))
    }
}

fn parse_bool(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// Podpis trzymamy w jednej linii pliku — nowe linie i ukośniki escapujemy.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            other => out.push(other),
        }
    }
    out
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
    fn defaults_are_sane() {
        let prefs = MailPrefs::default();
        assert!(prefs.notifications);
        assert!(!prefs.load_remote_images);
        assert_eq!(prefs.poll_seconds, DEFAULT_POLL_SECONDS);
        assert!(prefs.signature.is_empty());
    }

    #[test]
    fn roundtrips_preferences() {
        let dir = std::env::temp_dir().join(format!("luna-email-prefs-{}", std::process::id()));
        let path = dir.join("email-prefs.conf");
        let prefs = MailPrefs {
            signature: "Pozdrawiam,\nPatryk".to_owned(),
            notifications: false,
            load_remote_images: true,
            sent_folder: "Sent Items".to_owned(),
            archive_folder: "Old".to_owned(),
            poll_seconds: 120,
        };
        prefs.save_to(&path).expect("zapis");
        let loaded = MailPrefs::load_from(&path).expect("odczyt");
        assert_eq!(loaded, prefs);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn clamps_poll_interval() {
        let mut prefs = MailPrefs {
            poll_seconds: 1,
            ..MailPrefs::default()
        };
        prefs.clamp();
        assert_eq!(prefs.poll_seconds, MIN_POLL_SECONDS);
        prefs.poll_seconds = 99_999;
        prefs.clamp();
        assert_eq!(prefs.poll_seconds, MAX_POLL_SECONDS);
    }

    #[test]
    fn parses_boolean_variants() {
        assert_eq!(parse_bool("true"), Some(true));
        assert_eq!(parse_bool("0"), Some(false));
        assert_eq!(parse_bool("OFF"), Some(false));
        assert_eq!(parse_bool("?"), None);
    }
}
