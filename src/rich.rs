//! Układanie i rysowanie strukturalnej treści wiadomości.
//!
//! Renderer jest celowo lekki: dokument z [`crate::html`] zamieniamy na listę
//! linii i prostokątów, a potem rysujemy je w istniejącym podglądzie. Dzięki
//! temu linki zachowują klikalne obszary, a tabele mają prawdziwe kolumny i
//! obramowania, bez wprowadzania pełnego silnika HTML do UI.

use std::collections::HashMap;
use std::sync::Arc;

use libluna_core::style::weight;
use libluna_core::{IconTheme, Rect, Theme};
use libluna_i18n::LunaI18n;
use libluna_render::{ImageData, TextLayout};
use libluna_widgets::{paint_icon_themed, IconName, PaintCtx};

use crate::html::{Block, ImageBlock, Inline, RichDocument, Table};

const BODY_WEIGHT: u16 = weight::NORMAL;
const CELL_PAD: f64 = 6.0;
const TABLE_BORDER: f64 = 1.0;

/// Gotowy układ treści gotowy do narysowania w podglądzie.
#[derive(Debug, Clone, Default)]
pub struct RichLayout {
    pub height: f64,
    ops: Vec<Op>,
    image_fallback: String,
}

#[derive(Debug, Clone)]
struct LaidSpan {
    x: f64,
    text: String,
    width: f64,
    size: f64,
    weight: u16,
    italic: bool,
    link: Option<String>,
    dim: bool,
    code: bool,
}

#[derive(Debug, Clone)]
struct LaidLine {
    top: f64,
    height: f64,
    spans: Vec<LaidSpan>,
}

#[derive(Debug, Clone)]
enum Op {
    Line(LaidLine),
    Rect {
        top: f64,
        height: f64,
        x: f64,
        width: f64,
        kind: RectKind,
    },
    Image {
        top: f64,
        height: f64,
        x: f64,
        width: f64,
        alt: String,
        image: Option<Arc<ImageData>>,
    },
}

#[derive(Debug, Clone, Copy)]
enum RectKind {
    Divider,
    TableHeader,
    TableBorder,
    QuoteBar,
    CodeBlock,
}

#[derive(Debug, Clone)]
enum Token {
    Break,
    Word {
        text: String,
        weight: u16,
        italic: bool,
        link: Option<String>,
        space_before: bool,
        code: bool,
    },
}

/// Układa dokument w podanej szerokości.
pub fn layout(
    doc: &RichDocument,
    width: f64,
    theme: &Theme,
    text: &dyn TextLayout,
    images: &HashMap<String, Arc<ImageData>>,
    i18n: &LunaI18n,
) -> RichLayout {
    let mut ctx = LayoutCtx {
        theme,
        text,
        images,
        ops: Vec::new(),
        y: 0.0,
    };
    ctx.blocks(&doc.blocks, 0.0, width.max(1.0), false);
    RichLayout {
        height: ctx.y.max(0.0),
        ops: ctx.ops,
        image_fallback: i18n.tr("Image not loaded").to_owned(),
    }
}

