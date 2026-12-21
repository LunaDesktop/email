//! `luna-email` — klient poczty środowiska Luna.

use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    luna_email::install_crypto_provider();
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Tryb tła: bez okna, tylko sprawdzanie skrzynki i powiadomienia.
    //
    // Headless mode: no window, only inbox polling and notifications.
    if args.iter().any(|arg| arg == "--daemon") {
        return luna_email::run_daemon();
    }
    // `mailto:` z Ustawień/`xdg-email` albo jawne `--to/--subject/--attach`.
    match luna_email::cli::parse(args) {
        Some(request) => luna_email::run_email_with(request),
        None => luna_email::run_email(),
    }
}
