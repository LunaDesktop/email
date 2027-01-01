//! Rysowanie i obsługa wejścia klienta poczty.
//!
//! Układ liczymy w jednym miejscu ([`layout`]), więc trafienia klawiszy i myszy
//! nie mogą się rozjechać z pikselami. Widok jest trójdzielny: foldery, lista
//! wiadomości, podgląd — przy węższym oknie pasek boczny znika pierwszy.

use std::time::{Duration, Instant};

use libluna_core::style::weight;
use libluna_core::{
    ButtonState, Color, Event, IconTheme, Insets, KeyEvent, Point, PointerButton, Rect, Size,
    Theme, WindowEvent,
};
use libluna_render::{Scene, TextLayout};
use libluna_widgets::{
    edge_scrollbar_viewport, glass, hover_fill, paint_frosted_panel, paint_icon_themed,
    paint_inner_surface, paint_overlay_scrollbar, scrollbar_hover_at, sidebar_icon, wrap_text,
    Avatar, Button, ButtonVariant, ControlsSide, HeaderBar, IconName, PaintCtx, Switch,
    WindowControl,
};

use crate::app::{sender_initials, AccountField, App, ComposeField, Hit, PrefsField, View};
use crate::model::{format_full_date, format_when, FolderKind};
use crate::rich;

/// Wysokość wiersza listy wiadomości (wspólna z przewijaniem i trafieniami).
pub const MESSAGE_ROW_HEIGHT: f64 = 78.0;
const FOLDER_ROW_HEIGHT: f64 = 36.0;
/// Wysokość wiersza w modalu wyboru załączników.
const ATTACH_ROW: f64 = 28.0;
const SIDEBAR_WIDTH: f64 = 236.0;
const FOOTER_HEIGHT: f64 = 28.0;
const BUTTON: f64 = 32.0;
/// Margines okna wokół kart (pasek boczny, lista, podgląd).
const CONTENT_MARGIN: f64 = 10.0;
/// Odstęp między kartami trójdzielnego widoku.
const PANE_GAP: f64 = 10.0;
/// Wysokość nagłówka karty listy wiadomości.
const LIST_HEADER_H: f64 = 48.0;
/// Szerokość przycisku „Nowa wiadomość” w szerokim oknie.
const COMPOSE_BUTTON_W: f64 = 148.0;
/// Próg gestu przesunięcia wiadomości (piksele gładzika).
const SWIPE_THRESHOLD: f64 = 96.0;

// Keysyms XKB.
const KEY_ESCAPE: u32 = 0xff1b;
const KEY_RETURN: u32 = 0xff0d;
const KEY_KP_ENTER: u32 = 0xff8d;
const KEY_TAB: u32 = 0xff09;
const KEY_BACKSPACE: u32 = 0xff08;
const KEY_DELETE: u32 = 0xffff;
const KEY_UP: u32 = 0xff52;
const KEY_DOWN: u32 = 0xff54;
const KEY_LEFT: u32 = 0xff51;
const KEY_RIGHT: u32 = 0xff53;
const KEY_HOME: u32 = 0xff50;
const KEY_END: u32 = 0xff57;
const KEY_PAGE_UP: u32 = 0xff55;
const KEY_PAGE_DOWN: u32 = 0xff56;
const KEY_F1: u32 = 0xffbe;
const KEY_F5: u32 = 0xffc2;
const KEY_A: u32 = 0x61;
const KEY_C: u32 = 0x63;
const KEY_F: u32 = 0x66;
const KEY_N: u32 = 0x6e;
const KEY_Q: u32 = 0x71;
const KEY_R: u32 = 0x72;
const KEY_S: u32 = 0x73;
const KEY_U: u32 = 0x75;
const KEY_V: u32 = 0x76;
const KEY_X: u32 = 0x78;

/// Geometria okna.
#[derive(Debug, Clone, Copy)]
struct Layout {
    header: Rect,
    sidebar: Option<Rect>,
    list: Rect,
    preview: Rect,
    footer: Rect,
    compose_btn: Rect,
    refresh_btn: Rect,
    search_btn: Rect,
    menu_btn: Rect,
    sidebar_btn: Rect,
    search_field: Option<Rect>,
    /// Obszar treści poniżej paska tytułu (formularze, podgląd).
    content: Rect,
}

fn layout(app: &App, size: Size, theme: &Theme) -> Layout {
    let header = Rect::from_xywh(0.0, 0.0, size.width, theme.metrics.headerbar.height);
    let bar = HeaderBar::new().controls(ControlsSide::Right);
    let available = bar.controls_layout(header, theme).content;

    let mut cursor = available.right();
    let mut take = |width: f64| {
        let rect = Rect::from_xywh(
            cursor - width,
            header.center().y - BUTTON / 2.0,
            width,
            BUTTON,
        );
        cursor -= width + 4.0;
        rect
    };
    let menu_btn = take(BUTTON);
    let search_btn = take(BUTTON);
    let refresh_btn = take(BUTTON);
    let compose_width = if size.width >= 900.0 {
        COMPOSE_BUTTON_W
    } else {
        BUTTON
    };
    let compose_btn = take(compose_width);
    let sidebar_btn = Rect::from_xywh(
        available.x() + 2.0,
        header.center().y - BUTTON / 2.0,
        BUTTON,
        BUTTON,
    );

    let search_field = app.search_active.then(|| {
        let x = sidebar_btn.right() + 8.0;
        let width = (compose_btn.x() - 8.0 - x).max(0.0);
        let height = theme
            .metrics
            .entry
            .height
            .min((header.height() - 10.0).max(26.0));
        Rect::from_xywh(x, header.center().y - height / 2.0, width, height)
    });

    let footer = Rect::from_xywh(0.0, size.height - FOOTER_HEIGHT, size.width, FOOTER_HEIGHT);
    let content_y = header.height();
    let content_height = (footer.y() - content_y).max(0.0);
    let content = Rect::from_xywh(0.0, content_y, size.width, content_height);

    // Trójdzielny widok: trzy karty z odstępami zamiast pełnoekranowych paneli.
    let area = Rect::from_xywh(
        CONTENT_MARGIN,
        content.y() + CONTENT_MARGIN,
        (size.width - 2.0 * CONTENT_MARGIN).max(1.0),
        (content.height() - 2.0 * CONTENT_MARGIN).max(1.0),
    );
    let sidebar_width = if app.sidebar_visible {
        if size.width >= 860.0 {
            SIDEBAR_WIDTH.min((area.width() * 0.42).max(180.0))
        } else {
            // Wąskie okno: pasek boczny chowa się nad treścią (drawer),
            // bo inaczej nie byłoby jak przełączyć folderu.
            SIDEBAR_WIDTH
                .min((area.width() * 0.72).max(190.0))
                .min(area.width())
        }
    } else {
        0.0
    };
    let sidebar_overlay = app.sidebar_visible && size.width < 860.0;
    let sidebar = (sidebar_width > 0.0)
        .then(|| Rect::from_xywh(area.x(), area.y(), sidebar_width, area.height()));
    let list_x = if sidebar_overlay {
        area.x()
    } else if sidebar_width > 0.0 {
        area.x() + sidebar_width + PANE_GAP
    } else {
        area.x()
    };
    let after_sidebar = (area.right() - list_x).max(1.0);
    let list_width = if after_sidebar < 620.0 {
        (after_sidebar * 0.52).max(200.0).min(after_sidebar)
    } else {
        (after_sidebar * 0.34).clamp(300.0, 400.0)
    };
    let list = Rect::from_xywh(list_x, area.y(), list_width, area.height());
    let preview_x = list.right() + PANE_GAP;
    let preview = Rect::from_xywh(
        preview_x,
        area.y(),
        (area.right() - preview_x).max(0.0),
        area.height(),
    );

    Layout {
        header,
        sidebar,
        list,
        preview,
        footer,
        compose_btn,
        refresh_btn,
        search_btn,
        menu_btn,
        sidebar_btn,
        search_field,
        content,
    }
}

/// Rysuje całą klatkę.
pub fn paint(app: &mut App, scene: &mut Scene, size: Size, theme: &Theme, text: &dyn TextLayout) {
    app.hits.clear();
    app.body_links.clear();
    let lay = layout(app, size, theme);
    scene.fill_rect(Rect::from_size(size), theme.colors.window_bg);

    let mut ctx = PaintCtx::new(scene, theme, text);
    paint_header(app, &mut ctx, &lay, size);
    match app.view {
        View::Mail => {
            // Kolejność ma znaczenie: przy wąskim oknie pasek boczny jest
            // rysowany nad treścią (drawer), więc musi iść na końcu.
            paint_list(app, &mut ctx, &lay);
            paint_preview(app, &mut ctx, &lay, size);
            paint_sidebar(app, &mut ctx, &lay);
            paint_footer(app, &mut ctx, &lay);
        }
        View::Compose => paint_compose(app, &mut ctx, &lay, size),
        View::Account => paint_account(app, &mut ctx, &lay, size),
        View::Prefs => paint_prefs(app, &mut ctx, &lay, size),
        View::About => paint_about(app, &mut ctx, &lay, size),
    }

    if app.menu_button.is_open() && app.view == View::Mail {
        let panel = menu_panel(app, lay.menu_btn, size, theme, text);
        app.menu.paint(&mut ctx, panel);
    }
    if app.account_menu_open && app.view == View::Mail {
        if let Some(panel) = account_menu_panel(app, &lay, size, theme, text) {
            app.account_menu.paint(&mut ctx, panel);
        }
    }
    if let Some(panel) = context_menu_panel(app, size, theme, text) {
        app.context_menu.paint(&mut ctx, panel);
    }
    paint_toast(app, &mut ctx, size);
    if app.attach_picker.is_some() {
        paint_attach_picker(app, &mut ctx, size);
    }
}

fn menu_panel(app: &App, anchor: Rect, size: Size, theme: &Theme, text: &dyn TextLayout) -> Rect {
    let width = app.menu.width(text, theme).max(232.0);
    app.menu.place(anchor, width, Rect::from_size(size), theme)
}

fn context_menu_panel(app: &App, size: Size, theme: &Theme, text: &dyn TextLayout) -> Option<Rect> {
    let position = app.context_menu_pos?;
    let width = app.context_menu.width(text, theme).max(200.0);
    let anchor = Rect::from_xywh(position.x, position.y, 1.0, 1.0);
    Some(
        app.context_menu
            .place(anchor, width, Rect::from_size(size), theme),
    )
}

/// Obszar kliknięcia wiersza konta w pasku bocznym.
fn account_anchor(lay: &Layout) -> Option<Rect> {
    lay.sidebar.map(|sidebar| {
        Rect::from_xywh(
            sidebar.x() + 10.0,
            sidebar.y() + 10.0,
            (sidebar.width() - 20.0).max(0.0),
            58.0,
        )
    })
}

fn is_hovered(app: &App, rect: Rect) -> bool {
    app.pointer.is_some_and(|point| rect.contains(point))
}

/// Karta panelu w standardzie libLuna (jak w Plikach i Ustawieniach).
fn paint_card(ctx: &mut PaintCtx, rect: Rect) {
    paint_frosted_panel(ctx, rect, ctx.theme.radius.large);
}

/// Mały przycisk akcji w podglądzie (ikona + opcjonalna etykieta).
fn action_pill(
    app: &App,
    ctx: &mut PaintCtx,
    rect: Rect,
    icon: IconName,
    label: Option<&str>,
    label_fg: Color,
    active: bool,
) {
    let t = ctx.theme;
    let hovered = is_hovered(app, rect);
    if active {
        ctx.scene
            .fill_rounded_rect(rect, t.radius.small, t.colors.accent.scale_alpha(0.18));
    } else if hovered {
        ctx.scene
            .fill_rounded_rect(rect, t.radius.small, hover_fill(&t));
    } else {
        paint_inner_surface(ctx, rect, t.radius.small);
    }
    let isz = 15.0;
    if let Some(label) = label {
        let ix = rect.x() + 10.0;
        paint_icon_themed(
            ctx,
            icon,
            Rect::from_xywh(ix, rect.center().y - isz / 2.0, isz, isz),
            label_fg,
            IconTheme::Monochrome,
        );
        let size = t.typography.caption.size;
        let tx = ix + isz + 6.0;
        ctx.label_left_fit(
            tx,
            rect.center().y,
            label,
            size,
            weight::MEDIUM,
            label_fg,
            (rect.right() - 8.0 - tx).max(0.0),
        );
    } else {
        paint_icon_themed(
            ctx,
            icon,
            Rect::from_xywh(
                rect.center().x - isz / 2.0,
                rect.center().y - isz / 2.0,
                isz,
                isz,
            ),
            label_fg,
            IconTheme::Monochrome,
        );
    }
}

fn account_menu_panel(
    app: &App,
    lay: &Layout,
    size: Size,
    theme: &Theme,
    text: &dyn TextLayout,
) -> Option<Rect> {
    let anchor = account_anchor(lay)?;
    let width = app.account_menu.width(text, theme).max(240.0);
    Some(
        app.account_menu
            .place(anchor, width, Rect::from_size(size), theme),
    )
}

fn paint_header(app: &mut App, ctx: &mut PaintCtx, lay: &Layout, _size: Size) {
    let bar = HeaderBar::new().controls(ControlsSide::Right);
    bar.paint(ctx, lay.header, app.controls_hover);

    let theme = *ctx.theme;
    let colors = theme.colors;
    let hover = |rect: Rect| is_hovered(app, rect);
    // Przełącznik paska bocznego — wspólna ikona libLuna jak w Files/Store/Editor.
    if hover(lay.sidebar_btn) {
        ctx.scene
            .fill_rounded_rect(lay.sidebar_btn, theme.radius.small, hover_fill(&theme));
    }
    sidebar_icon(ctx, colors.text, lay.sidebar_btn, app.sidebar_visible);

    // Lewa strona: nazwa „Mail” + bieżący folder/widok (gdy nie ma wyszukiwania).
    if lay.search_field.is_none() {
        let x = lay.sidebar_btn.right() + 10.0;
        let right = lay.compose_btn.x() - 8.0;
        let brand = app.tr("Mail");
        let brand_size = theme.typography.body.size;
        let brand_w = ctx.measure(&brand, brand_size, weight::BOLD);
        if x + brand_w < right {
            ctx.label_left(
                x,
                lay.header.center().y,
                &brand,
                brand_size,
                weight::BOLD,
                colors.text,
            );
            let context = match app.view {
                View::Mail => app.folder_name(),
                View::Compose => app.tr("New message"),
                View::Account => app.tr("Account settings"),
                View::Prefs => app.tr("Application settings"),
                View::About => app.tr("About Mail"),
            };
            let cx = x + brand_w + 10.0;
            if cx + 24.0 < right {
                ctx.label_left_fit(
                    cx,
                    lay.header.center().y + 1.0,
                    &context,
                    theme.typography.caption.size,
                    weight::NORMAL,
                    colors.dim_text,
                    (right - cx).max(0.0),
                );
            }
        }
    }

    if let Some(field) = lay.search_field {
        app.search.paint(ctx, field);
    }

    let can_compose = app.view == View::Mail;
    let compose_hovered = can_compose && hover(lay.compose_btn);
    if lay.compose_btn.width() >= BUTTON + 12.0 {
        let fill = if !can_compose {
            colors.accent.scale_alpha(0.35)
        } else if compose_hovered {
            colors.accent.lerp(Color::WHITE, 0.12)
        } else {
            colors.accent
        };
        ctx.scene
            .fill_rounded_rect(lay.compose_btn, theme.radius.medium, fill);
        let isz = 16.0;
        let ix = lay.compose_btn.x() + 14.0;
        let cy = lay.compose_btn.center().y;
        paint_icon_themed(
            ctx,
            IconName::Edit,
            Rect::from_xywh(ix, cy - isz / 2.0, isz, isz),
            colors.accent_fg,
            IconTheme::Monochrome,
        );
        let label = app.tr("New message");
        let tx = ix + isz + 8.0;
        ctx.label_left_fit(
            tx,
            cy,
            &label,
            theme.typography.caption.size,
            weight::BOLD,
            colors.accent_fg,
            (lay.compose_btn.right() - 12.0 - tx).max(0.0),
        );
    } else {
        icon_button(
            ctx,
            lay.compose_btn,
            IconName::Edit,
            can_compose,
            compose_hovered,
            can_compose,
        );
    }
    icon_button(
        ctx,
        lay.refresh_btn,
        IconName::Refresh,
        app.view == View::Mail,
        hover(lay.refresh_btn),
        false,
    );
    icon_button(
        ctx,
        lay.search_btn,
        IconName::Search,
        app.view == View::Mail,
        hover(lay.search_btn),
        app.search_active,
    );
    icon_button(
        ctx,
        lay.menu_btn,
        IconName::Menu,
        true,
        hover(lay.menu_btn),
        app.menu_button.is_open(),
    );
}