impl RichLayout {
    /// Rysuje treść w prostokącie `clip` (lewy górny róg `x`/`top`, przewinięcie `scroll`).
    ///
    /// Dla każdego widocznego fragmentu linku dopisuje prostokąt trafienia do `links`.
    pub fn paint(
        &self,
        ctx: &mut PaintCtx,
        x: f64,
        top: f64,
        scroll: f64,
        clip: Rect,
        links: &mut Vec<(Rect, String)>,
    ) {
        let colors = ctx.theme.colors;
        let offset = top - scroll;
        for op in &self.ops {
            match op {
                Op::Line(line) => {
                    let line_top = offset + line.top;
                    if line_top + line.height < clip.y() || line_top > clip.bottom() {
                        continue;
                    }
                    let center_y = line_top + line.height / 2.0;
                    for span in &line.spans {
                        let span_x = x + span.x;
                        let span_rect =
                            Rect::from_xywh(span_x, line_top, span.width.max(1.0), line.height);
                        if span_rect.right() < clip.x() || span_rect.x() > clip.right() {
                            continue;
                        }
                        if span.code {
                            let bg = Rect::from_xywh(
                                span_rect.x() - 2.0,
                                span_rect.y() + 1.0,
                                span_rect.width() + 4.0,
                                (span_rect.height() - 2.0).max(1.0),
                            );
                            ctx.scene.fill_rounded_rect(bg, 3.0, colors.shade);
                        }
                        let color = if span.link.is_some() {
                            colors.accent
                        } else if span.dim {
                            colors.dim_text
                        } else {
                            colors.text
                        };
                        if span.italic {
                            ctx.label_left_styled(
                                span_x,
                                center_y,
                                &span.text,
                                span.size,
                                span.weight,
                                true,
                                color,
                            );
                        } else {
                            ctx.label_left(
                                span_x,
                                center_y,
                                &span.text,
                                span.size,
                                span.weight,
                                color,
                            );
                        }
                        if let Some(url) = &span.link {
                            let underline_y = center_y + span.size * 0.35 + 1.5;
                            ctx.scene.fill_rect(
                                Rect::from_xywh(span_x, underline_y, span.width.max(1.0), 1.0),
                                colors.accent.scale_alpha(0.75),
                            );
                            links.push((span_rect, url.clone()));
                        }
                    }
                }
                Op::Rect {
                    top: rect_top,
                    height,
                    x: rect_x,
                    width,
                    kind,
                } => {
                    let screen_top = offset + rect_top;
                    if screen_top + height < clip.y() || screen_top > clip.bottom() {
                        continue;
                    }
                    let color = match kind {
                        RectKind::Divider => colors.border,
                        RectKind::TableHeader => colors.shade,
                        RectKind::TableBorder => colors.border.scale_alpha(0.75),
                        RectKind::QuoteBar => colors.accent.scale_alpha(0.65),
                        RectKind::CodeBlock => colors.shade,
                    };
                    ctx.scene.fill_rect(
                        Rect::from_xywh(x + rect_x, screen_top, *width, *height),
                        color,
                    );
                }
                Op::Image {
                    top: image_top,
                    height,
                    x: image_x,
                    width,
                    alt,
                    image,
                } => {
                    let screen_top = offset + image_top;
                    if screen_top + height < clip.y() || screen_top > clip.bottom() {
                        continue;
                    }
                    let rect = Rect::from_xywh(x + image_x, screen_top, *width, *height);
                    if let Some(image) = image {
                        ctx.scene.image(rect, image.clone());
                    } else {
                        ctx.scene.fill_rounded_rect(rect, 4.0, colors.shade);
                        ctx.scene.stroke_rounded_rect(rect, 4.0, 1.0, colors.border);
                        let icon =
                            Rect::from_xywh(rect.x() + 10.0, rect.center().y - 8.0, 16.0, 16.0);
                        paint_icon_themed(
                            ctx,
                            IconName::ImageOff,
                            icon,
                            colors.dim_text,
                            IconTheme::Monochrome,
                        );
                        let label = if alt.trim().is_empty() {
                            self.image_fallback.clone()
                        } else {
                            alt.clone()
                        };
                        ctx.label_left_fit(
                            icon.right() + 8.0,
                            rect.center().y,
                            &label,
                            ctx.theme.typography.caption.size,
                            weight::NORMAL,
                            colors.dim_text,
                            (rect.right() - icon.right() - 18.0).max(0.0),
                        );
                    }
                }
            }
        }
    }
}

struct LayoutCtx<'a> {
    theme: &'a Theme,
    text: &'a dyn TextLayout,
    images: &'a HashMap<String, Arc<ImageData>>,
    ops: Vec<Op>,
    y: f64,
}

