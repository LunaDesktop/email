//! Mail — klasyczny klient poczty dla środowiska Luna.
//!
//! Aplikacja jest cienką warstwą nad `email-lib` (Pimalaya): IMAP odpowiada za
//! foldery i wiadomości, SMTP za wysyłkę. Sieć działa w osobnym wątku, więc
//! rysowanie nigdy nie czeka na serwer — UI dostaje gotowe, własne typy.

pub mod account;
pub mod app;
pub mod backend;
pub mod cli;
pub mod demo_data;
pub mod html;
pub mod images;
pub mod model;
pub mod notify;
pub mod prefs;
pub mod rich;
pub mod ui;

use std::cell::RefCell;
use std::collections::HashSet;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use backend::{Command, MailWorker, Reply};
use model::FolderKind;
use prefs::MailPrefs;

/// Wybiera procesowy provider TLS dla `rustls`.
///
/// `email-lib` włącza `ring`, a `ureq` dodatkowo `aws-lc-rs`; przy obu
/// feature'ach `rustls` nie potrafi sam wybrać providera i panikuje przy
/// pierwszym połączeniu IMAP/SMTP. Wybieramy `aws-lc-rs` jawnie, raz na proces.
pub fn install_crypto_provider() {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    });
}

/// Binarka `luna-email`.
pub fn run_email() -> Result<(), Box<dyn Error>> {
    app::run(None)
}

/// Start z gotowym szkicem (`mailto:` albo `--to/--subject/--attach`).
pub fn run_email_with(request: cli::ComposeRequest) -> Result<(), Box<dyn Error>> {
    app::run(Some(request))
}

/// Tryb tła (`luna-email --daemon`): bez okna sprawdza skrzynkę i wysyła
/// powiadomienia systemowe o nowych wiadomościach.
///
/// Headless mode: polls the inbox and posts desktop notifications; no window.
pub fn run_daemon() -> Result<(), Box<dyn Error>> {
    // Jeden demon na sesję — drugi egzemplarz kończy się po cichu.
    //
    // One daemon per session; a second instance exits silently.
    let Some(_lock) = DaemonLock::acquire() else {
        return Ok(());
    };

    let store = account::AccountStore::load();
    let Some(account) = store.active_account().cloned() else {
        eprintln!("luna-email --daemon: brak skonfigurowanego konta");
        return Ok(());
    };
    if !account.is_complete() {
        eprintln!("luna-email --daemon: konfiguracja konta jest niekompletna");
        return Ok(());
    }

    let i18n = Rc::new(RefCell::new(crate::i18n::from_config()));
    let worker = MailWorker::spawn_with_i18n(account, None, &i18n);
    worker.send(Command::Connect);
    let mut prefs = MailPrefs::load();
    let mut prefs_checked = Instant::now();

    let mut inbox: Option<String> = None;
    let mut baseline: Option<HashSet<String>> = None;
    let mut last_check = Instant::now() - prefs.poll_interval();
    let mut last_connect = Instant::now();

    loop {
        if prefs_checked.elapsed() >= Duration::from_secs(2) {
            prefs = MailPrefs::load();
            prefs_checked = Instant::now();
        }
        for reply in worker.drain() {
            match reply {
                Reply::Folders(folders) => {
                    inbox = folders
                        .iter()
                        .find(|folder| folder.kind == FolderKind::Inbox)
                        .map(|folder| folder.name.clone());
                    // Pierwsze sprawdzenie tylko ustala bazę — bez toasta.
                    baseline = None;
                    last_check = Instant::now() - prefs.poll_interval();
                }
                Reply::NewMail { items, .. } => {
                    let ids: HashSet<String> = items.iter().map(|item| item.id.clone()).collect();
                    if let Some(previous) = baseline.replace(ids) {
                        let fresh: Vec<_> = items
                            .iter()
                            .filter(|message| !previous.contains(&message.id))
                            .collect();
                        if let Some(newest) = fresh.iter().max_by_key(|message| message.date) {
                            if prefs.notifications {
                                notify::new_mail(
                                    fresh.len(),
                                    Some((newest.sender(), newest.subject.as_str())),
                                    &i18n.borrow(),
                                );
                            }
                        }
                    }
                }
                Reply::Error { context, message } => {
                    // Błąd sieci nie kończy demona — próbujemy dalej.
                    eprintln!("luna-email --daemon: {context}: {message}");
                }
                _ => {}
            }
        }

        if let Some(folder) = &inbox {
            if last_check.elapsed() >= prefs.poll_interval() {
                worker.send(Command::CheckNew {
                    folder: folder.clone(),
                });
                last_check = Instant::now();
            }
        } else if last_connect.elapsed() >= Duration::from_secs(60) {
            // Nie udało się połączyć (albo połączenie padło) — ponawiamy.
            worker.send(Command::Connect);
            last_connect = Instant::now();
        }

        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Blokada jednego demona na sesję (plik z PID w `XDG_RUNTIME_DIR`).
///
/// `None`, gdy inny żywy proces trzyma blokadę.
struct DaemonLock {
    path: PathBuf,
}

impl DaemonLock {
    fn acquire() -> Option<Self> {
        let dir = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let path = dir.join("luna-email-daemon.lock");
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(pid) = text.trim().parse::<u32>() {
                if Path::new(&format!("/proc/{pid}")).exists() {
                    return None;
                }
            }
        }
        std::fs::write(&path, std::process::id().to_string()).ok()?;
        Some(Self { path })
    }
}

impl Drop for DaemonLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

pub mod i18n;