fn icon_button(
    ctx: &mut PaintCtx,
    rect: Rect,
    icon: IconName,
    enabled: bool,
    hovered: bool,
    active: bool,
) {
    let theme = *ctx.theme;
    if active && enabled {
        ctx.scene.fill_rounded_rect(
            rect,
            theme.radius.small,
            theme.colors.accent.scale_alpha(0.20),
        );
    } else if enabled && hovered {
        ctx.scene
            .fill_rounded_rect(rect, theme.radius.small, hover_fill(&theme));
    }
    let color = if !enabled {
        theme.colors.dim_text.scale_alpha(0.45)
    } else if active {
        theme.colors.accent
    } else {
        theme.colors.text
    };
    let inner = rect.deflate(Insets::symmetric(8.0, 8.0));
    // Pasek tytułu Luny jest monochromatyczny — pastelowe ikony zostają
    // w treści, ale kontrolki nie mogą wyglądać jak z innego systemu.
    paint_icon_themed(ctx, icon, inner, color, IconTheme::Monochrome);
}

fn paint_sidebar(app: &mut App, ctx: &mut PaintCtx, lay: &Layout) {
    let Some(sidebar) = lay.sidebar else {
        return;
    };
    let theme = *ctx.theme;
    let colors = theme.colors;
    paint_card(ctx, sidebar);

    // Konto na górze: karta z awatarem, nazwą i adresem. Klik otwiera listę kont.
    let account_row = account_anchor(lay).unwrap_or(Rect::ZERO);
    if app.account_menu_open || is_hovered(app, account_row) {
        ctx.scene
            .fill_rounded_rect(account_row, theme.radius.medium, hover_fill(&theme));
    } else {
        paint_inner_surface(ctx, account_row, theme.radius.medium);
    }
    let avatar_rect = Rect::from_xywh(
        account_row.x() + 10.0,
        account_row.center().y - 17.0,
        34.0,
        34.0,
    );
    Avatar::new(sender_initials_label(app)).paint(ctx, avatar_rect);
    let chevron = Rect::from_xywh(
        account_row.right() - 12.0 - 14.0,
        account_row.center().y - 7.0,
        14.0,
        14.0,
    );
    let (title, subtitle) = match app.account() {
        Some(account) if !account.display_name.trim().is_empty() => (
            account.display_name.trim().to_owned(),
            account.email.clone(),
        ),
        Some(account) => (account.email.clone(), String::new()),
        None => (app.tr("Demo mode"), app.tr("Configure an account")),
    };
    let text_x = avatar_rect.right() + 10.0;
    let text_w = (chevron.x() - 6.0 - text_x).max(0.0);
    let title_y = if subtitle.is_empty() {
        account_row.center().y
    } else {
        account_row.center().y - 9.0
    };
    ctx.label_left_fit(
        text_x,
        title_y,
        &title,
        theme.typography.body.size,
        weight::BOLD,
        colors.text,
        text_w,
    );
    if !subtitle.is_empty() {
        ctx.label_left_fit(
            text_x,
            account_row.center().y + 10.0,
            &subtitle,
            theme.typography.caption.size,
            weight::NORMAL,
            colors.dim_text,
            text_w,
        );
    }
    paint_icon_themed(
        ctx,
        IconName::ChevronRight,
        chevron,
        colors.dim_text,
        IconTheme::Monochrome,
    );
    app.hits.push((Hit::AccountMenu, account_row));

    let folders_label = app.tr("Folders");
    let mut y = account_row.bottom() + 14.0;
    ctx.label_left(
        sidebar.x() + 16.0,
        y + 6.0,
        &folders_label,
        theme.typography.caption.size,
        weight::BOLD,
        colors.dim_text,
    );
    y += 20.0;
    let starred_label = app.tr("Starred");
    for (index, folder) in app.folders.iter().enumerate() {
        let row = Rect::from_xywh(
            sidebar.x() + 8.0,
            y,
            (sidebar.width() - 16.0).max(0.0),
            FOLDER_ROW_HEIGHT,
        );
        let selected = index == app.folder_index;
        if selected {
            ctx.scene
                .fill_rounded_rect(row, theme.radius.medium, colors.accent);
        } else if is_hovered(app, row) {
            ctx.scene
                .fill_rounded_rect(row, theme.radius.medium, hover_fill(&theme));
        }
        let fg = if selected {
            colors.accent_fg
        } else {
            colors.text
        };
        let icon = folder_icon(folder.kind, &folder.name, &starred_label);
        let icon_rect = Rect::from_xywh(row.x() + 10.0, row.center().y - 8.0, 16.0, 16.0);
        paint_icon_themed(ctx, icon, icon_rect, fg, IconTheme::Monochrome);
        let count = if index == app.folder_index {
            app.messages.iter().filter(|item| !item.seen).count()
        } else {
            folder.unread
        };
        let right = row.right() - 10.0;
        let count_w = if count > 0 {
            let text = count.to_string();
            let size = theme.typography.caption.size - 1.0;
            let badge_w = ctx.measure(&text, size, weight::BOLD).max(10.0) + 12.0;
            let badge = Rect::from_xywh(right - badge_w, row.center().y - 9.0, badge_w, 18.0);
            let (badge_bg, badge_fg) = if selected {
                (colors.accent_fg.scale_alpha(0.22), colors.accent_fg)
            } else {
                (colors.accent.scale_alpha(0.16), colors.accent)
            };
            ctx.scene
                .fill_rounded_rect(badge, badge.height() / 2.0, badge_bg);
            ctx.label_center(
                badge.center().x,
                badge.center().y,
                &text,
                size,
                weight::BOLD,
                badge_fg,
            );
            badge_w + 6.0
        } else {
            0.0
        };
        ctx.label_left_fit(
            icon_rect.right() + 10.0,
            row.center().y,
            &folder.name,
            theme.typography.body.size,
            if selected {
                weight::BOLD
            } else {
                weight::NORMAL
            },
            fg,
            (right - count_w - (icon_rect.right() + 10.0)).max(0.0),
        );
        app.hits.push((Hit::Folder(index), row));
        y += FOLDER_ROW_HEIGHT + 2.0;
    }
}

fn sender_initials_label(app: &App) -> String {
    app.account()
        .map(|account| {
            if account.display_name.trim().is_empty() {
                account.email.clone()
            } else {
                account.display_name.clone()
            }
        })
        .map(|name| crate::model::initials(&name))
        .unwrap_or_else(|| "DM".to_owned())
}

fn folder_icon(kind: FolderKind, name: &str, starred_label: &str) -> IconName {
    match kind {
        FolderKind::Inbox => IconName::Mail,
        FolderKind::Sent => IconName::ChevronRight,
        FolderKind::Drafts => IconName::Edit,
        FolderKind::Trash => IconName::Trash,
        FolderKind::Archive => IconName::Archive,
        FolderKind::Custom => {
            if name.eq_ignore_ascii_case(starred_label) || name.eq_ignore_ascii_case("Starred") {
                IconName::Star
            } else {
                IconName::Document
            }
        }
    }
}

fn paint_list(app: &mut App, ctx: &mut PaintCtx, lay: &Layout) {
    let list = lay.list;
    if list.width() <= 0.0 {
        return;
    }
    if app
        .swipe_at
        .is_some_and(|at| at.elapsed() >= Duration::from_millis(450))
    {
        app.swipe_dx = 0.0;
        app.swipe_row = None;
        app.swipe_at = None;
    }
    let theme = *ctx.theme;
    let colors = theme.colors;
    paint_card(ctx, list);

    // Nagłówek karty listy: folder + liczba wiadomości.
    let header = Rect::from_xywh(
        list.x() + 8.0,
        list.y() + 4.0,
        (list.width() - 16.0).max(0.0),
        LIST_HEADER_H - 8.0,
    );
    let icon_tile = Rect::from_xywh(header.x(), header.center().y - 13.0, 26.0, 26.0);
    ctx.scene.fill_rounded_rect(
        icon_tile,
        theme.radius.small,
        colors.accent.scale_alpha(0.16),
    );
    let starred_label = app.tr("Starred");
    let current_icon = app
        .folders
        .get(app.folder_index)
        .map(|folder| folder_icon(folder.kind, &folder.name, &starred_label))
        .unwrap_or(IconName::Mail);
    paint_icon_themed(
        ctx,
        current_icon,
        Rect::from_xywh(
            icon_tile.center().x - 8.0,
            icon_tile.center().y - 8.0,
            16.0,
            16.0,
        ),
        colors.accent,
        IconTheme::Monochrome,
    );
    let folder_name = app.folder_name();
    let count_text = format!("{} {}", app.visible.len(), app.tr("messages"));
    let count_w = ctx.measure(&count_text, theme.typography.caption.size, weight::NORMAL);
    ctx.label_right(
        header.right() - 2.0,
        header.center().y,
        &count_text,
        theme.typography.caption.size,
        weight::NORMAL,
        colors.dim_text,
    );
    ctx.label_left_fit(
        icon_tile.right() + 10.0,
        header.center().y,
        &folder_name,
        theme.typography.body.size,
        weight::BOLD,
        colors.text,
        (header.right() - count_w - 10.0 - (icon_tile.right() + 10.0)).max(0.0),
    );
    ctx.scene.fill_rect(
        Rect::from_xywh(
            header.x(),
            list.y() + LIST_HEADER_H - 1.0,
            header.width(),
            1.0,
        ),
        colors.border.scale_alpha(0.55),
    );

    let rows_top = list.y() + LIST_HEADER_H;
    let rows_h = app.visible.len() as f64 * MESSAGE_ROW_HEIGHT;
    let viewport_h = (list.height() - LIST_HEADER_H - 10.0).max(0.0);
    app.list_viewport = viewport_h;
    let max_scroll = (rows_h - viewport_h).max(0.0);
    app.list_scroll = app.list_scroll.clamp(0.0, max_scroll);
    let body_rect = Rect::from_xywh(
        list.x() + 4.0,
        rows_top,
        (list.width() - 8.0).max(0.0),
        viewport_h + 6.0,
    );

    if app.visible.is_empty() {
        let title = if app.loading {
            app.tr("Loading messages…")
        } else if app.search.is_empty() {
            app.tr("No messages in this folder")
        } else {
            app.tr("Nothing matches your search")
        };
        ctx.scene.push_clip(body_rect);
        let center = Point::new(body_rect.center().x, body_rect.center().y - 10.0);
        let tile = Rect::from_xywh(center.x - 24.0, center.y - 52.0, 48.0, 48.0);
        ctx.scene
            .fill_rounded_rect(tile, 16.0, colors.accent.scale_alpha(0.12));
        paint_icon_themed(
            ctx,
            IconName::Mail,
            Rect::from_xywh(center.x - 12.0, center.y - 40.0, 24.0, 24.0),
            colors.accent,
            IconTheme::Monochrome,
        );
        ctx.label_center(
            center.x,
            center.y + 6.0,
            &title,
            theme.typography.body.size,
            weight::MEDIUM,
            colors.dim_text,
        );
        ctx.scene.pop_clip();
        return;
    }

    ctx.scene.push_clip(body_rect);
    for (visible_index, message_index) in app.visible.iter().enumerate() {
        let y = rows_top + visible_index as f64 * MESSAGE_ROW_HEIGHT - app.list_scroll;
        let row = Rect::from_xywh(
            list.x() + 6.0,
            y,
            (list.width() - 12.0).max(0.0),
            MESSAGE_ROW_HEIGHT,
        );
        if row.bottom() < rows_top || row.y() > list.bottom() {
            continue;
        }
        let Some(message) = app.messages.get(*message_index) else {
            continue;
        };
        let pill = Rect::from_xywh(row.x(), row.y() + 2.0, row.width(), row.height() - 4.0);
        let selected = visible_index == app.selected;
        let hovered = app.pointer.is_some_and(|point| pill.contains(point));

        if selected {
            ctx.scene
                .fill_rounded_rect(pill, theme.radius.medium, colors.accent.scale_alpha(0.14));
            ctx.scene.stroke_rounded_rect(
                pill,
                theme.radius.medium,
                1.0,
                colors.accent.scale_alpha(0.38),
            );
            ctx.scene.fill_rounded_rect(
                Rect::from_xywh(pill.x() + 3.0, pill.y() + 12.0, 3.0, pill.height() - 24.0),
                1.5,
                colors.accent,
            );
        } else if hovered {
            ctx.scene
                .fill_rounded_rect(pill, theme.radius.medium, hover_fill(&theme));
        }

        if !message.seen {
            ctx.scene.fill_circle(
                Point::new(pill.x() + 14.0, pill.y() + 22.0),
                3.5,
                colors.accent,
            );
        }

        let avatar_rect = Rect::from_xywh(pill.x() + 24.0, pill.y() + 13.0, 34.0, 34.0);
        Avatar::new(sender_initials(message)).paint(ctx, avatar_rect);

        let text_x = avatar_rect.right() + 12.0;
        let right = pill.right() - 12.0;
        let when = format_when(message.date, crate::model::now_secs());
        let when_w = ctx.measure(&when, theme.typography.caption.size, weight::NORMAL);
        ctx.label_right(
            right,
            pill.y() + 18.0,
            &when,
            theme.typography.caption.size,
            weight::NORMAL,
            colors.dim_text,
        );
        ctx.label_left_fit(
            text_x,
            pill.y() + 18.0,
            message.sender(),
            theme.typography.body.size,
            if message.seen {
                weight::MEDIUM
            } else {
                weight::BOLD
            },
            colors.text,
            (right - when_w - 8.0 - text_x).max(0.0),
        );

        // Ikony po prawej stronie tematu: gwiazdka i spinacz.
        let mut icon_right = right;
        if message.has_attachment {
            let rect = Rect::from_xywh(icon_right - 14.0, pill.y() + 32.0, 14.0, 14.0);
            paint_icon_themed(
                ctx,
                IconName::Attachment,
                rect,
                colors.dim_text,
                IconTheme::Monochrome,
            );
            icon_right -= 18.0;
        }
        if message.flagged {
            let rect = Rect::from_xywh(icon_right - 14.0, pill.y() + 32.0, 14.0, 14.0);
            paint_icon_themed(ctx, IconName::Star, rect, colors.warning, IconTheme::Monochrome);
            icon_right -= 18.0;
        }

        ctx.label_left_fit(
            text_x,
            pill.y() + 39.0,
            message.subject_or_placeholder(),
            theme.typography.body.size,
            if message.seen {
                weight::NORMAL
            } else {
                weight::BOLD
            },
            colors.text,
            (icon_right - text_x).max(0.0),
        );
        let snippet = if message.snippet.is_empty() {
            String::new()
        } else {
            message.snippet.clone()
        };
        ctx.label_left_fit(
            text_x,
            pill.y() + 58.0,
            &snippet,
            theme.typography.caption.size,
            weight::NORMAL,
            colors.dim_text,
            (right - text_x).max(0.0),
        );

        // Podświetlenie gestu przesunięcia: w lewo = usuń, w prawo = archiwum.
        if app.swipe_row == Some(visible_index) && app.swipe_dx.abs() > 0.0 {
            let progress = (app.swipe_dx.abs() / SWIPE_THRESHOLD).clamp(0.0, 1.0);
            let (icon, color, area) = if app.swipe_dx > 0.0 {
                let w = pill.width() * 0.22 * progress;
                (
                    IconName::Close,
                    colors.error,
                    Rect::from_xywh(pill.right() - w, pill.y(), w, pill.height()),
                )
            } else {
                let w = pill.width() * 0.22 * progress;
                (
                    IconName::Archive,
                    colors.accent,
                    Rect::from_xywh(pill.x(), pill.y(), w, pill.height()),
                )
            };
            if area.width() > 0.0 {
                ctx.scene
                    .fill_rounded_rect(area, theme.radius.small, color.scale_alpha(0.75));
                if progress > 0.35 {
                    let icon_rect =
                        Rect::from_xywh(area.center().x - 8.0, area.center().y - 8.0, 16.0, 16.0);
                    paint_icon_themed(ctx, icon, icon_rect, Color::WHITE, IconTheme::Monochrome);
                }
            }
        }

        if !selected {
            ctx.scene.fill_rect(
                Rect::from_xywh(text_x, row.bottom() - 1.0, (right - text_x).max(0.0), 1.0),
                colors.border.scale_alpha(0.45),
            );
        }
        app.hits.push((Hit::Message(visible_index), pill));
    }
    ctx.scene.pop_clip();
    paint_scrollbar(
        ctx,
        body_rect,
        list,
        app,
        app.list_scroll,
        rows_h,
        viewport_h,
    );
}