impl LayoutCtx<'_> {
    fn blocks(&mut self, blocks: &[Block], x: f64, width: f64, dim: bool) {
        let group_top = self.y;
        for block in blocks {
            if self.y > group_top {
                self.y += gap_for(block);
            }
            match block {
                Block::Paragraph(spans) => {
                    let style = self.theme.typography.body;
                    let lines = self.wrap(
                        spans,
                        x,
                        width,
                        style.size,
                        BODY_WEIGHT,
                        style.line_height,
                        dim,
                    );
                    self.push_lines(lines);
                }
                Block::Heading { level, spans } => {
                    let body = self.theme.typography.body;
                    let scale = match level {
                        1 => 1.5,
                        2 => 1.35,
                        3 => 1.2,
                        _ => 1.1,
                    };
                    let lines = self.wrap(
                        spans,
                        x,
                        width,
                        body.size * scale,
                        weight::BOLD,
                        body.line_height * scale,
                        dim,
                    );
                    self.push_lines(lines);
                }
                Block::ListItem {
                    depth,
                    marker,
                    spans,
                } => {
                    let style = self.theme.typography.body;
                    let indent = 12.0 + *depth as f64 * 18.0;
                    let mut prefixed = Vec::with_capacity(spans.len() + 1);
                    prefixed.push(Inline {
                        text: format!("{marker} "),
                        ..Inline::default()
                    });
                    prefixed.extend(spans.iter().cloned());
                    let lines = self.wrap(
                        &prefixed,
                        x + indent,
                        (width - indent).max(1.0),
                        style.size,
                        BODY_WEIGHT,
                        style.line_height,
                        dim,
                    );
                    self.push_lines(lines);
                }
                Block::Quote(children) => {
                    let top = self.y;
                    let bar_x = x;
                    self.blocks(children, x + 14.0, (width - 14.0).max(1.0), true);
                    let height = self.y - top;
                    if height > 0.0 {
                        self.ops.push(Op::Rect {
                            top,
                            height,
                            x: bar_x,
                            width: 3.0,
                            kind: RectKind::QuoteBar,
                        });
                    }
                }
                Block::Centered(children) => self.centered(children, x, width, dim),
                Block::Preformatted(spans) => self.preformatted(spans, x, width, dim),
                Block::Table(table) => self.table(table, x, width, dim),
                Block::Image(image) => self.image(image, x, width),
                Block::Divider => {
                    self.ops.push(Op::Rect {
                        top: self.y,
                        height: 1.0,
                        x,
                        width,
                        kind: RectKind::Divider,
                    });
                    self.y += 1.0;
                }
            }
        }
    }

    fn wrap(
        &self,
        inlines: &[Inline],
        x: f64,
        width: f64,
        size: f64,
        base_weight: u16,
        line_height: f64,
        dim: bool,
    ) -> Vec<LaidLine> {
        if width <= 0.0 {
            return Vec::new();
        }
        let tokens = tokenize(inlines, base_weight);
        if tokens.is_empty() {
            return Vec::new();
        }
        let mut lines: Vec<LaidLine> = Vec::new();
        let mut spans: Vec<LaidSpan> = Vec::new();
        let mut cursor = 0.0f64;

        let flush_line =
            |lines: &mut Vec<LaidLine>, spans: &mut Vec<LaidSpan>, cursor: &mut f64| {
                lines.push(LaidLine {
                    top: 0.0,
                    height: line_height,
                    spans: std::mem::take(spans),
                });
                *cursor = 0.0;
            };

        for token in tokens {
            match token {
                Token::Break => {
                    flush_line(&mut lines, &mut spans, &mut cursor);
                }
                Token::Word {
                    text,
                    weight,
                    italic,
                    link,
                    space_before,
                    code,
                } => {
                    let word_width = self.text.measure_style(&text, size, weight, italic).width;
                    let space_width = self.text.measure(" ", size, base_weight).width;
                    if cursor > 0.0 && space_before {
                        cursor += space_width;
                    }
                    if cursor > 0.0 && cursor + word_width > width {
                        // Spacja na końcu linii niepotrzebna.
                        trim_trailing_space(&mut spans);
                        flush_line(&mut lines, &mut spans, &mut cursor);
                    }
                    if cursor == 0.0 && word_width > width {
                        // Długie słowo (np. URL) dzielimy po znakach.
                        let mut chunk = String::new();
                        let mut chunk_width = 0.0;
                        for ch in text.chars() {
                            let mut probe = chunk.clone();
                            probe.push(ch);
                            let probe_width =
                                self.text.measure_style(&probe, size, weight, italic).width;
                            if !chunk.is_empty() && chunk_width + probe_width > width {
                                push_span(
                                    &mut spans,
                                    x + cursor,
                                    std::mem::take(&mut chunk),
                                    chunk_width,
                                    size,
                                    weight,
                                    italic,
                                    link.clone(),
                                    dim,
                                    code,
                                );
                                flush_line(&mut lines, &mut spans, &mut cursor);
                            }
                            chunk.push(ch);
                            chunk_width =
                                self.text.measure_style(&chunk, size, weight, italic).width;
                        }
                        if !chunk.is_empty() {
                            push_span(
                                &mut spans,
                                x + cursor,
                                chunk,
                                chunk_width,
                                size,
                                weight,
                                italic,
                                link,
                                dim,
                                code,
                            );
                            cursor += chunk_width;
                        }
                        continue;
                    }
                    if cursor > 0.0 && space_before {
                        push_span(
                            &mut spans,
                            x + cursor - space_width,
                            " ".to_owned(),
                            space_width,
                            size,
                            base_weight,
                            false,
                            None,
                            dim,
                            false,
                        );
                    }
                    push_span(
                        &mut spans,
                        x + cursor,
                        text,
                        word_width,
                        size,
                        weight,
                        italic,
                        link,
                        dim,
                        code,
                    );
                    cursor += word_width;
                }
            }
        }
        if !spans.is_empty() {
            lines.push(LaidLine {
                top: 0.0,
                height: line_height,
                spans,
            });
        }
        // Puste linie na końcu bloku (np. po `<br>` na samym końcu) pomijamy.
        while lines.last().is_some_and(|line| line.spans.is_empty()) {
            lines.pop();
        }
        lines
    }

    /// Układa bloki, a potem przesuwa ich linie do środka dostępnej szerokości.
    fn centered(&mut self, children: &[Block], x: f64, width: f64, dim: bool) {
        let start = self.ops.len();
        self.blocks(children, x, width, dim);
        for op in &mut self.ops[start..] {
            if let Op::Line(line) = op {
                let mut min_x = f64::INFINITY;
                let mut max_x = f64::NEG_INFINITY;
                for span in &line.spans {
                    min_x = min_x.min(span.x);
                    max_x = max_x.max(span.x + span.width);
                }
                if min_x.is_finite() && max_x > min_x {
                    let shift = ((width - (max_x - min_x)) / 2.0).max(0.0);
                    for span in &mut line.spans {
                        span.x += shift;
                    }
                }
            }
        }
    }

    fn preformatted(&mut self, inlines: &[Inline], x: f64, width: f64, dim: bool) {
        let body = self.theme.typography.body;
        let lines = self.wrap_pre(
            inlines,
            x + 8.0,
            (width - 16.0).max(1.0),
            body.size,
            body.line_height,
            dim,
        );
        if lines.is_empty() {
            return;
        }
        let height = lines.iter().map(|line| line.height).sum::<f64>() + 8.0;
        let top = self.y;
        self.ops.push(Op::Rect {
            top,
            height,
            x,
            width,
            kind: RectKind::CodeBlock,
        });
        self.y += 4.0;
        for mut line in lines {
            line.top = self.y;
            self.y += line.height;
            self.ops.push(Op::Line(line));
        }
        self.y += 4.0;
    }

    /// Układa `<pre>` z zachowaniem wcięć i łamaniem tylko po przekroczeniu szerokości.
    fn wrap_pre(
        &self,
        inlines: &[Inline],
        x: f64,
        width: f64,
        size: f64,
        line_height: f64,
        dim: bool,
    ) -> Vec<LaidLine> {
        if width <= 0.0 {
            return Vec::new();
        }
        let mut lines: Vec<LaidLine> = Vec::new();
        let mut spans: Vec<LaidSpan> = Vec::new();
        let mut cursor = 0.0f64;
        let flush = |lines: &mut Vec<LaidLine>, spans: &mut Vec<LaidSpan>, cursor: &mut f64| {
            lines.push(LaidLine {
                top: 0.0,
                height: line_height,
                spans: std::mem::take(spans),
            });
            *cursor = 0.0;
        };
        for span in inlines {
            let span_weight = if span.bold { weight::BOLD } else { BODY_WEIGHT };
            let span_italic = span.italic;
            let mut rest = span.text.as_str();
            while !rest.is_empty() {
                let split_at = rest.find('\n').unwrap_or(rest.len());
                let piece = rest[..split_at].to_owned();
                let mut remaining = piece.as_str();
                while !remaining.is_empty() {
                    let available = (width - cursor).max(0.0);
                    let full = self
                        .text
                        .measure_style(remaining, size, span_weight, span_italic)
                        .width;
                    if full <= available {
                        push_span(
                            &mut spans,
                            x + cursor,
                            remaining.to_owned(),
                            full,
                            size,
                            span_weight,
                            span_italic,
                            span.link.clone(),
                            dim,
                            span.code,
                        );
                        cursor += full;
                        break;
                    }
                    let mut fit_len = 0usize;
                    let mut fit_width = 0.0f64;
                    for (offset, ch) in remaining.char_indices() {
                        let next = offset + ch.len_utf8();
                        let probe_width = self
                            .text
                            .measure_style(&remaining[..next], size, span_weight, span_italic)
                            .width;
                        if probe_width > available && fit_len > 0 {
                            break;
                        }
                        fit_len = next;
                        fit_width = probe_width;
                        if probe_width > available {
                            break;
                        }
                    }
                    if fit_len == 0 {
                        fit_len = remaining
                            .chars()
                            .next()
                            .map(char::len_utf8)
                            .unwrap_or(remaining.len());
                        fit_width = self
                            .text
                            .measure_style(&remaining[..fit_len], size, span_weight, span_italic)
                            .width;
                    }
                    push_span(
                        &mut spans,
                        x + cursor,
                        remaining[..fit_len].to_owned(),
                        fit_width,
                        size,
                        span_weight,
                        span_italic,
                        span.link.clone(),
                        dim,
                        span.code,
                    );
                    remaining = &remaining[fit_len..];
                    flush(&mut lines, &mut spans, &mut cursor);
                }
                if split_at < rest.len() {
                    flush(&mut lines, &mut spans, &mut cursor);
                    rest = &rest[split_at + 1..];
                } else {
                    break;
                }
            }
        }
        if !spans.is_empty() {
            lines.push(LaidLine {
                top: 0.0,
                height: line_height,
                spans,
            });
        }
        while lines.last().is_some_and(|line| line.spans.is_empty()) {
            lines.pop();
        }
        lines
    }

    fn push_lines(&mut self, mut lines: Vec<LaidLine>) {
        let style = self.theme.typography.body;
        let default_height = style.line_height;
        for line in &mut lines {
            line.top = self.y;
            self.y += if line.height > 0.0 {
                line.height
            } else {
                default_height
            };
        }
        for line in lines {
            self.ops.push(Op::Line(line));
        }
    }

    fn table(&mut self, table: &Table, x: f64, width: f64, dim: bool) {
        let columns = table
            .rows
            .iter()
            .map(|row| row.cells.len())
            .max()
            .unwrap_or(0);
        if columns == 0 {
            return;
        }
        let body = self.theme.typography.body;
        let mut natural = vec![24.0f64; columns];
        for row in &table.rows {
            for (index, cell) in row.cells.iter().enumerate() {
                let natural_width = self.inline_width(cell, body.size);
                if index < columns {
                    natural[index] = natural[index].max(natural_width.min(width * 0.55));
                }
            }
        }
        let available = (width - (columns.saturating_sub(1) as f64) * TABLE_BORDER).max(1.0);
        let total_weight: f64 = natural.iter().sum::<f64>().max(1.0);
        let widths: Vec<f64> = natural
            .iter()
            .map(|value| available * value / total_weight)
            .collect();
        let table_top = self.y;
        let mut row_top = self.y;

        for row in &table.rows {
            let mut laid_cells: Vec<(usize, Vec<LaidLine>)> = Vec::new();
            let mut row_height = body.line_height + 2.0 * CELL_PAD;
            for (index, cell) in row.cells.iter().enumerate() {
                if index >= columns {
                    break;
                }
                let cell_width = (widths[index] - 2.0 * CELL_PAD).max(1.0);
                let cell_weight = if row.header {
                    weight::BOLD
                } else {
                    BODY_WEIGHT
                };
                let lines = self.wrap(
                    cell,
                    x + column_offset(&widths, index) + CELL_PAD,
                    cell_width,
                    body.size,
                    cell_weight,
                    body.line_height,
                    dim,
                );
                let cell_height: f64 = lines.iter().map(|line| line.height).sum::<f64>();
                row_height = row_height.max(cell_height + 2.0 * CELL_PAD);
                laid_cells.push((index, lines));
            }
            if row.header && !table.presentation {
                self.ops.push(Op::Rect {
                    top: row_top,
                    height: row_height,
                    x,
                    width,
                    kind: RectKind::TableHeader,
                });
            }
            for (_, lines) in laid_cells {
                let mut line_top = row_top + CELL_PAD;
                for mut line in lines {
                    line.top = line_top;
                    line_top += line.height;
                    self.ops.push(Op::Line(line));
                }
            }
            if !table.presentation {
                // Poziomy separator na dole każdego wiersza (obramowanie).
                self.ops.push(Op::Rect {
                    top: row_top + row_height - TABLE_BORDER,
                    height: TABLE_BORDER,
                    x,
                    width,
                    kind: RectKind::TableBorder,
                });
            }
            row_top += row_height;
        }
        let table_height = row_top - table_top;
        if !table.presentation && table_height > 0.0 {
            self.ops.push(Op::Rect {
                top: table_top,
                height: TABLE_BORDER,
                x,
                width,
                kind: RectKind::TableBorder,
            });
            self.ops.push(Op::Rect {
                top: row_top - TABLE_BORDER,
                height: TABLE_BORDER,
                x,
                width,
                kind: RectKind::TableBorder,
            });
            for boundary in 1..columns {
                let boundary_x = x + column_offset(&widths, boundary) - TABLE_BORDER / 2.0;
                self.ops.push(Op::Rect {
                    top: table_top,
                    height: table_height,
                    x: boundary_x,
                    width: TABLE_BORDER,
                    kind: RectKind::TableBorder,
                });
            }
            self.ops.push(Op::Rect {
                top: table_top,
                height: table_height,
                x,
                width: TABLE_BORDER,
                kind: RectKind::TableBorder,
            });
            self.ops.push(Op::Rect {
                top: table_top,
                height: table_height,
                x: x + width - TABLE_BORDER,
                width: TABLE_BORDER,
                kind: RectKind::TableBorder,
            });
        }
        self.y = row_top;
    }

    fn image(&mut self, block: &ImageBlock, x: f64, width: f64) {
        let loaded = self.images.get(&block.src);
        let (mut display_w, mut display_h) = if let Some(image) = loaded {
            let iw = image.width.max(1) as f64;
            let ih = image.height.max(1) as f64;
            let desired = block
                .width
                .map(|value| value as f64)
                .unwrap_or(iw)
                .min(width)
                .max(1.0);
            (desired, desired * ih / iw)
        } else {
            let desired = block
                .width
                .map(|value| value as f64)
                .unwrap_or(140.0)
                .min(width)
                .max(40.0);
            let height = block
                .height
                .map(|value| value as f64)
                .unwrap_or((desired * 9.0 / 16.0).max(40.0));
            (desired, height)
        };
        const MAX_IMAGE_HEIGHT: f64 = 1200.0;
        if display_h > MAX_IMAGE_HEIGHT && display_h > 0.0 {
            let scale = MAX_IMAGE_HEIGHT / display_h;
            display_w *= scale;
            display_h = MAX_IMAGE_HEIGHT;
        }
        if display_w <= 0.0 || display_h <= 0.0 {
            return;
        }
        let image_x = x + ((width - display_w) / 2.0).max(0.0);
        self.ops.push(Op::Image {
            top: self.y,
            height: display_h,
            x: image_x,
            width: display_w,
            alt: block.alt.clone(),
            image: loaded.cloned(),
        });
        self.y += display_h;
    }

    fn inline_width(&self, spans: &[Inline], size: f64) -> f64 {
        let mut max = 0.0f64;
        let mut current = 0.0f64;
        for span in spans {
            let span_weight = if span.bold { weight::BOLD } else { BODY_WEIGHT };
            for (index, part) in span.text.split('\n').enumerate() {
                if index > 0 {
                    max = max.max(current);
                    current = 0.0;
                }
                current += self
                    .text
                    .measure_style(part, size, span_weight, span.italic)
                    .width;
            }
        }
        max.max(current) + 2.0 * CELL_PAD
    }
}

