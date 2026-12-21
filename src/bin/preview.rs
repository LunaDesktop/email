//! Headless-podglądy `luna-email` do dokumentacji (bez kompozytora).
//!
//! Uruchom: `cargo run --bin preview`
//! → `docs/images/email-inbox.png`, `email-compose.png`, `email-account.png`,
//!   `email-about.png`, `email-narrow.png`.

use std::cell::RefCell;
use std::error::Error;
use std::path::PathBuf;
use std::rc::Rc;

use libluna_core::{Size, Theme};
use libluna_i18n::LunaI18n;
use libluna_render::{Scene, SoftwareRenderer, TextEngine, TextLayout};
use luna_email::account::Account;
use luna_email::app::{App, ComposeField, View};
use luna_email::cli::ComposeRequest;
use luna_email::model::AttachmentInfo;
use luna_email::ui;

const WIDE: Size = Size {
    width: 1080.0,
    height: 720.0,
};
const NARROW: Size = Size {
    width: 640.0,
    height: 620.0,
};

fn main() -> Result<(), Box<dyn Error>> {
    let mut i18n = luna_email::i18n::new("pl");
    i18n.reload_catalogs();
    let i18n = Rc::new(RefCell::new(i18n));

    let text = TextEngine::system();
    let dark = Theme::dark();

    let mut inbox = demo(&i18n);
    inbox.selected = 0;
    save(&mut inbox, WIDE, &dark, &text, "email-inbox.png")?;

    let mut compose = demo(&i18n);
    compose.compose_new();
    compose
        .compose
        .to
        .set_text("gamindese@example.org, zespol@paganlinux.org");
    compose
        .compose
        .subject
        .set_text("Re: Projekt graficzny na piątek");
    compose.compose.body.set_text(
        "Cześć Gamindese,\n\nprojekt wygląda świetnie — wariant ciemny jest dużo lepszy. \
         Wysyłam uwagi do ikon w załączniku. Podoba mi się też nowy układ listy \
         wiadomości: jest czytelniejszy niż poprzedni, a kolumny nie uciekają za \
         krawędź okna nawet przy długich tematach.\n\nDzięki!",
    );
    compose.compose.field = ComposeField::Body;
    compose.compose.focus();
    save(&mut compose, WIDE, &dark, &text, "email-compose.png")?;

    let mut account = demo(&i18n);
    account.open_account_settings();
    account.account_form.email.set_text("patryk@paganlinux.org");
    account.account_form.display.set_text("Patryk");
    account.account_form.login.set_text("patryk@paganlinux.org");
    account.account_form.password.set_text("hasło-aplikacji");
    account
        .account_form
        .imap_host
        .set_text("imap.paganlinux.org");
    account
        .account_form
        .smtp_host
        .set_text("smtp.paganlinux.org");
    save(&mut account, WIDE, &dark, &text, "email-account.png")?;

    let mut about = demo(&i18n);
    about.view = View::About;
    save(&mut about, WIDE, &dark, &text, "email-about.png")?;

    let mut prefs = demo(&i18n);
    prefs.prefs.signature = "Pozdrawiam, Patryk".to_owned();
    prefs.prefs.sent_folder = "Wysłane".to_owned();
    prefs.open_prefs();
    save(&mut prefs, WIDE, &dark, &text, "email-prefs.png")?;

    let mut accounts = demo(&i18n);
    accounts
        .store
        .accounts
        .push(Account::from_email("praca@example.org"));
    accounts
        .store
        .accounts
        .push(Account::from_email("dom@example.org"));
    accounts.store.set_active(0);
    accounts.rebuild_account_menu();
    accounts.account_menu_open = true;
    // Konta są prawdziwe, więc stopka nie powinna mówić „Tryb demo”.
    accounts.demo = false;
    save(&mut accounts, WIDE, &dark, &text, "email-accounts.png")?;

    // Ten sam formularz, który otwiera Ustawienia → „Wyślij raport” (mailto:).
    let mut report = demo(&i18n);
    report.apply_compose_request(ComposeRequest {
        to: vec!["luna@mijsys.pl".to_owned()],
        cc: Vec::new(),
        bcc: Vec::new(),
        subject: "[luna-report] Luna 0.1.0 (system+session)".to_owned(),
        body: "Opis problemu:\nPanel znika po odłączeniu monitora.\n\nRaport został zapisany obok i dołączony jako załącznik.\n\nSekcje: system, session".to_owned(),
        attachments: Vec::new(),
    });
    report.compose.attachments.push(AttachmentInfo {
        name: "luna-report.txt".to_owned(),
        mime: "text/plain".to_owned(),
        size: 4_096,
        data: Vec::new(),
    });
    save(&mut report, WIDE, &dark, &text, "email-report.png")?;

    let mut narrow = demo(&i18n);
    narrow.sidebar_visible = false;
    narrow.selected = 1;
    save(&mut narrow, NARROW, &dark, &text, "email-narrow.png")?;

    Ok(())
}

fn demo(i18n: &Rc<RefCell<LunaI18n>>) -> App {
    let mut app = App::demo_with_i18n(Rc::clone(i18n));
    app.load_demo();
    app
}

fn save(
    app: &mut App,
    size: Size,
    theme: &Theme,
    text: &dyn TextLayout,
    name: &str,
) -> Result<(), Box<dyn Error>> {
    let mut scene = Scene::new();
    ui::paint(app, &mut scene, size, theme, text);

    let width = size.width.round() as u32;
    let height = size.height.round() as u32;
    let mut renderer = SoftwareRenderer::new(width, height);
    renderer.draw(&scene, 1.0, theme.colors.window_bg);
    let png = renderer.encode_png().ok_or("nie udało się zakodować PNG")?;
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/images")
        .join(name);
    std::fs::write(&path, png)?;
    println!("saved {}", path.display());
    Ok(())
}