fn paint_preview(app: &mut App, ctx: &mut PaintCtx, lay: &Layout, _size: Size) {
    let preview = lay.preview;
    if preview.width() <= 40.0 {
        return;
    }
    let theme = *ctx.theme;
    let colors = theme.colors;
    paint_card(ctx, preview);

    let Some(message) = app.selected_message().cloned() else {
        let center = preview.center();
        ctx.scene.push_clip(preview);
        let tile = Rect::from_xywh(center.x - 30.0, center.y - 78.0, 60.0, 60.0);
        ctx.scene
            .fill_rounded_rect(tile, 20.0, colors.accent.scale_alpha(0.12));
        paint_icon_themed(
            ctx,
            IconName::Mail,
            Rect::from_xywh(center.x - 15.0, center.y - 63.0, 30.0, 30.0),
            colors.accent,
            IconTheme::Monochrome,
        );
        ctx.label_center(
            center.x,
            center.y - 2.0,
            &app.tr("Select a message"),
            theme.typography.heading.size,
            weight::BOLD,
            colors.text,
        );
        ctx.label_center(
            center.x,
            center.y + 22.0,
            &app.tr("The message body will appear here"),
            theme.typography.body.size,
            weight::NORMAL,
            colors.dim_text,
        );
        if app.demo {
            let label = app.tr("Configure an account to use real mail");
            let mut button = Button::new(label).variant(ButtonVariant::Suggested);
            let w = button.width(ctx.text, ctx.theme);
            let h = button.height(ctx.theme);
            let rect = Rect::from_xywh(center.x - w / 2.0, center.y + 52.0, w, h);
            button.set_hovered(is_hovered(app, rect));
            button.paint(ctx, rect);
            app.hits.push((Hit::Configure, rect));
        }
        ctx.scene.pop_clip();
        return;
    };

    // Nagłówek podglądu.
    let inner_x = preview.x() + 16.0;
    let inner_right = preview.right() - 16.0;
    let mut y = preview.y() + 14.0;
    ctx.label_left_fit(
        inner_x,
        y + 10.0,
        message.subject_or_placeholder(),
        theme.typography.heading.size,
        weight::BOLD,
        colors.text,
        (inner_right - inner_x).max(0.0),
    );
    y += 30.0;

    let avatar_rect = Rect::from_xywh(inner_x, y, 34.0, 34.0);
    Avatar::new(sender_initials(&message)).paint(ctx, avatar_rect);
    let sender = if message.from_addr.is_empty() {
        message.sender().to_owned()
    } else {
        format!("{} <{}>", message.sender(), message.from_addr)
    };
    let when = format_full_date(message.date);
    let when_w = ctx.measure(&when, theme.typography.caption.size, weight::NORMAL);
    let text_width = (inner_right - when_w - 10.0 - (avatar_rect.right() + 10.0)).max(0.0);
    ctx.label_left_fit(
        avatar_rect.right() + 10.0,
        y + 10.0,
        &sender,
        theme.typography.body.size,
        weight::BOLD,
        colors.text,
        text_width,
    );
    let to = if message.to_addr.is_empty() {
        String::new()
    } else {
        format!("{}: {}", app.tr("To"), message.to_addr)
    };
    ctx.label_left_fit(
        avatar_rect.right() + 10.0,
        y + 26.0,
        &to,
        theme.typography.caption.size,
        weight::NORMAL,
        colors.dim_text,
        text_width,
    );
    ctx.label_right(
        inner_right,
        y + 10.0,
        &when,
        theme.typography.caption.size,
        weight::NORMAL,
        colors.dim_text,
    );
    y += 44.0;

    // Pasek akcji podglądu: Odpowiedz, Przekaż, gwiazdka, usuń.
    let h = 28.0;
    let gap = 6.0;
    let icon_btn = 30.0;
    let wide = (inner_right - inner_x) >= 360.0;
    let reply_label = app.tr("Reply");
    let forward_label = app.tr("Forward");
    let caption = theme.typography.caption.size;
    let reply_w = if wide {
        10.0 + 15.0 + 6.0 + ctx.measure(&reply_label, caption, weight::MEDIUM) + 10.0
    } else {
        icon_btn
    };
    let forward_w = if wide {
        10.0 + 15.0 + 6.0 + ctx.measure(&forward_label, caption, weight::MEDIUM) + 10.0
    } else {
        icon_btn
    };
    let delete_rect = Rect::from_xywh(inner_right - icon_btn, y, icon_btn, h);
    let star_rect = Rect::from_xywh(delete_rect.x() - gap - icon_btn, y, icon_btn, h);
    let forward_rect = Rect::from_xywh(star_rect.x() - gap - forward_w, y, forward_w, h);
    let reply_rect = Rect::from_xywh(forward_rect.x() - gap - reply_w, y, reply_w, h);
    action_pill(
        app,
        ctx,
        reply_rect,
        IconName::ChevronLeft,
        wide.then_some(reply_label.as_str()),
        colors.text,
        false,
    );
    action_pill(
        app,
        ctx,
        forward_rect,
        IconName::ChevronRight,
        wide.then_some(forward_label.as_str()),
        colors.text,
        false,
    );
    action_pill(
        app,
        ctx,
        star_rect,
        IconName::Star,
        None,
        if message.flagged {
            colors.warning
        } else {
            colors.text
        },
        message.flagged,
    );
    action_pill(
        app,
        ctx,
        delete_rect,
        IconName::Trash,
        None,
        colors.dim_text,
        false,
    );
    app.hits.push((Hit::Reply, reply_rect));
    app.hits.push((Hit::Forward, forward_rect));
    app.hits.push((Hit::ToggleStar, star_rect));
    app.hits.push((Hit::DeleteMessage, delete_rect));
    y += h + 12.0;

    ctx.scene.fill_rect(
        Rect::from_xywh(inner_x, y, (inner_right - inner_x).max(0.0), 1.0),
        colors.border.scale_alpha(0.6),
    );
    y += 12.0;

    let remote_images = app
        .open_body
        .as_ref()
        .and_then(|body| body.document.as_ref())
        .map(|document| document.remote_images())
        .unwrap_or_default();
    let images_key = format!("{}/{}", app.folder_name(), message.id);
    let images_allowed = app.images_allowed.contains(&images_key);
    if !remote_images.is_empty() && (!images_allowed || app.images_loading) {
        let bar_h = if images_allowed { 30.0 } else { 58.0 };
        let bar = Rect::from_xywh(inner_x, y, (inner_right - inner_x).max(0.0), bar_h);
        paint_inner_surface(ctx, bar, theme.radius.medium);
        ctx.scene.stroke_rounded_rect(
            bar,
            theme.radius.medium,
            1.0,
            colors.accent.scale_alpha(0.35),
        );
        if images_allowed {
            ctx.label_left(
                bar.x() + 12.0,
                bar.center().y,
                &app.tr("Loading remote images…"),
                caption,
                weight::NORMAL,
                colors.dim_text,
            );
        } else {
            let icon = Rect::from_xywh(bar.x() + 12.0, bar.y() + 13.0, 16.0, 16.0);
            paint_icon_themed(
                ctx,
                IconName::ImageOff,
                icon,
                colors.accent,
                IconTheme::Monochrome,
            );
            let button = Button::new(app.tr("Load images")).variant(ButtonVariant::Suggested);
            let bw = button.width(ctx.text, ctx.theme);
            let bh = button.height(ctx.theme);
            let button_rect =
                Rect::from_xywh(bar.right() - 10.0 - bw, bar.center().y - bh / 2.0, bw, bh);
            let text_x = icon.right() + 8.0;
            let text_w = (button_rect.x() - 8.0 - text_x).max(0.0);
            ctx.label_left_fit(
                text_x,
                bar.y() + 18.0,
                &app.tr("Remote images are blocked"),
                theme.typography.body.size,
                weight::BOLD,
                colors.text,
                text_w,
            );
            ctx.label_left_fit(
                text_x,
                bar.y() + 38.0,
                &app.tr("Loading them reveals your IP address and lets the sender track that you opened the message"),
                caption,
                weight::NORMAL,
                colors.dim_text,
                text_w,
            );
            button.paint(ctx, button_rect);
            app.hits.push((Hit::LoadImages, button_rect));
        }
        y += bar_h + 10.0;
    }

    let body_rect = Rect::from_xywh(
        inner_x,
        y,
        (inner_right - inner_x).max(0.0),
        (preview.bottom() - 10.0 - y).max(0.0),
    );
    app.body_viewport = body_rect.height();

    if app.body_loading {
        ctx.label_left(
            body_rect.x(),
            body_rect.y() + 10.0,
            &app.tr("Loading message…"),
            ctx.theme.typography.body.size,
            weight::NORMAL,
            colors.dim_text,
        );
        return;
    }

    let body = app.open_body.clone().unwrap_or_default();
    let body_size = ctx.theme.typography.body.size;
    let line_height = ctx.theme.typography.body.line_height;
    // Awaryjnie parsujemy HTML także z samego `text` (gdy backend oddał sam
    // tekst ze znacznikami) — podgląd zawsze próbuje pokazać sformatowaną treść.
    let derived_document = if body.document.is_none() && crate::html::looks_like_html(&body.text) {
        let parsed = crate::html::parse_html(&body.text);
        (!parsed.is_empty()).then_some(parsed)
    } else {
        None
    };
    let rich = body
        .document
        .as_ref()
        .or(derived_document.as_ref())
        .filter(|document| !document.blocks.is_empty())
        .map(|document| {
            rich::layout(
                document,
                body_rect.width(),
                ctx.theme,
                ctx.text,
                &app.image_cache,
                &app.i18n().borrow(),
            )
        });
    let lines = if rich.is_none() {
        let text_content = if body.text.trim().is_empty() {
            app.tr("This message has no plain-text content.").to_owned()
        } else {
            body.text.clone()
        };
        wrap_text(
            &text_content,
            body_rect.width(),
            body_size,
            weight::NORMAL,
            ctx.text,
        )
    } else {
        Vec::new()
    };
    let body_height = rich
        .as_ref()
        .map(|layout| layout.height)
        .unwrap_or(lines.len() as f64 * line_height);
    let attachments_h = if body.attachments.is_empty() {
        0.0
    } else {
        28.0 + body.attachments.len() as f64 * 36.0
    };
    let content_h = body_height + attachments_h + 12.0;
    let max_scroll = (content_h - body_rect.height()).max(0.0);
    app.body_scroll = app.body_scroll.clamp(0.0, max_scroll);

    ctx.scene.push_clip(body_rect);
    let mut body_bottom_y = body_rect.y() - app.body_scroll + body_height;
    if let Some(layout) = &rich {
        layout.paint(
            ctx,
            body_rect.x(),
            body_rect.y(),
            app.body_scroll,
            body_rect,
            &mut app.body_links,
        );
    } else {
        let mut line_y = body_rect.y() - app.body_scroll;
        for line in &lines {
            if line_y + line_height >= body_rect.y() && line_y <= body_rect.bottom() {
                // Linie cytowane (`> …`) przygaszamy i wcinamy lekkim paskiem.
                //
                // Quoted lines (`> …`) are dimmed; keeps long threads readable.
                let quoted = line.trim_start().starts_with('>');
                ctx.label_left(
                    body_rect.x(),
                    line_y + line_height * 0.5,
                    line,
                    body_size,
                    weight::NORMAL,
                    if quoted { colors.dim_text } else { colors.text },
                );
            }
            line_y += line_height;
        }
        body_bottom_y = line_y;
    }
    if !body.attachments.is_empty() {
        let mut attach_y = body_bottom_y + 10.0;
        ctx.label_left(
            body_rect.x(),
            attach_y + 6.0,
            &app.tr("Attachments"),
            caption,
            weight::BOLD,
            colors.dim_text,
        );
        attach_y += 24.0;
        for (index, attachment) in body.attachments.iter().enumerate() {
            let row = Rect::from_xywh(body_rect.x(), attach_y, body_rect.width(), 32.0);
            if is_hovered(app, row) {
                ctx.scene
                    .fill_rounded_rect(row, theme.radius.small, hover_fill(&theme));
            } else {
                paint_inner_surface(ctx, row, theme.radius.small);
            }
            let icon = Rect::from_xywh(row.x() + 12.0, row.center().y - 7.0, 14.0, 14.0);
            paint_icon_themed(
                ctx,
                IconName::Attachment,
                icon,
                colors.accent,
                IconTheme::Monochrome,
            );
            let size_label = attachment.size_label();
            let size_w = ctx.measure(&size_label, caption, weight::NORMAL);
            let label_x = icon.right() + 8.0;
            let label_w = (row.right() - 12.0 - size_w - 10.0 - label_x).max(0.0);
            ctx.label_left_fit(
                label_x,
                row.center().y,
                &attachment.name,
                caption,
                weight::MEDIUM,
                colors.text,
                label_w,
            );
            ctx.label_right(
                row.right() - 12.0,
                row.center().y,
                &size_label,
                caption,
                weight::NORMAL,
                colors.dim_text,
            );
            app.hits.push((Hit::Attachment(index), row));
            attach_y += 36.0;
        }
    }
    ctx.scene.pop_clip();
    paint_scrollbar(
        ctx,
        body_rect,
        preview,
        app,
        app.body_scroll,
        content_h,
        body_rect.height(),
    );
}