fn gap_for(block: &Block) -> f64 {
    match block {
        Block::ListItem { .. } => 2.0,
        Block::Table(_) | Block::Divider | Block::Image(_) => 10.0,
        Block::Heading { .. } => 10.0,
        _ => 8.0,
    }
}

fn column_offset(widths: &[f64], index: usize) -> f64 {
    widths
        .iter()
        .take(index)
        .map(|width| width + TABLE_BORDER)
        .sum()
}

fn tokenize(inlines: &[Inline], base_weight: u16) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut pending_space = false;
    for span in inlines {
        let span_weight = if span.bold { weight::BOLD } else { base_weight };
        let mut word = String::new();
        for ch in span.text.chars() {
            if ch == '\n' {
                if !word.is_empty() {
                    tokens.push(Token::Word {
                        text: std::mem::take(&mut word),
                        weight: span_weight,
                        italic: span.italic,
                        link: span.link.clone(),
                        space_before: pending_space,
                        code: span.code,
                    });
                }
                tokens.push(Token::Break);
                pending_space = false;
            } else if ch.is_whitespace() {
                if !word.is_empty() {
                    tokens.push(Token::Word {
                        text: std::mem::take(&mut word),
                        weight: span_weight,
                        italic: span.italic,
                        link: span.link.clone(),
                        space_before: pending_space,
                        code: span.code,
                    });
                }
                pending_space = true;
            } else {
                word.push(ch);
            }
        }
        if !word.is_empty() {
            tokens.push(Token::Word {
                text: word,
                weight: span_weight,
                italic: span.italic,
                link: span.link.clone(),
                space_before: pending_space,
                code: span.code,
            });
            pending_space = false;
        }
    }
    tokens
}

fn trim_trailing_space(spans: &mut Vec<LaidSpan>) {
    if let Some(last) = spans.last_mut() {
        if last.text.trim().is_empty() {
            spans.pop();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn push_span(
    spans: &mut Vec<LaidSpan>,
    x: f64,
    text: String,
    width: f64,
    size: f64,
    weight: u16,
    italic: bool,
    link: Option<String>,
    dim: bool,
    code: bool,
) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = spans.last_mut() {
        if last.link == link
            && last.weight == weight
            && last.italic == italic
            && last.code == code
            && (last.x + last.width - x).abs() < 0.01
        {
            last.text.push_str(&text);
            last.width += width;
            return;
        }
    }
    spans.push(LaidSpan {
        x,
        text,
        width,
        size,
        weight,
        italic,
        link,
        dim,
        code,
    });
}