fn paint_scrollbar(
    ctx: &mut PaintCtx,
    area: Rect,
    frame: Rect,
    app: &App,
    offset: f64,
    content_height: f64,
    viewport: f64,
) {
    if content_height <= viewport + 1.0 || viewport <= 0.0 {
        return;
    }
    let bar = edge_scrollbar_viewport(area, frame, ctx.theme);
    let hovered = app
        .pointer
        .is_some_and(|p| scrollbar_hover_at(bar, p, ctx.theme));
    paint_overlay_scrollbar(ctx, bar, offset, content_height, hovered);
}

fn paint_footer(app: &mut App, ctx: &mut PaintCtx, lay: &Layout) {
    let footer = lay.footer;
    let theme = *ctx.theme;
    let colors = theme.colors;
    let fill = if glass::enabled(&theme) {
        colors.window_bg.scale_alpha(0.45)
    } else {
        colors.window_bg
    };
    ctx.scene.fill_rect(footer, fill);
    ctx.scene.fill_rect(
        Rect::from_xywh(
            footer.x() + CONTENT_MARGIN,
            footer.y(),
            (footer.width() - 2.0 * CONTENT_MARGIN).max(0.0),
            1.0,
        ),
        colors.border.scale_alpha(0.5),
    );
    let caption = theme.typography.caption.size;
    let total = app.visible.len();
    let unread = app.messages.iter().filter(|item| !item.seen).count();
    let left = if app.demo {
        format!(
            "{}  ·  {}",
            app.tr("Demo mode"),
            app.tr("Configure an account")
        )
    } else {
        app.account()
            .map(|account| account.email.clone())
            .unwrap_or_default()
    };
    let right = if unread > 0 {
        format!(
            "{total} {}  ·  {unread} {}",
            app.tr("messages"),
            app.tr("unread")
        )
    } else {
        format!("{total} {}", app.tr("messages"))
    };
    let right_w = ctx.measure(&right, caption, weight::NORMAL);
    let max_left = (footer.width() - 2.0 * CONTENT_MARGIN - 4.0 - right_w - 12.0).max(0.0);
    if max_left > 24.0 {
        ctx.label_left_fit(
            footer.x() + CONTENT_MARGIN + 2.0,
            footer.center().y,
            &left,
            caption,
            weight::NORMAL,
            colors.dim_text,
            max_left,
        );
    }
    ctx.label_right(
        footer.right() - CONTENT_MARGIN - 2.0,
        footer.center().y,
        &right,
        caption,
        weight::NORMAL,
        colors.dim_text,
    );
}

fn paint_compose(app: &mut App, ctx: &mut PaintCtx, lay: &Layout, size: Size) {
    let theme = *ctx.theme;
    let colors = theme.colors;
    let card = centered_card(lay.content, size, 760.0, 24.0);
    paint_frosted_panel(ctx, card, theme.radius.large);

    let inner = card.deflate(Insets::symmetric(22.0, 18.0));
    let title_tile = Rect::from_xywh(inner.x(), inner.y() + 2.0, 30.0, 30.0);
    ctx.scene.fill_rounded_rect(
        title_tile,
        theme.radius.small,
        colors.accent.scale_alpha(0.14),
    );
    paint_icon_themed(
        ctx,
        IconName::Edit,
        Rect::from_xywh(
            title_tile.center().x - 8.0,
            title_tile.center().y - 8.0,
            16.0,
            16.0,
        ),
        colors.accent,
        IconTheme::Monochrome,
    );
    ctx.label_left(
        title_tile.right() + 10.0,
        title_tile.center().y,
        &app.tr("New message"),
        theme.typography.heading.size,
        weight::BOLD,
        colors.text,
    );

    // Wyraźny przycisk załącznika w nagłówku formularza (ikona spinacza).
    let attach_label = app.tr("Add attachment");
    let attach_label_w = ctx.measure(&attach_label, theme.typography.caption.size, weight::MEDIUM);
    let attach_pill_w = 10.0 + 15.0 + 6.0 + attach_label_w + 10.0;
    let attach_pill = Rect::from_xywh(
        inner.right() - attach_pill_w,
        inner.y() + 2.0,
        attach_pill_w,
        30.0,
    );
    action_pill(
        app,
        ctx,
        attach_pill,
        IconName::Attachment,
        Some(&attach_label),
        colors.text,
        false,
    );
    app.hits.push((Hit::ComposeAttach, attach_pill));

    let mut y = title_tile.bottom() + 16.0;
    let label_w = 66.0;
    let field_h = theme.metrics.entry.height.max(32.0);
    let fields_group = Rect::from_xywh(
        inner.x(),
        y,
        inner.width(),
        24.0 + 4.0 * field_h + 3.0 * 8.0,
    );
    paint_inner_surface(ctx, fields_group, theme.radius.medium);
    let rows = [
        (app.tr("To:"), 0usize),
        (app.tr("Cc:"), 1usize),
        (app.tr("Bcc:"), 2usize),
        (app.tr("Subject:"), 3usize),
    ];
    let input_x = fields_group.x() + 12.0 + label_w;
    let input_w = (fields_group.right() - 12.0 - input_x).max(0.0);
    let mut fy = fields_group.y() + 12.0;
    for (label, index) in rows {
        ctx.label_left(
            fields_group.x() + 12.0,
            fy + field_h / 2.0,
            &label,
            theme.typography.body.size,
            weight::NORMAL,
            colors.dim_text,
        );
        let rect = Rect::from_xywh(input_x, fy, input_w, field_h);
        match index {
            0 => app.compose.to.paint(ctx, rect),
            1 => app.compose.cc.paint(ctx, rect),
            2 => app.compose.bcc.paint(ctx, rect),
            _ => app.compose.subject.paint(ctx, rect),
        }
        let field = match index {
            0 => ComposeField::To,
            1 => ComposeField::Cc,
            2 => ComposeField::Bcc,
            _ => ComposeField::Subject,
        };
        app.hits.push((Hit::ComposeField(field), rect));
        fy += field_h + 8.0;
    }
    y = fields_group.bottom() + 10.0;

    if let Some(error) = app.compose.error {
        let banner = Rect::from_xywh(inner.x(), y, inner.width(), 26.0);
        ctx.scene
            .fill_rounded_rect(banner, theme.radius.small, colors.error.scale_alpha(0.12));
        ctx.label_left(
            banner.x() + 10.0,
            banner.center().y,
            &app.tr(error),
            theme.typography.caption.size,
            weight::MEDIUM,
            colors.error,
        );
        y += 34.0;
    }

    // Pasek załączników i przyciski na dole.
    let buttons_h = theme.metrics.button.height;
    let attachments_h = if app.compose.attachments.is_empty() {
        0.0
    } else {
        30.0 + app.compose.attachments.len().min(4) as f64 * 34.0
    };
    let body_bottom = (inner.bottom() - buttons_h - 12.0 - attachments_h).max(y + 40.0);
    let body_rect = Rect::from_xywh(inner.x(), y, inner.width(), (body_bottom - y).max(0.0));
    app.compose_body_width = (body_rect.width() - 2.0 * theme.spacing.sm).max(0.0);
    app.compose.body.paint(ctx, body_rect);
    app.hits
        .push((Hit::ComposeField(ComposeField::Body), body_rect));
    y = body_bottom + 8.0;

    for (index, attachment) in app.compose.attachments.iter().take(4).enumerate() {
        let row = Rect::from_xywh(inner.x(), y, inner.width(), 28.0);
        paint_inner_surface(ctx, row, theme.radius.small);
        let icon = Rect::from_xywh(row.x() + 10.0, row.center().y - 7.0, 14.0, 14.0);
        paint_icon_themed(
            ctx,
            IconName::Document,
            icon,
            colors.accent,
            IconTheme::Monochrome,
        );
        let label = format!("{}  ·  {}", attachment.name, attachment.size_label());
        ctx.label_left_fit(
            icon.right() + 8.0,
            row.center().y,
            &label,
            theme.typography.caption.size,
            weight::NORMAL,
            colors.text,
            (row.right() - 34.0 - icon.right()).max(0.0),
        );
        // „×” usuwa załącznik.
        let remove = Rect::from_xywh(row.right() - 24.0, row.center().y - 9.0, 18.0, 18.0);
        if is_hovered(app, remove) {
            ctx.scene
                .fill_rounded_rect(remove, theme.radius.small, hover_fill(&theme));
        }
        paint_icon_themed(
            ctx,
            IconName::Close,
            remove.deflate(Insets::symmetric(3.0, 3.0)),
            colors.dim_text,
            IconTheme::Monochrome,
        );
        app.hits.push((Hit::RemoveAttachment(index), remove));
        y += 34.0;
    }
    if app.compose.attachments.len() > 4 {
        ctx.label_left(
            inner.x(),
            y + 6.0,
            &app.tr_args(
                "+{n} more",
                &[("n", &(app.compose.attachments.len() - 4).to_string())],
            ),
            theme.typography.caption.size,
            weight::NORMAL,
            colors.dim_text,
        );
    }

    // Przyciski.
    let mut send = Button::new(if app.compose.sending {
        app.tr("Sending…")
    } else {
        app.tr("Send")
    })
    .variant(ButtonVariant::Suggested)
    .enabled(!app.compose.sending);
    let mut cancel = Button::new(app.tr("Cancel"));
    let mut attach = Button::new(app.tr("Attach"));
    let y = inner.bottom() - buttons_h;
    let send_w = send.width(ctx.text, ctx.theme);
    let cancel_w = cancel.width(ctx.text, ctx.theme);
    let attach_w = attach.width(ctx.text, ctx.theme);
    let send_rect = Rect::from_xywh(inner.right() - send_w, y, send_w, buttons_h);
    let cancel_rect = Rect::from_xywh(send_rect.x() - 8.0 - cancel_w, y, cancel_w, buttons_h);
    let attach_rect = Rect::from_xywh(inner.x(), y, attach_w, buttons_h);
    attach.set_hovered(is_hovered(app, attach_rect));
    cancel.set_hovered(is_hovered(app, cancel_rect));
    send.set_hovered(is_hovered(app, send_rect));
    attach.paint(ctx, attach_rect);
    cancel.paint(ctx, cancel_rect);
    send.paint(ctx, send_rect);
    app.hits.push((Hit::ComposeAttach, attach_rect));
    app.hits.push((Hit::ComposeCancel, cancel_rect));
    app.hits.push((Hit::ComposeSend, send_rect));

    let hint_x = attach_rect.right() + 10.0;
    let hint_w = (cancel_rect.x() - 10.0 - hint_x).max(0.0);
    if hint_w > 60.0 {
        ctx.label_left_fit(
            hint_x,
            y + buttons_h / 2.0,
            &app.tr("Ctrl+Enter sends · Esc returns"),
            theme.typography.caption.size,
            weight::NORMAL,
            colors.dim_text,
            hint_w,
        );
    }
}

fn paint_account(app: &mut App, ctx: &mut PaintCtx, lay: &Layout, size: Size) {
    let theme = *ctx.theme;
    let colors = theme.colors;
    let base = centered_card(lay.content, size, 580.0, 24.0);
    // Karta mieści dokładnie formularz i jest wyśrodkowana w obszarze treści.
    let wanted = if app.account_form.message.is_some() {
        436.0
    } else {
        416.0
    };
    let card_h = base.height().min(wanted);
    let card = Rect::from_xywh(
        base.x(),
        lay.content.y() + (lay.content.height() - card_h).max(0.0) / 2.0,
        base.width(),
        card_h,
    );
    paint_card(ctx, card);

    let inner = card.deflate(Insets::symmetric(16.0, 16.0));

    // Nagłówek karty z kafelkiem ikony.
    let tile = Rect::from_xywh(inner.x(), inner.y(), 36.0, 36.0);
    ctx.scene
        .fill_rounded_rect(tile, theme.radius.small, colors.accent.scale_alpha(0.14));
    paint_icon_themed(
        ctx,
        IconName::User,
        Rect::from_xywh(tile.x() + 10.0, tile.y() + 10.0, 16.0, 16.0),
        colors.accent,
        IconTheme::Monochrome,
    );
    ctx.label_left(
        inner.x() + 46.0,
        inner.y() + 11.0,
        &app.tr("Account settings"),
        theme.typography.heading.size,
        weight::BOLD,
        colors.text,
    );
    ctx.label_left_fit(
        inner.x() + 46.0,
        inner.y() + 28.0,
        &app.tr("Use an app password if your provider requires it"),
        theme.typography.caption.size,
        weight::NORMAL,
        colors.dim_text,
        (inner.right() - inner.x() - 46.0).max(0.0),
    );

    let field_h = theme.metrics.entry.height.max(32.0);
    let gap = 6.0;
    let surface_pad = 8.0;
    let label_w = 142.0;
    let port_w = 64.0;
    let caption = theme.typography.caption.size;
    let body = theme.typography.body.size;
    let mut y = inner.y() + 48.0;

    let section = |ctx: &mut PaintCtx, y: f64, label: &str| {
        ctx.label_left(
            inner.x() + 2.0,
            y,
            label,
            caption,
            weight::MEDIUM,
            colors.dim_text,
        );
    };

    // ——— konto ———
    section(ctx, y, &app.tr("Account"));
    y += 12.0;
    let account_surface = Rect::from_xywh(
        inner.x(),
        y,
        inner.width(),
        4.0 * field_h + 3.0 * gap + 2.0 * surface_pad,
    );
    paint_inner_surface(ctx, account_surface, theme.radius.medium);

    let field_x = inner.x() + 12.0;
    let input_x = field_x + label_w;
    let input_w = (inner.right() - 12.0 - input_x).max(0.0);
    let mut fy = account_surface.y() + surface_pad;
    let row = |ctx: &mut PaintCtx, y: f64, label: &str| {
        ctx.label_left(
            field_x,
            y + field_h / 2.0,
            label,
            body,
            weight::NORMAL,
            colors.dim_text,
        );
    };

    row(ctx, fy, &app.tr("E-mail address"));
    let email_rect = Rect::from_xywh(input_x, fy, input_w, field_h);
    app.account_form.email.paint(ctx, email_rect);
    app.hits
        .push((Hit::AccountField(AccountField::Email), email_rect));
    fy += field_h + gap;

    row(ctx, fy, &app.tr("Display name"));
    let display_rect = Rect::from_xywh(input_x, fy, input_w, field_h);
    app.account_form.display.paint(ctx, display_rect);
    app.hits
        .push((Hit::AccountField(AccountField::Display), display_rect));
    fy += field_h + gap;

    row(ctx, fy, &app.tr("Login"));
    let login_rect = Rect::from_xywh(input_x, fy, input_w, field_h);
    app.account_form.login.paint(ctx, login_rect);
    app.hits
        .push((Hit::AccountField(AccountField::Login), login_rect));
    fy += field_h + gap;

    row(ctx, fy, &app.tr("Password"));
    let password_rect = Rect::from_xywh(input_x, fy, input_w, field_h);
    app.account_form.password.paint(ctx, password_rect);
    app.hits
        .push((Hit::AccountField(AccountField::Password), password_rect));
    app.hits.push((
        Hit::PasswordPeek,
        app.account_form.password.peek_rect(password_rect, &theme),
    ));
    y = account_surface.bottom() + 14.0;

    // ——— serwery ———
    section(ctx, y, &app.tr("Servers"));
    y += 12.0;
    let servers_surface = Rect::from_xywh(
        inner.x(),
        y,
        inner.width(),
        2.0 * field_h + gap + 2.0 * surface_pad,
    );
    paint_inner_surface(ctx, servers_surface, theme.radius.medium);
    let content_right = inner.right() - 12.0;
    let mut sy = servers_surface.y() + surface_pad;

    row(ctx, sy, &app.tr("IMAP server"));
    let imap_host_rect = Rect::from_xywh(input_x, sy, input_w - port_w - 8.0, field_h);
    let imap_port_rect = Rect::from_xywh(content_right - port_w, sy, port_w, field_h);
    app.account_form.imap_host.paint(ctx, imap_host_rect);
    app.account_form.imap_port.paint(ctx, imap_port_rect);
    app.hits
        .push((Hit::AccountField(AccountField::ImapHost), imap_host_rect));
    app.hits
        .push((Hit::AccountField(AccountField::ImapPort), imap_port_rect));
    sy += field_h + gap;

    row(ctx, sy, &app.tr("SMTP server"));
    let smtp_host_rect = Rect::from_xywh(input_x, sy, input_w - port_w - 8.0, field_h);
    let smtp_port_rect = Rect::from_xywh(content_right - port_w, sy, port_w, field_h);
    app.account_form.smtp_host.paint(ctx, smtp_host_rect);
    app.account_form.smtp_port.paint(ctx, smtp_port_rect);
    app.hits
        .push((Hit::AccountField(AccountField::SmtpHost), smtp_host_rect));
    app.hits
        .push((Hit::AccountField(AccountField::SmtpPort), smtp_port_rect));
    y = servers_surface.bottom() + 12.0;

    if let Some(message) = &app.account_form.message {
        ctx.label_left_fit(
            inner.x() + 2.0,
            y + 2.0,
            message,
            caption,
            weight::NORMAL,
            colors.warning,
            inner.width(),
        );
    }

    let buttons_h = theme.metrics.button.height;
    let y = inner.bottom() - buttons_h;
    let mut save = Button::new(app.tr("Save")).variant(ButtonVariant::Suggested);
    let mut cancel = Button::new(app.tr("Cancel"));
    let mut detect = Button::new(app.tr("Detect settings"));
    let save_w = save.width(ctx.text, ctx.theme);
    let cancel_w = cancel.width(ctx.text, ctx.theme);
    let detect_w = detect.width(ctx.text, ctx.theme);
    let save_rect = Rect::from_xywh(inner.right() - save_w, y, save_w, buttons_h);
    let cancel_rect = Rect::from_xywh(save_rect.x() - 8.0 - cancel_w, y, cancel_w, buttons_h);

    let mut left = inner.x();
    if app.store.active_account().is_some() {
        let mut remove = Button::new(if app.account_form.confirm_remove {
            app.tr("Confirm removal")
        } else {
            app.tr("Remove account")
        })
        .variant(ButtonVariant::Destructive);
        let remove_w = remove.width(ctx.text, ctx.theme);
        let remove_rect = Rect::from_xywh(left, y, remove_w, buttons_h);
        remove.set_hovered(is_hovered(app, remove_rect));
        remove.paint(ctx, remove_rect);
        app.hits.push((Hit::AccountRemove, remove_rect));
        left = remove_rect.right() + 8.0;
    }

    let detect_rect = Rect::from_xywh(left, y, detect_w, buttons_h);
    detect.set_hovered(is_hovered(app, detect_rect));
    cancel.set_hovered(is_hovered(app, cancel_rect));
    save.set_hovered(is_hovered(app, save_rect));
    detect.paint(ctx, detect_rect);
    cancel.paint(ctx, cancel_rect);
    save.paint(ctx, save_rect);
    app.hits.push((Hit::AccountDetect, detect_rect));
    app.hits.push((Hit::AccountCancel, cancel_rect));
    app.hits.push((Hit::AccountSave, save_rect));
}

fn paint_prefs(app: &mut App, ctx: &mut PaintCtx, lay: &Layout, size: Size) {
    let theme = *ctx.theme;
    let colors = theme.colors;
    let base = centered_card(lay.content, size, 640.0, 24.0);
    let wanted = if app.prefs_form.message.is_some() {
        500.0
    } else {
        480.0
    };
    let card_h = base.height().min(wanted);
    let card = Rect::from_xywh(
        base.x(),
        lay.content.y() + (lay.content.height() - card_h).max(0.0) / 2.0,
        base.width(),
        card_h,
    );
    paint_card(ctx, card);
    let inner = card.deflate(Insets::symmetric(16.0, 16.0));

    // Nagłówek karty.
    let tile = Rect::from_xywh(inner.x(), inner.y(), 36.0, 36.0);
    ctx.scene
        .fill_rounded_rect(tile, theme.radius.small, colors.accent.scale_alpha(0.14));
    paint_icon_themed(
        ctx,
        IconName::Settings,
        Rect::from_xywh(tile.x() + 10.0, tile.y() + 10.0, 16.0, 16.0),
        colors.accent,
        IconTheme::Monochrome,
    );
    ctx.label_left(
        inner.x() + 46.0,
        inner.y() + 11.0,
        &app.tr("Application settings"),
        theme.typography.heading.size,
        weight::BOLD,
        colors.text,
    );
    ctx.label_left_fit(
        inner.x() + 46.0,
        inner.y() + 28.0,
        &app.tr("Composing, notifications, folders and background checking"),
        theme.typography.caption.size,
        weight::NORMAL,
        colors.dim_text,
        (inner.right() - inner.x() - 46.0).max(0.0),
    );

    let field_h = theme.metrics.entry.height.max(32.0);
    let caption = theme.typography.caption.size;
    let body = theme.typography.body.size;
    let label_w = 150.0;
    let mut y = inner.y() + 42.0;

    let section = |ctx: &mut PaintCtx, y: f64, label: &str| {
        ctx.label_left(
            inner.x() + 2.0,
            y,
            label,
            caption,
            weight::MEDIUM,
            colors.dim_text,
        );
    };

    // ——— pisanie wiadomości ———
    section(ctx, y, &app.tr("Composing"));
    y += 12.0;
    let compose_surface = Rect::from_xywh(inner.x(), y, inner.width(), 16.0 + field_h);
    paint_inner_surface(ctx, compose_surface, theme.radius.medium);
    let label_x = inner.x() + 12.0;
    let input_x = label_x + label_w;
    let input_w = (inner.right() - 12.0 - input_x).max(0.0);
    let sig_rect = Rect::from_xywh(input_x, compose_surface.y() + 8.0, input_w, field_h);
    ctx.label_left(
        label_x,
        sig_rect.center().y,
        &app.tr("Signature"),
        body,
        weight::NORMAL,
        colors.dim_text,
    );
    app.prefs_form.signature.paint(ctx, sig_rect);
    app.hits
        .push((Hit::PrefsField(PrefsField::Signature), sig_rect));
    y = compose_surface.bottom() + 10.0;

    // ——— powiadomienia i prywatność ———
    section(ctx, y, &app.tr("Notifications and privacy"));
    y += 12.0;
    let notify_surface = Rect::from_xywh(inner.x(), y, inner.width(), 114.0);
    paint_inner_surface(ctx, notify_surface, theme.radius.medium);
    let row_w = (inner.width() - 16.0).max(0.0);
    let (sw_w, sw_h) = Switch::new(true).size(&theme);

    let row1 = Rect::from_xywh(inner.x() + 8.0, notify_surface.y() + 8.0, row_w, 42.0);
    let sw1 = Rect::from_xywh(
        row1.right() - 8.0 - sw_w,
        row1.center().y - sw_h / 2.0,
        sw_w,
        sw_h,
    );
    let text_w = (sw1.x() - 8.0 - (row1.x() + 8.0)).max(0.0);
    let mut switch = Switch::new(app.prefs_form.notifications);
    switch.set_hovered(is_hovered(app, row1));
    switch.paint(ctx, sw1);
    ctx.label_left(
        row1.x() + 8.0,
        row1.y() + 13.0,
        &app.tr("New mail notifications"),
        body,
        weight::MEDIUM,
        colors.text,
    );
    ctx.label_left_fit(
        row1.x() + 8.0,
        row1.y() + 30.0,
        &app.tr("Show desktop notifications in the background"),
        caption,
        weight::NORMAL,
        colors.dim_text,
        text_w,
    );
    app.hits.push((Hit::PrefsToggleNotifications, row1));

    let row2 = Rect::from_xywh(inner.x() + 8.0, row1.bottom() + 2.0, row_w, 54.0);
    let sw2 = Rect::from_xywh(row2.right() - 8.0 - sw_w, row2.y() + 14.0, sw_w, sw_h);
    let text_w = (sw2.x() - 8.0 - (row2.x() + 8.0)).max(0.0);
    let mut switch = Switch::new(app.prefs_form.load_remote_images);
    switch.set_hovered(is_hovered(app, row2));
    switch.paint(ctx, sw2);
    ctx.label_left(
        row2.x() + 8.0,
        row2.y() + 14.0,
        &app.tr("Load remote images by default"),
        body,
        weight::MEDIUM,
        colors.text,
    );
    ctx.label_left_fit(
        row2.x() + 8.0,
        row2.y() + 32.0,
        &app.tr(
            "Loading them reveals your IP address and lets the sender track that you opened the message",
        ),
        caption,
        weight::NORMAL,
        colors.dim_text,
        text_w,
    );
    app.hits.push((Hit::PrefsToggleImages, row2));
    y = notify_surface.bottom() + 10.0;

    // ——— foldery i sprawdzanie w tle ———
    section(ctx, y, &app.tr("Folders and background"));
    y += 12.0;
    let fields_surface = Rect::from_xywh(
        inner.x(),
        y,
        inner.width(),
        16.0 + 3.0 * field_h + 2.0 * 6.0,
    );
    paint_inner_surface(ctx, fields_surface, theme.radius.medium);
    let mut fy = fields_surface.y() + 8.0;

    let sent_rect = Rect::from_xywh(input_x, fy, input_w, field_h);
    ctx.label_left(
        label_x,
        sent_rect.center().y,
        &app.tr("Sent folder"),
        body,
        weight::NORMAL,
        colors.dim_text,
    );
    app.prefs_form.sent_folder.paint(ctx, sent_rect);
    app.hits
        .push((Hit::PrefsField(PrefsField::SentFolder), sent_rect));
    fy += field_h + 6.0;

    let archive_rect = Rect::from_xywh(input_x, fy, input_w, field_h);
    ctx.label_left(
        label_x,
        archive_rect.center().y,
        &app.tr("Archive folder"),
        body,
        weight::NORMAL,
        colors.dim_text,
    );
    app.prefs_form.archive_folder.paint(ctx, archive_rect);
    app.hits
        .push((Hit::PrefsField(PrefsField::ArchiveFolder), archive_rect));
    fy += field_h + 6.0;

    let poll_rect = Rect::from_xywh(input_x, fy, input_w.min(110.0), field_h);
    ctx.label_left(
        label_x,
        poll_rect.center().y,
        &app.tr("Check every (s)"),
        body,
        weight::NORMAL,
        colors.dim_text,
    );
    app.prefs_form.poll_seconds.paint(ctx, poll_rect);
    app.hits
        .push((Hit::PrefsField(PrefsField::PollSeconds), poll_rect));
    y = fields_surface.bottom() + 10.0;

    if let Some(message) = &app.prefs_form.message {
        ctx.label_left_fit(
            inner.x() + 2.0,
            y + 5.0,
            message,
            caption,
            weight::NORMAL,
            colors.warning,
            inner.width(),
        );
    }

    let buttons_h = theme.metrics.button.height;
    let by = inner.bottom() - buttons_h;
    let mut save = Button::new(app.tr("Save")).variant(ButtonVariant::Suggested);
    let mut cancel = Button::new(app.tr("Cancel"));
    let save_w = save.width(ctx.text, ctx.theme);
    let cancel_w = cancel.width(ctx.text, ctx.theme);
    let save_rect = Rect::from_xywh(inner.right() - save_w, by, save_w, buttons_h);
    let cancel_rect = Rect::from_xywh(save_rect.x() - 8.0 - cancel_w, by, cancel_w, buttons_h);
    cancel.set_hovered(is_hovered(app, cancel_rect));
    save.set_hovered(is_hovered(app, save_rect));
    cancel.paint(ctx, cancel_rect);
    save.paint(ctx, save_rect);
    app.hits.push((Hit::PrefsCancel, cancel_rect));
    app.hits.push((Hit::PrefsSave, save_rect));
}

fn paint_about(app: &mut App, ctx: &mut PaintCtx, lay: &Layout, size: Size) {
    let colors = ctx.theme.colors;
    let card = centered_card(lay.content, size, 420.0, 20.0);
    // Karta „O aplikacji” ma stałą wysokość — nie rozciągamy jej na całe okno.
    let card = Rect::from_xywh(
        card.x(),
        card.y() + (card.height() - 300.0).max(0.0) / 2.0,
        card.width(),
        300.0f64.min(card.height()),
    );
    paint_card(ctx, card);

    let center = card.center();
    let icon_rect = Rect::from_xywh(center.x - 26.0, card.y() + 30.0, 52.0, 52.0);
    ctx.scene
        .fill_rounded_rect(icon_rect, 16.0, colors.accent.scale_alpha(0.14));
    paint_icon_themed(
        ctx,
        IconName::Mail,
        icon_rect.deflate(Insets::symmetric(13.0, 13.0)),
        colors.accent,
        IconTheme::Monochrome,
    );

    ctx.label_center(
        center.x,
        card.y() + 106.0,
        &app.tr("Mail"),
        ctx.theme.typography.title.size,
        weight::BOLD,
        colors.text,
    );
    ctx.label_center(
        center.x,
        card.y() + 130.0,
        "0.1.0",
        ctx.theme.typography.caption.size,
        weight::NORMAL,
        colors.dim_text,
    );
    ctx.label_center(
        center.x,
        card.y() + 162.0,
        &app.tr("A classic mail client for the Luna desktop"),
        ctx.theme.typography.body.size,
        weight::NORMAL,
        colors.text,
    );
    ctx.label_center(
        center.x,
        card.y() + 184.0,
        "IMAP · SMTP · email-lib · libLuna",
        ctx.theme.typography.caption.size,
        weight::NORMAL,
        colors.dim_text,
    );
    ctx.label_center(
        center.x,
        card.y() + 210.0,
        "paganlinux.org",
        ctx.theme.typography.caption.size,
        weight::NORMAL,
        colors.accent,
    );

    let mut close = Button::new(app.tr("Close dialog")).variant(ButtonVariant::Suggested);
    let w = close.width(ctx.text, ctx.theme);
    let h = close.height(ctx.theme);
    let rect = Rect::from_xywh(center.x - w / 2.0, card.bottom() - h - 20.0, w, h);
    close.set_hovered(is_hovered(app, rect));
    close.paint(ctx, rect);
    app.hits.push((Hit::AboutClose, rect));
}

fn paint_toast(app: &App, ctx: &mut PaintCtx, size: Size) {
    let Some((text, _)) = &app.toast else {
        return;
    };
    let caption = ctx.theme.typography.body.size;
    let width = (ctx.measure(text, caption, weight::NORMAL) + 28.0).min(size.width - 32.0);
    let height = 34.0;
    let rect = Rect::from_xywh(
        (size.width - width) / 2.0,
        size.height - FOOTER_HEIGHT - height - 12.0,
        width,
        height,
    );
    paint_frosted_panel(ctx, rect, height / 2.0);
    ctx.label_center(
        rect.center().x,
        rect.center().y,
        text,
        caption,
        weight::NORMAL,
        ctx.theme.colors.text,
    );
}

fn centered_card(content: Rect, size: Size, max_width: f64, margin: f64) -> Rect {
    let width = (size.width - 2.0 * margin).min(max_width).max(240.0);
    Rect::from_xywh(
        (size.width - width) / 2.0,
        content.y() + margin,
        width,
        (content.height() - 2.0 * margin).max(220.0),
    )
}

// ——— wybór załączników ———

fn attach_panel(size: Size) -> Rect {
    let width = (size.width - 80.0).clamp(300.0, 560.0);
    let height = (size.height - 120.0).clamp(240.0, 460.0);
    Rect::from_xywh(
        (size.width - width) / 2.0,
        (size.height - height) / 2.0,
        width,
        height,
    )
}

fn attach_list_rect(panel: Rect) -> Rect {
    // Tytuł 34 px, ścieżka 22 px, stopka 38 px.
    Rect::from_xywh(
        panel.x() + 12.0,
        panel.y() + 56.0,
        (panel.width() - 24.0).max(0.0),
        (panel.height() - 56.0 - 38.0).max(0.0),
    )
}

fn attach_rows(panel: Rect) -> usize {
    (attach_list_rect(panel).height() / ATTACH_ROW)
        .floor()
        .max(1.0) as usize
}

fn attach_index_at(app: &App, panel: Rect, point: Point) -> Option<usize> {
    let list = attach_list_rect(panel);
    if !list.contains(point) {
        return None;
    }
    let picker = app.attach_picker.as_ref()?;
    let row = ((point.y - list.y()) / ATTACH_ROW).floor().max(0.0) as usize;
    let index = picker.scroll as usize + row;
    (index < picker.entries.len()).then_some(index)
}

fn paint_attach_picker(app: &App, ctx: &mut PaintCtx, size: Size) {
    let Some(picker) = &app.attach_picker else {
        return;
    };
    let colors = ctx.theme.colors;
    // Przygaszenie treści pod modalem.
    ctx.scene
        .fill_rect(Rect::from_size(size), colors.window_bg.scale_alpha(0.55));
    let panel = attach_panel(size);
    paint_card(ctx, panel);

    let body = ctx.theme.typography.body.size;
    let caption = ctx.theme.typography.caption.size;
    let tile = Rect::from_xywh(panel.x() + 14.0, panel.y() + 12.0, 28.0, 28.0);
    ctx.scene
        .fill_rounded_rect(tile, 9.0, colors.accent.scale_alpha(0.14));
    paint_icon_themed(
        ctx,
        IconName::Attachment,
        tile.deflate(Insets::symmetric(7.0, 7.0)),
        colors.accent,
        IconTheme::Monochrome,
    );
    ctx.label_left(
        panel.x() + 50.0,
        panel.y() + 20.0,
        &app.tr("Attach files"),
        body,
        weight::BOLD,
        colors.text,
    );
    let path = picker.dir.display().to_string();
    ctx.label_left_fit(
        panel.x() + 50.0,
        panel.y() + 42.0,
        &path,
        caption,
        weight::NORMAL,
        colors.dim_text,
        (panel.width() - 66.0).max(0.0),
    );

    let list = attach_list_rect(panel);
    paint_inner_surface(ctx, list, ctx.theme.radius.medium);
    ctx.scene
        .push_clip(list.deflate(Insets::symmetric(4.0, 4.0)));
    let first = picker.scroll as usize;
    for (index, entry) in picker.entries.iter().enumerate().skip(first) {
        let y = list.y() + (index - first) as f64 * ATTACH_ROW;
        if y + ATTACH_ROW < list.y() || y > list.bottom() {
            continue;
        }
        let row = Rect::from_xywh(
            list.x() + 4.0,
            y + 1.0,
            list.width() - 8.0,
            ATTACH_ROW - 2.0,
        );
        if picker.selected == index {
            ctx.scene.fill_rounded_rect(
                row,
                ctx.theme.radius.small,
                colors.accent.scale_alpha(0.18),
            );
        } else if app.pointer.is_some_and(|p| row.contains(p)) {
            ctx.scene
                .fill_rounded_rect(row, ctx.theme.radius.small, hover_fill(ctx.theme));
        }
        let icon = Rect::from_xywh(row.x() + 8.0, row.y() + 6.0, 15.0, 15.0);
        paint_icon_themed(
            ctx,
            if entry.is_dir {
                IconName::Files
            } else {
                IconName::Document
            },
            icon,
            if entry.is_dir {
                colors.accent
            } else {
                colors.dim_text
            },
            IconTheme::Monochrome,
        );
        ctx.label_left_fit(
            row.x() + 30.0,
            row.center().y,
            &entry.name,
            caption,
            weight::MEDIUM,
            colors.text,
            (row.width() - 38.0).max(0.0),
        );
    }
    ctx.scene.pop_clip();

    let hint = match &picker.error {
        Some(error) => error.clone(),
        None => app.tr("Click a file to attach · Esc to close"),
    };
    ctx.label_left_fit(
        panel.x() + 16.0,
        panel.bottom() - 19.0,
        &hint,
        caption,
        weight::NORMAL,
        if picker.error.is_some() {
            colors.error
        } else {
            colors.dim_text
        },
        (panel.width() - 32.0).max(0.0),
    );
}

/// Modal wyboru załączników przechwytuje wejście; `true` = zdarzenie zużyte.
fn handle_attach_picker(app: &mut App, event: &Event, size: Size) -> bool {
    if app.attach_picker.is_none() {
        return false;
    }
    let panel = attach_panel(size);
    let list = attach_list_rect(panel);
    match event {
        Event::PointerMotion { position, .. } => {
            app.pointer = Some(*position);
            if let Some(index) = attach_index_at(app, panel, *position) {
                if let Some(picker) = app.attach_picker.as_mut() {
                    picker.selected = index;
                }
            }
            true
        }
        Event::PointerButton(button)
            if button.button == PointerButton::Left && button.state == ButtonState::Pressed =>
        {
            if let Some(index) = attach_index_at(app, panel, button.position) {
                app.attach_picker_activate(index);
            } else if !panel.contains(button.position) {
                app.close_attach_picker();
            }
            true
        }
        Event::Scroll(scroll) => {
            if list.contains(scroll.position) {
                let rows = attach_rows(panel);
                if let Some(picker) = app.attach_picker.as_mut() {
                    picker.scroll += scroll.dy / ATTACH_ROW;
                    picker.clamp_scroll(rows);
                }
            }
            true
        }
        Event::Key(key) if key.state == ButtonState::Pressed => {
            let rows = attach_rows(panel);
            match key.keysym {
                KEY_ESCAPE => app.close_attach_picker(),
                KEY_UP => {
                    if let Some(picker) = app.attach_picker.as_mut() {
                        picker.move_selection(-1, rows);
                    }
                }
                KEY_DOWN => {
                    if let Some(picker) = app.attach_picker.as_mut() {
                        picker.move_selection(1, rows);
                    }
                }
                KEY_PAGE_UP => {
                    if let Some(picker) = app.attach_picker.as_mut() {
                        picker.move_selection(-(rows as isize), rows);
                    }
                }
                KEY_PAGE_DOWN => {
                    if let Some(picker) = app.attach_picker.as_mut() {
                        picker.move_selection(rows as isize, rows);
                    }
                }
                KEY_RETURN | KEY_KP_ENTER => {
                    if let Some(index) = app.attach_picker.as_ref().map(|picker| picker.selected) {
                        app.attach_picker_activate(index);
                    }
                }
                _ => {}
            }
            true
        }
        _ => false,
    }
}

// ——— obsługa zdarzeń ———

/// Obsługuje wszystkie zdarzenia klatki.
pub fn handle_events(
    app: &mut App,
    events: &[Event],
    size: Size,
    theme: &Theme,
    text: &dyn TextLayout,
) {
    let lay = layout(app, size, theme);
    for event in events {
        // Modal wyboru załączników ma pierwszeństwo przed resztą okna.
        if handle_attach_picker(app, event, size) {
            continue;
        }
        match event {
            Event::Scroll(scroll) => {
                app.close_message_menu();
                handle_scroll(app, scroll.dx, scroll.dy, scroll.position, &lay);
            }
            Event::PointerMotion { position, .. } => {
                app.pointer = Some(*position);
                if app.search.take_window_drag(*position, 5.0) {
                    app.pending_move = true;
                }
                let bar = HeaderBar::new().controls(ControlsSide::Right);
                app.controls_hover = bar.control_at(lay.header, theme, *position);
                if app.menu_button.is_open() {
                    let panel = menu_panel(app, lay.menu_btn, size, theme, text);
                    app.menu.hover_at(panel, Some(*position), theme);
                }
                if app.account_menu_open {
                    if let Some(panel) = account_menu_panel(app, &lay, size, theme, text) {
                        app.account_menu.hover_at(panel, Some(*position), theme);
                    }
                }
                if let Some(panel) = context_menu_panel(app, size, theme, text) {
                    app.context_menu.hover_at(panel, Some(*position), theme);
                }
            }
            Event::PointerLeave => {
                app.pointer = None;
                app.controls_hover = None;
                app.menu.set_hovered(None);
                app.account_menu.set_hovered(None);
                app.context_menu.set_hovered(None);
            }
            Event::PointerButton(button)
                if button.button == PointerButton::Right
                    && button.state == ButtonState::Pressed =>
            {
                if app.view == View::Mail {
                    if let Some(index) = message_row_at(app, button.position) {
                        app.select(index);
                        app.open_message_menu(button.position);
                    } else {
                        app.close_message_menu();
                    }
                }
            }
            Event::PointerButton(button)
                if button.button == PointerButton::Middle
                    && button.state == ButtonState::Pressed
                    && app.wants_text_input() =>
            {
                app.pending_paste_primary = true;
            }
            Event::PointerButton(button)
                if button.button == PointerButton::Left && button.state == ButtonState::Pressed =>
            {
                app.search.cancel_drag();
                handle_click(
                    app,
                    button.position,
                    &lay,
                    size,
                    theme,
                    text,
                    button.modifiers.shift,
                );
            }
            Event::PointerButton(button) if button.state == ButtonState::Released => {
                app.search.cancel_drag();
            }
            Event::Key(key) if key.state == ButtonState::Pressed => {
                handle_key(app, key, theme, text);
                // libLuna dostarcza znaki w `KeyEvent.text` (nie `Event::Text`).
                // Bez tego pisanie w formularzu konta i w wiadomości nie działa,
                // a przytrzymany klawisz nie powtarza znaku.
                //
                // libLuna delivers characters in `KeyEvent.text` (not
                // `Event::Text`); without this, typing and key repeat die.
                if !key.modifiers.ctrl && !key.modifiers.logo {
                    if let Some(inserted) = &key.text {
                        if !inserted.is_empty() && !inserted.chars().any(char::is_control) {
                            handle_text(app, inserted);
                        }
                    }
                }
            }
            Event::Text(typed) => handle_text(app, typed),
            Event::Paste(text) => {
                app.paste_text(text);
            }
            Event::Clipboard(data) if data.mime == "text/plain" => {
                if let Ok(text) = std::str::from_utf8(&data.bytes) {
                    app.paste_text(text);
                }
            }
            Event::Drop { paths, .. } => {
                if app.view == View::Compose {
                    app.attach_paths(paths);
                } else if app.view == View::Mail {
                    app.compose_new();
                    app.attach_paths(paths);
                }
            }
            Event::Window(WindowEvent::CloseRequested) => app.pending_close = true,
            Event::Window(WindowEvent::Focused(false)) => app.search.set_focused(false),
            _ => {}
        }
    }
}

fn handle_scroll(app: &mut App, dx: f64, dy: f64, position: Point, lay: &Layout) {
    if dx.abs() > 0.0 {
        handle_message_swipe(app, dx, position);
        return;
    }
    match app.view {
        View::Mail => {
            if lay.list.contains(position) {
                // Dodatnie `dy` = rolka w dół → treść przewija się w dół.
                //
                // Positive `dy` means wheel-down → content scrolls down.
                app.list_scroll += dy;
                app.clamp_list_scroll();
            } else if lay.preview.contains(position) {
                // Górna granica jest pilnowana przy rysowaniu (treść bywa długa).
                app.body_scroll = (app.body_scroll + dy).max(0.0);
            }
        }
        View::Compose => {
            // Treść edytora przewija się sama za kursorem.
        }
        _ => {}
    }
}

fn message_row_at(app: &App, position: Point) -> Option<usize> {
    app.hits.iter().rev().find_map(|(hit, rect)| match hit {
        Hit::Message(index) if rect.contains(position) => Some(*index),
        _ => None,
    })
}

fn handle_message_swipe(app: &mut App, dx: f64, position: Point) {
    if app.view != View::Mail {
        return;
    }
    let Some(index) = message_row_at(app, position) else {
        return;
    };
    if app
        .swipe_cooldown_until
        .is_some_and(|until| Instant::now() < until)
    {
        return;
    }
    app.swipe_row = Some(index);
    app.swipe_dx = dx;
    app.swipe_at = Some(Instant::now());
    if dx.abs() >= SWIPE_THRESHOLD {
        app.swipe_dx = 0.0;
        app.swipe_row = None;
        app.swipe_at = None;
        app.swipe_cooldown_until = Some(Instant::now() + Duration::from_millis(450));
        app.select(index);
        if dx > 0.0 {
            app.delete_selected();
        } else {
            app.archive_selected();
        }
    }
}

fn handle_click(
    app: &mut App,
    position: Point,
    lay: &Layout,
    size: Size,
    theme: &Theme,
    text: &dyn TextLayout,
    extend_selection: bool,
) {
    // Kontrolki okna mają zawsze pierwszeństwo.
    let bar = HeaderBar::new().controls(ControlsSide::Right);
    if let Some(control) = bar.control_at(lay.header, theme, position) {
        match control {
            WindowControl::Minimize => app.pending_minimize = true,
            WindowControl::Maximize => app.pending_maximize = true,
            WindowControl::Close => app.pending_close = true,
        }
        return;
    }

    if let Some(panel) = context_menu_panel(app, size, theme, text) {
        if panel.contains(position) {
            if let Some(index) = app.context_menu.click_at(panel, position, theme) {
                app.context_menu_action(index);
            }
            return;
        }
        app.close_message_menu();
    }

    // Menu kont z paska bocznego jest nad treścią, ale pod kontrolkami okna.
    if app.account_menu_open {
        if let Some(panel) = account_menu_panel(app, lay, size, theme, text) {
            if panel.contains(position) {
                if let Some(index) = app.account_menu.click_at(panel, position, theme) {
                    app.account_menu_open = false;
                    let accounts = app.store.accounts.len();
                    if (1..=accounts).contains(&index) {
                        app.switch_account(index - 1);
                        // Szuflada w wąskim oknie nie może zasłaniać treści.
                        if size.width < 860.0 {
                            app.sidebar_visible = false;
                        }
                    } else if index == accounts + 2 {
                        app.open_account_settings_new();
                    } else if index == accounts + 3 {
                        app.open_account_settings();
                    }
                }
            } else {
                app.account_menu_open = false;
            }
        } else {
            app.account_menu_open = false;
        }
        return;
    }

    // Menu jest nad wszystkim.
    if app.menu_button.is_open() {
        let panel = menu_panel(app, lay.menu_btn, size, theme, text);
        if panel.contains(position) {
            if let Some(index) = app.menu.click_at(panel, position, theme) {
                app.menu_button.set_open(false);
                menu_action(app, index);
            }
        } else {
            app.menu_button.set_open(false);
        }
        return;
    }

    if app.view == View::Mail {
        if lay.menu_btn.contains(position) {
            app.account_menu_open = false;
            app.menu_button.toggle();
            return;
        }
        if lay.search_btn.contains(position) {
            app.search_active = !app.search_active;
            app.search.set_focused(app.search_active);
            if !app.search_active {
                app.search.clear();
                app.recompute();
            }
            return;
        }
        if lay.refresh_btn.contains(position) {
            app.refresh();
            return;
        }
        if lay.compose_btn.contains(position) {
            app.compose_new();
            return;
        }

        if lay.sidebar_btn.contains(position) {
            app.sidebar_visible = !app.sidebar_visible;
            return;
        }
        if let Some(field) = lay.search_field {
            if app.search.clear_at(field, theme, position) {
                app.search.clear();
                app.recompute();
                return;
            }
            if field.contains(position) {
                app.search
                    .place_cursor(field, theme, text, position, extend_selection);
                app.search.set_focused(true);
                // Klik zostaje klikiem; ruch powyżej progu przesuwa okno.
                app.search.begin_drag(position);
                return;
            }
        }
    }

    if app.view == View::Mail {
        if let Some((_, url)) = app
            .body_links
            .iter()
            .rev()
            .find(|(rect, _)| rect.contains(position))
            .cloned()
        {
            app.open_link(&url);
            return;
        }
    }

    // Trafienia z poprzedniej klatki (foldery, wiadomości, przyciski kart).
    if let Some((hit, rect)) = app
        .hits
        .iter()
        .rev()
        .find(|(_, rect)| !rect.is_empty() && rect.contains(position))
        .copied()
    {
        match hit {
            Hit::Folder(index) => {
                app.select_folder(index);
                app.search.set_focused(false);
                // W wąskim oknie pasek jest szufladą — po wyborze wraca treść.
                if size.width < 860.0 {
                    app.sidebar_visible = false;
                }
            }
            Hit::Message(index) => {
                app.search.set_focused(false);
                app.select(index);
                app.register_click(index);
            }
            Hit::Attachment(index) => {
                if let Some(attachment) = app
                    .open_body
                    .as_ref()
                    .and_then(|body| body.attachments.get(index))
                    .cloned()
                {
                    match crate::app::save_attachment(&attachment) {
                        Ok(path) => app.notify(format!(
                            "{}: {}",
                            app.tr("Saved attachment"),
                            path.display()
                        )),
                        Err(message) => app.notify(message),
                    }
                }
            }
            Hit::RemoveAttachment(index) => {
                if index < app.compose.attachments.len() {
                    app.compose.attachments.remove(index);
                }
            }
            Hit::ComposeField(field) => {
                app.compose.field = field;
                match field {
                    ComposeField::To => {
                        app.compose
                            .to
                            .place_cursor(rect, theme, text, position, extend_selection);
                    }
                    ComposeField::Cc => {
                        app.compose
                            .cc
                            .place_cursor(rect, theme, text, position, extend_selection);
                    }
                    ComposeField::Bcc => {
                        app.compose
                            .bcc
                            .place_cursor(rect, theme, text, position, extend_selection);
                    }
                    ComposeField::Subject => {
                        app.compose.subject.place_cursor(
                            rect,
                            theme,
                            text,
                            position,
                            extend_selection,
                        );
                    }
                    ComposeField::Body => {
                        app.compose.body.place_cursor(
                            rect,
                            theme,
                            text,
                            position,
                            extend_selection,
                        );
                    }
                }
                app.compose.focus();
            }
            Hit::ComposeSend => app.send_compose(),
            Hit::ComposeCancel => app.close_compose(),
            Hit::ComposeAttach => app.open_attach_picker(),
            Hit::PrefsField(field) => {
                app.prefs_form.field = field;
                app.prefs_form.focus();
                match field {
                    PrefsField::Signature => {
                        app.prefs_form.signature.place_cursor(
                            rect,
                            theme,
                            text,
                            position,
                            extend_selection,
                        );
                    }
                    PrefsField::SentFolder => {
                        app.prefs_form.sent_folder.place_cursor(
                            rect,
                            theme,
                            text,
                            position,
                            extend_selection,
                        );
                    }
                    PrefsField::ArchiveFolder => {
                        app.prefs_form.archive_folder.place_cursor(
                            rect,
                            theme,
                            text,
                            position,
                            extend_selection,
                        );
                    }
                    PrefsField::PollSeconds => {
                        app.prefs_form.poll_seconds.place_cursor(
                            rect,
                            theme,
                            text,
                            position,
                            extend_selection,
                        );
                    }
                }
            }
            Hit::PrefsToggleNotifications => {
                app.prefs_form.notifications = !app.prefs_form.notifications;
            }
            Hit::PrefsToggleImages => {
                app.prefs_form.load_remote_images = !app.prefs_form.load_remote_images;
            }
            Hit::PrefsSave => app.save_prefs(),
            Hit::PrefsCancel => app.cancel_prefs(),
            Hit::AccountField(field) => {
                app.account_form.field = field;
                app.account_form.confirm_remove = false;
                match field {
                    AccountField::Email => {
                        app.account_form.email.place_cursor(
                            rect,
                            theme,
                            text,
                            position,
                            extend_selection,
                        );
                    }
                    AccountField::Display => {
                        app.account_form.display.place_cursor(
                            rect,
                            theme,
                            text,
                            position,
                            extend_selection,
                        );
                    }
                    AccountField::Login => {
                        app.account_form.login.place_cursor(
                            rect,
                            theme,
                            text,
                            position,
                            extend_selection,
                        );
                    }
                    AccountField::Password => {
                        app.account_form.password.place_cursor(
                            rect,
                            theme,
                            text,
                            position,
                            extend_selection,
                        );
                    }
                    AccountField::ImapHost => {
                        app.account_form.imap_host.place_cursor(
                            rect,
                            theme,
                            text,
                            position,
                            extend_selection,
                        );
                    }
                    AccountField::ImapPort => {
                        app.account_form.imap_port.place_cursor(
                            rect,
                            theme,
                            text,
                            position,
                            extend_selection,
                        );
                    }
                    AccountField::SmtpHost => {
                        app.account_form.smtp_host.place_cursor(
                            rect,
                            theme,
                            text,
                            position,
                            extend_selection,
                        );
                    }
                    AccountField::SmtpPort => {
                        app.account_form.smtp_port.place_cursor(
                            rect,
                            theme,
                            text,
                            position,
                            extend_selection,
                        );
                    }
                }
                app.account_form.focus();
            }
            Hit::AccountMenu => {
                app.menu_button.set_open(false);
                app.open_account_menu();
            }
            Hit::AccountRemove => {
                if app.account_form.confirm_remove {
                    app.remove_active_account();
                } else {
                    app.account_form.confirm_remove = true;
                    app.account_form.message =
                        Some(app.tr("Click again to remove this account").to_owned());
                }
            }
            Hit::AccountSave => app.save_account(),
            Hit::AccountCancel => {
                app.view = View::Mail;
                app.account_form.message = None;
            }
            Hit::AccountDetect => app.account_form.detect(),
            Hit::PasswordPeek => {
                app.account_form.password.toggle_peek();
            }
            Hit::AboutClose => app.view = View::Mail,
            Hit::SidebarToggle => app.sidebar_visible = !app.sidebar_visible,
            Hit::RetryConnect | Hit::Configure => app.open_account_settings(),
            Hit::Reply => app.compose_reply(),
            Hit::Forward => app.compose_forward(),
            Hit::ToggleStar => app.toggle_flag(),
            Hit::DeleteMessage => app.delete_selected(),
            Hit::LoadImages => app.load_current_images(),
        }
        return;
    }

    // Przeciąganie okna za pasek tytułu (dwuklik obsługuje platforma).
    if lay.header.contains(position) && !matches!(app.view, View::Account | View::Prefs) {
        app.pending_move = true;
    }
}

fn menu_action(app: &mut App, index: usize) {
    match index {
        1 => app.compose_new(),
        2 => app.compose_reply(),
        3 => app.compose_forward(),
        6 => app.refresh(),
        7 => app.mark_seen(true, true),
        8 => app.mark_seen(false, true),
        9 => app.toggle_flag(),
        10 => app.delete_selected(),
        13 => app.open_account_menu(),
        14 => app.open_account_settings_new(),
        15 => app.open_account_settings(),
        16 => app.open_prefs(),
        17 => app.view = View::About,
        18 => app.pending_close = true,
        _ => {}
    }
}

fn handle_text(app: &mut App, typed: &str) {
    if app.view == View::About {
        return;
    }
    if app.view == View::Mail && !app.search.is_focused() {
        return;
    }
    let cleaned: String = typed.chars().filter(|ch| !ch.is_control()).collect();
    if !cleaned.is_empty() {
        app.insert_text(&cleaned);
    }
}

fn handle_key(app: &mut App, key: &KeyEvent, theme: &Theme, text: &dyn TextLayout) {
    let ctrl = key.modifiers.ctrl;
    let shift = key.modifiers.shift;

    if ctrl && key.keysym == KEY_Q {
        app.pending_close = true;
        return;
    }
    if key.keysym == KEY_F1 {
        app.view = View::About;
        return;
    }
    if ctrl {
        match key.keysym {
            KEY_N => {
                app.compose_new();
                return;
            }
            KEY_R if shift => {
                app.mark_seen(true, true);
                return;
            }
            KEY_R => {
                app.compose_reply();
                return;
            }
            KEY_U if shift => {
                app.mark_seen(false, true);
                return;
            }
            KEY_F if shift => {
                app.compose_forward();
                return;
            }
            KEY_F => {
                if app.view == View::Mail {
                    app.search_active = true;
                    app.search.set_focused(true);
                }
                return;
            }
            KEY_A => {
                app.select_all();
                return;
            }
            KEY_C => {
                if let Some(text) = app.copy() {
                    app.pending_copy = Some(text);
                }
                return;
            }
            KEY_X => {
                if let Some(text) = app.cut() {
                    app.pending_copy = Some(text);
                }
                return;
            }
            KEY_V => {
                app.pending_paste = true;
                return;
            }
            KEY_S if matches!(app.view, View::Account | View::Prefs) => {
                if app.view == View::Account {
                    app.save_account();
                } else {
                    app.save_prefs();
                }
                return;
            }
            KEY_RETURN | KEY_KP_ENTER => {
                match app.view {
                    View::Compose => app.send_compose(),
                    View::Account => app.save_account(),
                    View::Prefs => app.save_prefs(),
                    _ => {}
                }
                return;
            }
            _ => {}
        }
    }
    if key.keysym == KEY_F5 {
        app.refresh();
        return;
    }

    match app.view {
        View::About => {
            if matches!(key.keysym, KEY_ESCAPE | KEY_RETURN | KEY_KP_ENTER) {
                app.view = View::Mail;
            }
        }
        View::Compose => handle_compose_key(app, key, theme, text),
        View::Account => handle_account_key(app, key),
        View::Prefs => handle_prefs_key(app, key),
        View::Mail => handle_mail_key(app, key),
    }
}

fn handle_prefs_key(app: &mut App, key: &KeyEvent) {
    let shift = key.modifiers.shift;
    match key.keysym {
        KEY_ESCAPE => app.cancel_prefs(),
        KEY_TAB => {
            if shift {
                app.focus_previous();
            } else {
                app.focus_next();
            }
        }
        KEY_BACKSPACE => app.backspace(),
        KEY_DELETE => app.delete_forward(),
        KEY_LEFT => app.move_cursor(-1, 0, shift),
        KEY_RIGHT => app.move_cursor(1, 0, shift),
        KEY_UP => {
            app.prefs_form.field = app.prefs_form.field.previous();
            app.prefs_form.focus();
        }
        KEY_DOWN => {
            app.prefs_form.field = app.prefs_form.field.next();
            app.prefs_form.focus();
        }
        KEY_HOME => app.cursor_home(shift),
        KEY_END => app.cursor_end(shift),
        _ => {}
    }
}

fn handle_compose_key(app: &mut App, key: &KeyEvent, theme: &Theme, text: &dyn TextLayout) {
    let shift = key.modifiers.shift;
    match key.keysym {
        KEY_ESCAPE => app.close_compose(),
        KEY_TAB => {
            if shift {
                app.focus_previous();
            } else {
                app.focus_next();
            }
        }
        KEY_RETURN | KEY_KP_ENTER if app.compose.field != ComposeField::Body => {
            app.focus_next();
        }
        KEY_RETURN | KEY_KP_ENTER => app.compose.body.insert_newline(),
        KEY_BACKSPACE => app.backspace(),
        KEY_DELETE => app.delete_forward(),
        KEY_LEFT => app.move_cursor(-1, 0, shift),
        KEY_RIGHT => app.move_cursor(1, 0, shift),
        KEY_UP if app.compose.field == ComposeField::Body && app.compose_body_width > 0.0 => app
            .compose
            .body
            .move_visual(-1, app.compose_body_width, theme, text),
        KEY_DOWN if app.compose.field == ComposeField::Body && app.compose_body_width > 0.0 => app
            .compose
            .body
            .move_visual(1, app.compose_body_width, theme, text),
        KEY_UP => app.move_cursor(0, -1, shift),
        KEY_DOWN => app.move_cursor(0, 1, shift),
        KEY_HOME => app.cursor_home(shift),
        KEY_END => app.cursor_end(shift),
        _ => {}
    }
}

fn handle_account_key(app: &mut App, key: &KeyEvent) {
    let shift = key.modifiers.shift;
    match key.keysym {
        KEY_ESCAPE => {
            app.view = View::Mail;
            app.account_form.message = None;
        }
        KEY_TAB => {
            if shift {
                app.focus_previous();
            } else {
                app.focus_next();
            }
        }
        KEY_RETURN | KEY_KP_ENTER => app.save_account(),
        KEY_BACKSPACE => app.backspace(),
        KEY_DELETE => app.delete_forward(),
        KEY_LEFT => app.move_cursor(-1, 0, shift),
        KEY_RIGHT => app.move_cursor(1, 0, shift),
        KEY_HOME => app.cursor_home(shift),
        KEY_END => app.cursor_end(shift),
        _ => {}
    }
}

fn handle_mail_key(app: &mut App, key: &KeyEvent) {
    if app.search.is_focused() {
        match key.keysym {
            KEY_ESCAPE => {
                app.search.set_focused(false);
                app.search_active = false;
                app.search.clear();
                app.recompute();
            }
            KEY_BACKSPACE => {
                app.search.backspace();
                app.recompute();
            }
            KEY_DELETE => {
                app.search.delete_forward();
                app.recompute();
            }
            KEY_LEFT => app.search.move_left_selecting(key.modifiers.shift),
            KEY_RIGHT => app.search.move_right_selecting(key.modifiers.shift),
            KEY_HOME => app.search.home_selecting(key.modifiers.shift),
            KEY_END => app.search.end_selecting(key.modifiers.shift),
            KEY_UP => {
                app.search.set_focused(false);
                app.move_selection(-1);
            }
            KEY_DOWN => {
                app.search.set_focused(false);
                app.move_selection(1);
            }
            KEY_RETURN | KEY_KP_ENTER => app.search.set_focused(false),
            _ => {}
        }
        return;
    }

    match key.keysym {
        KEY_ESCAPE => {
            if app.menu_button.is_open() {
                app.menu_button.set_open(false);
            } else if app.search_active || !app.search.is_empty() {
                app.search_active = false;
                app.search.clear();
                app.recompute();
            }
        }
        KEY_UP => app.move_selection(-1),
        KEY_DOWN => app.move_selection(1),
        KEY_PAGE_UP => app.move_selection(-8),
        KEY_PAGE_DOWN => app.move_selection(8),
        KEY_HOME => app.select_first(),
        KEY_END => app.select_last(),
        KEY_RETURN | KEY_KP_ENTER => {
            // Enter „otwiera” wiadomość — podgląd jest już widoczny, więc
            // przenosimy fokus z listy i oznaczamy jako przeczytane.
            app.mark_seen(true, false);
        }
        KEY_DELETE => app.delete_selected(),
        KEY_S => app.toggle_flag(),
        KEY_N => app.compose_new(),
        KEY_R => app.compose_reply(),
        KEY_F => app.compose_forward(),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use libluna_render::TextEngine;
    use std::cell::RefCell;
    use std::rc::Rc;

    fn setup() -> (App, Theme) {
        // `App::demo_with_i18n` nie czyta `~/.config` i nie uruchamia wątku sieciowego.
        let i18n = Rc::new(RefCell::new(crate::i18n::new("pl")));
        let mut app = App::demo_with_i18n(i18n);
        app.load_demo();
        (app, Theme::dark())
    }

    #[test]
    fn layout_turns_sidebar_into_a_drawer_in_narrow_windows() {
        let (mut app, theme) = setup();
        app.sidebar_visible = true;
        let narrow = layout(&app, Size::new(600.0, 600.0), &theme);
        // Szuflada nad treścią: lista zaczyna się od marginesu okna.
        assert!(narrow.sidebar.is_some());
        assert!(narrow.list.x() <= CONTENT_MARGIN + 1.0);
        let wide = layout(&app, Size::new(1100.0, 700.0), &theme);
        assert!(wide.sidebar.is_some());
        assert!(wide.list.x() >= wide.sidebar.unwrap().width());
    }

    #[test]
    fn sidebar_toggle_hides_even_on_wide_windows() {
        let (mut app, theme) = setup();
        app.sidebar_visible = false;
        let wide = layout(&app, Size::new(1100.0, 700.0), &theme);
        assert!(wide.sidebar.is_none());
    }

    #[test]
    fn header_buttons_do_not_overlap_window_controls() {
        let (app, theme) = setup();
        let lay = layout(&app, Size::new(900.0, 700.0), &theme);
        let bar = HeaderBar::new().controls(ControlsSide::Right);
        let controls = bar.controls_layout(lay.header, &theme);
        let minimize = controls.minimize.expect("kontrolka");
        assert!(lay.menu_btn.right() <= minimize.x());
    }

    #[test]
    fn previews_stay_inside_the_window() {
        let (app, theme) = setup();
        for width in [480.0, 700.0, 1000.0, 1600.0] {
            let lay = layout(&app, Size::new(width, 720.0), &theme);
            assert!(lay.list.right() <= lay.preview.right() + 0.5);
            assert!(lay.preview.right() <= width + 0.5);
            assert!(lay.list.width() > 0.0);
        }
    }

    fn click_hit(app: &mut App, theme: &Theme, size: Size, want: Hit) {
        let text = TextEngine::system();
        let mut scene = Scene::new();
        paint(app, &mut scene, size, theme, &text);
        let (_, rect) = app
            .hits
            .iter()
            .find(|(hit, _)| *hit == want)
            .copied()
            .unwrap_or_else(|| panic!("brak trafienia {want:?}"));
        let lay = layout(app, size, theme);
        handle_click(app, rect.center(), &lay, size, theme, &text, false);
    }

    #[test]
    fn clicking_an_account_field_focuses_it_and_paste_lands_there() {
        let (mut app, theme) = setup();
        let size = Size::new(1080.0, 720.0);
        app.open_account_settings();
        click_hit(
            &mut app,
            &theme,
            size,
            Hit::AccountField(AccountField::Email),
        );
        assert_eq!(app.account_form.field, AccountField::Email);
        assert!(app.account_form.email.is_focused());

        let text = TextEngine::system();
        handle_events(
            &mut app,
            &[Event::Paste("ala@example.org".into())],
            size,
            &theme,
            &text,
        );
        assert_eq!(app.account_form.email.text(), "ala@example.org");
    }

    #[test]
    fn clicking_compose_body_focuses_it_and_paste_lands_there() {
        let (mut app, theme) = setup();
        let size = Size::new(1080.0, 720.0);
        app.compose_new();
        click_hit(
            &mut app,
            &theme,
            size,
            Hit::ComposeField(ComposeField::Body),
        );
        assert_eq!(app.compose.field, ComposeField::Body);
        assert!(app.compose.body.is_focused());

        let text = TextEngine::system();
        handle_events(
            &mut app,
            &[Event::Paste("Treść wklejona".into())],
            size,
            &theme,
            &text,
        );
        assert!(app.compose.body.text().contains("Treść wklejona"));
    }

    #[test]
    fn clicking_compose_attach_opens_file_picker() {
        let (mut app, theme) = setup();
        let size = Size::new(1080.0, 720.0);
        app.compose_new();
        click_hit(&mut app, &theme, size, Hit::ComposeAttach);
        assert!(
            app.attach_picker.is_some(),
            "przycisk Dodaj załącznik powinien otwierać wybór plików"
        );
    }

    #[test]
    fn prefs_view_toggles_switches_and_edits_signature() {
        let (mut app, theme) = setup();
        let size = Size::new(1080.0, 720.0);
        app.open_prefs();
        let before = app.prefs_form.notifications;
        click_hit(&mut app, &theme, size, Hit::PrefsToggleNotifications);
        assert_eq!(app.prefs_form.notifications, !before);
        let before = app.prefs_form.load_remote_images;
        click_hit(&mut app, &theme, size, Hit::PrefsToggleImages);
        assert_eq!(app.prefs_form.load_remote_images, !before);

        click_hit(
            &mut app,
            &theme,
            size,
            Hit::PrefsField(PrefsField::Signature),
        );
        assert_eq!(app.prefs_form.field, PrefsField::Signature);
        app.prefs_form.signature.set_text("");
        let text = TextEngine::system();
        handle_events(
            &mut app,
            &[Event::Paste("Pozdrawiam".into())],
            size,
            &theme,
            &text,
        );
        assert_eq!(app.prefs_form.signature.text(), "Pozdrawiam");
    }

    #[test]
    fn account_form_arrow_keys_move_the_caret() {
        let (mut app, theme) = setup();
        let size = Size::new(1080.0, 720.0);
        let text = TextEngine::system();
        app.open_account_settings();
        app.account_form.field = AccountField::Email;
        app.account_form.focus();
        app.account_form.email.set_text("abcdef");

        let key = |keysym| KeyEvent {
            keysym,
            keycode: 0,
            text: None,
            state: ButtonState::Pressed,
            modifiers: libluna_core::Modifiers::NONE,
            repeat: false,
        };
        // Wcześniej `move_cursor` zwracał wcześnie dla formularza konta.
        handle_events(&mut app, &[Event::Key(key(KEY_LEFT))], size, &theme, &text);
        app.insert_text("X");
        assert_eq!(app.account_form.email.text(), "abcdeXf");

        handle_events(&mut app, &[Event::Key(key(KEY_HOME))], size, &theme, &text);
        app.insert_text("H");
        assert_eq!(app.account_form.email.text(), "HabcdeXf");

        handle_events(&mut app, &[Event::Key(key(KEY_END))], size, &theme, &text);
        app.insert_text("E");
        assert_eq!(app.account_form.email.text(), "HabcdeXfE");
    }

    #[test]
    fn account_form_typing_and_repeat_use_key_text() {
        let (mut app, theme) = setup();
        let size = Size::new(1080.0, 720.0);
        let text = TextEngine::system();
        app.open_account_settings();
        app.account_form.field = AccountField::Email;
        app.account_form.focus();
        app.account_form.email.set_text("");

        let typed = |ch: &str, repeat: bool| KeyEvent {
            keysym: ch.chars().next().unwrap_or_default() as u32,
            keycode: 0,
            text: Some(ch.to_owned()),
            state: ButtonState::Pressed,
            modifiers: libluna_core::Modifiers::NONE,
            repeat,
        };
        handle_events(
            &mut app,
            &[Event::Key(typed("a", false))],
            size,
            &theme,
            &text,
        );
        handle_events(
            &mut app,
            &[Event::Key(typed("a", true))],
            size,
            &theme,
            &text,
        );
        assert_eq!(app.account_form.email.text(), "aa", "powtarzanie liter");

        let backspace = KeyEvent {
            keysym: KEY_BACKSPACE,
            keycode: 0,
            text: None,
            state: ButtonState::Pressed,
            modifiers: libluna_core::Modifiers::NONE,
            repeat: true,
        };
        handle_events(&mut app, &[Event::Key(backspace)], size, &theme, &text);
        assert_eq!(app.account_form.email.text(), "a", "powtarzany Backspace");
    }

    #[test]
    fn click_inside_an_existing_field_sets_the_exact_cursor() {
        let (mut app, theme) = setup();
        let size = Size::new(1080.0, 720.0);
        app.open_account_settings();
        app.account_form.email.set_text("abcdef@example.org");

        let text = TextEngine::system();
        let mut scene = Scene::new();
        paint(&mut app, &mut scene, size, &theme, &text);
        let (_, rect) = app
            .hits
            .iter()
            .find(|(hit, _)| *hit == Hit::AccountField(AccountField::Email))
            .copied()
            .expect("pole e-mail");
        let lay = layout(&app, size, &theme);

        // Klik przy lewej krawędzi pola → kursor na początku.
        handle_click(
            &mut app,
            Point::new(rect.x() + 2.0, rect.center().y),
            &lay,
            size,
            &theme,
            &text,
            false,
        );
        app.insert_text("X");
        assert_eq!(app.account_form.email.text(), "Xabcdef@example.org");

        // Klik przy prawej krawędzi → kursor na końcu (pole się przewija).
        handle_click(
            &mut app,
            Point::new(rect.right() - 2.0, rect.center().y),
            &lay,
            size,
            &theme,
            &text,
            false,
        );
        app.insert_text("Y");
        assert_eq!(app.account_form.email.text(), "Xabcdef@example.orgY");
    }

    #[test]
    fn remote_images_show_information_bar_and_load_action() {
        let (mut app, theme) = setup();
        let document = crate::html::parse_html(
            "<p>Treść</p><img src=\"https://example.org/zdjecie.png\" alt=\"Zdjęcie\" width=\"320\">",
        );
        let text = document.to_text();
        app.open_body = Some(crate::model::MessageBody {
            text,
            document: Some(document),
            attachments: Vec::new(),
        });
        let text_engine = TextEngine::system();
        let mut scene = Scene::new();
        let size = Size::new(1080.0, 720.0);
        paint(&mut app, &mut scene, size, &theme, &text_engine);
        assert!(app.hits.iter().any(|(hit, _)| *hit == Hit::LoadImages));

        let key = format!(
            "{}/{}",
            app.folder_name(),
            app.selected_message_id().expect("wybrana wiadomość")
        );
        app.images_allowed.insert(key);
        let mut scene = Scene::new();
        paint(&mut app, &mut scene, size, &theme, &text_engine);
        assert!(!app.hits.iter().any(|(hit, _)| *hit == Hit::LoadImages));
    }

    #[test]
    fn rich_html_body_paints_clickable_links_inside_preview() {
        let (mut app, theme) = setup();
        let document = crate::html::parse_html(
            "<p>Zobacz <a href=\"https://example.org/artykul\">stronę</a>.</p>\
             <table><tr><th>Usługa</th><th>Cena</th></tr>\
             <tr><td>Hosting</td><td><a href=\"https://example.org/cennik\">10 zł</a></td></tr></table>",
        );
        let text = document.to_text();
        app.open_body = Some(crate::model::MessageBody {
            text,
            document: Some(document),
            attachments: Vec::new(),
        });
        app.body_scroll = 0.0;
        let text_engine = TextEngine::system();
        let mut scene = Scene::new();
        let size = Size::new(1080.0, 720.0);
        paint(&mut app, &mut scene, size, &theme, &text_engine);

        assert!(app
            .body_links
            .iter()
            .any(|(_, url)| url == "https://example.org/artykul"));
        assert!(app
            .body_links
            .iter()
            .any(|(_, url)| url == "https://example.org/cennik"));
        let lay = layout(&app, size, &theme);
        assert!(app
            .body_links
            .iter()
            .all(|(rect, _)| !rect.is_empty() && lay.preview.contains(rect.center())));
    }

    #[test]
    fn right_click_on_message_opens_context_menu() {
        let (mut app, theme) = setup();
        let text = TextEngine::system();
        let size = Size::new(1080.0, 720.0);
        let mut scene = Scene::new();
        paint(&mut app, &mut scene, size, &theme, &text);
        let row_center = app
            .hits
            .iter()
            .find_map(|(hit, rect)| (*hit == Hit::Message(0)).then(|| rect.center()))
            .expect("wiersz wiadomości");
        let event = Event::PointerButton(libluna_core::PointerEvent {
            position: row_center,
            button: PointerButton::Right,
            state: ButtonState::Pressed,
            modifiers: libluna_core::Modifiers::NONE,
        });
        handle_events(&mut app, &[event], size, &theme, &text);
        assert!(app.context_menu_pos.is_some());
        assert_eq!(app.selected, 0);
    }

    #[test]
    fn preview_parses_html_even_when_backend_returns_only_text() {
        let (mut app, theme) = setup();
        app.open_body = Some(crate::model::MessageBody {
            text: "<!DOCTYPE html><html><body><p>Treść <a href=\"https://example.org\">link</a></p></body></html>"
                .to_owned(),
            document: None,
            attachments: Vec::new(),
        });
        let text_engine = TextEngine::system();
        let mut scene = Scene::new();
        let size = Size::new(1080.0, 720.0);
        paint(&mut app, &mut scene, size, &theme, &text_engine);
        assert!(app
            .body_links
            .iter()
            .any(|(_, url)| url == "https://example.org"));
    }

    #[test]
    fn horizontal_swipe_deletes_or_archives_message() {
        let (mut app, theme) = setup();
        let text = TextEngine::system();
        let size = Size::new(1080.0, 720.0);
        let mut scene = Scene::new();
        paint(&mut app, &mut scene, size, &theme, &text);
        let row_center = app
            .hits
            .iter()
            .find_map(|(hit, rect)| (*hit == Hit::Message(0)).then(|| rect.center()))
            .expect("wiersz wiadomości");
        let before = app.messages.len();
        let swipe_left = Event::Scroll(libluna_core::ScrollEvent {
            position: row_center,
            dx: 120.0,
            dy: 0.0,
            ..Default::default()
        });
        handle_events(&mut app, &[swipe_left], size, &theme, &text);
        assert_eq!(app.messages.len(), before - 1);

        // Drugi gest (w prawo) archiwizuje wiadomość (nowy egzemplarz = brak cooldownu).
        let (mut app, theme) = setup();
        let mut scene = Scene::new();
        paint(&mut app, &mut scene, size, &theme, &text);
        let row_center = app
            .hits
            .iter()
            .find_map(|(hit, rect)| (*hit == Hit::Message(0)).then(|| rect.center()))
            .expect("wiersz wiadomości");
        let before = app.messages.len();
        let swipe_right = Event::Scroll(libluna_core::ScrollEvent {
            position: row_center,
            dx: -120.0,
            dy: 0.0,
            ..Default::default()
        });
        handle_events(&mut app, &[swipe_right], size, &theme, &text);
        assert_eq!(app.messages.len(), before - 1);
    }
}
