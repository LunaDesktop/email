//! Tolerancyjny parser HTML wiadomości do strukturalnego dokumentu.
//!
//! Celowo nie jest to pełny silnik przeglądarki: interesuje nas czytelna treść
//! maila — akapity, nagłówki, listy, tabele i linki. Ten sam dokument służy
//! potem do renderowania w podglądzie oraz do tekstowego fallbacku (snippet,
//! cytowanie w odpowiedziach).

/// Strukturalna treść wiadomości HTML.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RichDocument {
    pub blocks: Vec<Block>,
}

/// Blok treści wiadomości.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Paragraph(Vec<Inline>),
    Heading {
        level: u8,
        spans: Vec<Inline>,
    },
    ListItem {
        depth: usize,
        marker: String,
        spans: Vec<Inline>,
    },
    Quote(Vec<Block>),
    /// Bloki wyrównane do środka (`text-align: center`, `<center>`).
    Centered(Vec<Block>),
    /// Treść z zachowaniem białych znaków (`<pre>`, `white-space: pre`).
    Preformatted(Vec<Inline>),
    Table(Table),
    Image(ImageBlock),
    Divider,
}

/// Fragment tekstu z zachowaniem stylu i adresu linku.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inline {
    pub text: String,
    pub link: Option<String>,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
}

/// Tabela w treści maila.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Table {
    pub rows: Vec<TableRow>,
    /// Tabela używana wyłącznie do układu strony (bez obramowania).
    pub presentation: bool,
}

/// Wiersz tabeli.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TableRow {
    pub header: bool,
    pub cells: Vec<Vec<Inline>>,
}

/// Zdalny obraz osadzony w wiadomości.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImageBlock {
    pub src: String,
    pub alt: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

impl RichDocument {
    /// Tekstowa reprezentacja dokumentu (snippet, odpowiedzi, fallback UI).
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        flatten_blocks(&self.blocks, 0, &mut out);
        clean_text(&out)
    }

    /// Czy dokument nie zawiera żadnej widocznej treści.
    pub fn is_empty(&self) -> bool {
        self.to_text().trim().is_empty()
    }

    /// Unikalne adresy zdalnych obrazów w kolejności występowania.
    pub fn remote_images(&self) -> Vec<String> {
        let mut urls = Vec::new();
        collect_remote_images(&self.blocks, &mut urls);
        urls
    }
}

fn collect_remote_images(blocks: &[Block], urls: &mut Vec<String>) {
    for block in blocks {
        match block {
            Block::Image(image) => {
                if !urls.contains(&image.src) {
                    urls.push(image.src.clone());
                }
            }
            Block::Quote(children) => collect_remote_images(children, urls),
            _ => {}
        }
    }
}

// ——— parser HTML ———

const SKIP_TAGS: [&str; 8] = [
    "script", "style", "head", "title", "noscript", "template", "svg", "xml",
];

const VOID_TAGS: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

#[derive(Debug, Clone, Default)]
struct Node {
    tag: String,
    attrs: Vec<(String, String)>,
    children: Vec<Node>,
    text: Option<String>,
}

impl Node {
    fn element(tag: String, attrs: Vec<(String, String)>) -> Self {
        Self {
            tag,
            attrs,
            children: Vec::new(),
            text: None,
        }
    }

    fn is_text(&self) -> bool {
        self.text.is_some()
    }

    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn is_hidden(&self) -> bool {
        if self.attrs.iter().any(|(key, _)| key == "hidden") {
            return true;
        }
        let Some(style) = self.attr("style") else {
            return false;
        };
        let compact: String = style
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect::<String>()
            .to_ascii_lowercase();
        compact.contains("display:none")
            || compact.contains("visibility:hidden")
            || compact.contains("mso-hide:all")
    }
}

/// Parsuje HTML do strukturalnego dokumentu.
pub fn parse_html(html: &str) -> RichDocument {
    let source = strip_quoted_html(html);
    let root = parse_nodes(&source);
    let mut blocks = Vec::new();
    let mut ctx = WalkCtx::default();
    walk_children(&root.children, &mut blocks, &Style::default(), &mut ctx);
    RichDocument { blocks }
}

/// Zamienia HTML na czytelny tekst (zachowuje wiersze tabel i adresy linków).
pub fn html_to_text(html: &str) -> String {
    parse_html(html).to_text()
}

/// Czy tekst wygląda na dokument HTML (a nie zwykły tekst z `<`).
pub fn looks_like_html(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if lower.trim_start().starts_with("<!doctype html") {
        return true;
    }
    [
        "</p>", "</div>", "</body>", "</html>", "</table>", "</span>", "</a>", "<style", "<table",
        "<html", "<body",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// Usuwa prefiksy cytowania `> ` z linii, gdy wiadomość to zacytowany HTML.
///
/// Część klientów wkleja HTML odpowiedzi jako zwykły tekst z `> ` przed każdą
/// linią; bez tego parser widziałby setki zbłąkanych `>` w treści.
fn strip_quoted_html(html: &str) -> String {
    let quoted_lines = html
        .lines()
        .filter(|line| line.trim_start().starts_with('>'))
        .count();
    if quoted_lines < 3 {
        return html.to_owned();
    }
    let mut out = String::with_capacity(html.len());
    for line in html.lines() {
        let indent_len = line.len() - line.trim_start().len();
        let indent = &line[..indent_len];
        let mut rest = &line[indent_len..];
        let mut stripped = false;
        while let Some(after) = rest.strip_prefix('>') {
            stripped = true;
            rest = after.strip_prefix(' ').unwrap_or(after);
        }
        if !out.is_empty() {
            out.push('\n');
        }
        if stripped {
            out.push_str(indent);
        }
        out.push_str(rest);
    }
    out
}

fn parse_nodes(html: &str) -> Node {
    let mut root = Node {
        tag: "#root".to_owned(),
        ..Default::default()
    };
    let mut stack: Vec<Node> = vec![Node {
        tag: "#document".to_owned(),
        ..Default::default()
    }];
    let lower = html.to_ascii_lowercase();
    let mut index = 0usize;

    while index < html.len() {
        let Some(relative) = html[index..].find('<') else {
            push_text(stack.last_mut().unwrap(), &decode_entities(&html[index..]));
            break;
        };
        let tag_start = index + relative;
        if tag_start > index {
            push_text(
                stack.last_mut().unwrap(),
                &decode_entities(&html[index..tag_start]),
            );
        }
        let rest = &html[tag_start..];
        if rest.starts_with("<!--") {
            match rest.find("-->") {
                Some(end) => index = tag_start + end + 3,
                None => break,
            }
            continue;
        }
        let tag_end = find_tag_end(rest);
        let raw = &rest[..tag_end];
        if raw.starts_with("<!") || raw.starts_with("<?") {
            index = tag_start + tag_end;
            continue;
        }
        let Some((closing, name, attrs, self_closing)) = parse_tag(raw) else {
            // Samotny znak `<` w treści.
            push_text(stack.last_mut().unwrap(), "<");
            index = tag_start + 1;
            continue;
        };

        if !closing && SKIP_TAGS.contains(&name.as_str()) {
            let close = format!("</{name}");
            let search_start = tag_start + tag_end;
            match lower[search_start..].find(&close) {
                Some(offset) => {
                    let close_start = search_start + offset;
                    let close_end = lower[close_start..]
                        .find('>')
                        .map(|end| close_start + end + 1)
                        .unwrap_or(html.len());
                    index = close_end;
                }
                None => index = html.len(),
            }
            continue;
        }

        if closing {
            if let Some(position) = stack.iter().rposition(|node| node.tag == name) {
                if position > 0 {
                    while stack.len() > position {
                        let node = stack.pop().unwrap();
                        stack.last_mut().unwrap().children.push(node);
                    }
                }
            }
        } else if self_closing || VOID_TAGS.contains(&name.as_str()) {
            stack
                .last_mut()
                .unwrap()
                .children
                .push(Node::element(name, attrs));
        } else {
            stack.push(Node::element(name, attrs));
        }
        index = tag_start + tag_end;
    }

    while stack.len() > 1 {
        let node = stack.pop().unwrap();
        stack.last_mut().unwrap().children.push(node);
    }
    root.children = stack.pop().map(|node| node.children).unwrap_or_default();
    root
}

fn push_text(parent: &mut Node, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = parent.children.last_mut() {
        if let Some(existing) = last.text.as_mut() {
            existing.push_str(text);
            return;
        }
    }
    parent.children.push(Node {
        tag: String::new(),
        attrs: Vec::new(),
        children: Vec::new(),
        text: Some(text.to_owned()),
    });
}

fn find_tag_end(rest: &str) -> usize {
    let bytes = rest.as_bytes();
    let mut quote: Option<u8> = None;
    for (offset, &byte) in bytes.iter().enumerate().skip(1) {
        match quote {
            Some(expected) => {
                if byte == expected {
                    quote = None;
                }
            }
            None => match byte {
                b'"' | b'\'' => quote = Some(byte),
                b'>' => return offset + 1,
                _ => {}
            },
        }
    }
    rest.len()
}

fn parse_tag(raw: &str) -> Option<(bool, String, Vec<(String, String)>, bool)> {
    let bytes = raw.as_bytes();
    if bytes.first() != Some(&b'<') {
        return None;
    }
    let mut index = 1usize;
    let closing = bytes.get(index) == Some(&b'/');
    if closing {
        index += 1;
    }
    let self_closing = raw.trim_end_matches('>').trim_end().ends_with('/');
    let start = index;
    while index < bytes.len()
        && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b':' || bytes[index] == b'-')
    {
        index += 1;
    }
    if index == start {
        return None;
    }
    let name = raw[start..index].to_ascii_lowercase();
    let body_end = raw.len().saturating_sub(1).max(index);
    let attrs = parse_attrs(&raw[index..body_end]);
    Some((closing, name, attrs, self_closing))
}

fn parse_attrs(input: &str) -> Vec<(String, String)> {
    let bytes = input.as_bytes();
    let mut attrs = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        while index < bytes.len() && (bytes[index].is_ascii_whitespace() || bytes[index] == b'/') {
            index += 1;
        }
        if index >= bytes.len() {
            break;
        }
        let start = index;
        while index < bytes.len()
            && !bytes[index].is_ascii_whitespace()
            && !matches!(bytes[index], b'=' | b'/' | b'>')
        {
            index += 1;
        }
        if index == start {
            index += 1;
            continue;
        }
        let name = input[start..index].to_ascii_lowercase();
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        let mut value = String::new();
        if bytes.get(index) == Some(&b'=') {
            index += 1;
            while index < bytes.len() && bytes[index].is_ascii_whitespace() {
                index += 1;
            }
            if index < bytes.len() && matches!(bytes[index], b'"' | b'\'') {
                let quote = bytes[index];
                index += 1;
                let value_start = index;
                while index < bytes.len() && bytes[index] != quote {
                    index += 1;
                }
                value = decode_entities(&input[value_start..index]);
                if index < bytes.len() {
                    index += 1;
                }
            } else {
                let value_start = index;
                while index < bytes.len()
                    && !bytes[index].is_ascii_whitespace()
                    && bytes[index] != b'>'
                {
                    index += 1;
                }
                value = decode_entities(&input[value_start..index]);
            }
        }
        attrs.push((name, value));
    }
    attrs
}

// ——— budowa dokumentu ———

#[derive(Debug, Clone, Default)]
struct Style {
    bold: bool,
    italic: bool,
    code: bool,
    link: Option<String>,
}

#[derive(Debug, Default)]
struct WalkCtx {
    list_depth: usize,
}

fn walk_children(nodes: &[Node], blocks: &mut Vec<Block>, style: &Style, ctx: &mut WalkCtx) {
    let mut inline = Vec::new();
    walk_nodes(nodes, blocks, &mut inline, style, ctx);
    flush_inline(blocks, &mut inline);
}

fn walk_nodes(
    nodes: &[Node],
    blocks: &mut Vec<Block>,
    inline: &mut Vec<Inline>,
    style: &Style,
    ctx: &mut WalkCtx,
) {
    for node in nodes {
        if let Some(text) = &node.text {
            push_inline(inline, text, style);
            continue;
        }
        if node.is_hidden() {
            continue;
        }
        let node_style = apply_inline_style(style, node.attr("style"));
        let style = &node_style;
        match node.tag.as_str() {
            "br" => push_inline(inline, "\u{1}", &plain_break_style(style)),
            "hr" => {
                flush_inline(blocks, inline);
                blocks.push(Block::Divider);
            }
            "a" => {
                let href = cleaned_href(node.attr("href"));
                let link_style = Style {
                    link: href.clone(),
                    ..style.clone()
                };
                let before = inline_len(inline);
                walk_nodes(&node.children, blocks, inline, &link_style, ctx);
                if inline_len(inline) == before {
                    if let Some(href) = href {
                        push_inline(inline, &href, &link_style);
                    }
                }
            }
            "b" | "strong" => {
                let nested = Style {
                    bold: true,
                    ..style.clone()
                };
                walk_nodes(&node.children, blocks, inline, &nested, ctx);
            }
            "i" | "em" => {
                let nested = Style {
                    italic: true,
                    ..style.clone()
                };
                walk_nodes(&node.children, blocks, inline, &nested, ctx);
            }
            "code" | "kbd" | "samp" | "tt" => {
                let nested = Style {
                    code: true,
                    ..style.clone()
                };
                walk_nodes(&node.children, blocks, inline, &nested, ctx);
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                flush_inline(blocks, inline);
                let level = node.tag[1..].parse::<u8>().unwrap_or(3);
                let heading_style = Style {
                    bold: true,
                    ..style.clone()
                };
                let mut spans = Vec::new();
                walk_nodes(&node.children, blocks, &mut spans, &heading_style, ctx);
                normalize_inlines(&mut spans);
                if !spans.is_empty() {
                    let heading = Block::Heading { level, spans };
                    if is_centered(node) {
                        blocks.push(Block::Centered(vec![heading]));
                    } else {
                        blocks.push(heading);
                    }
                }
            }
            "ul" | "ol" => {
                flush_inline(blocks, inline);
                walk_list(node, node.tag == "ol", blocks, ctx);
            }
            "li" => {
                flush_inline(blocks, inline);
                let mut spans = Vec::new();
                let mut nested = Vec::new();
                collect_list_item(&node.children, &mut spans, &mut nested, style, ctx);
                normalize_inlines(&mut spans);
                if !spans.is_empty() {
                    blocks.push(Block::ListItem {
                        depth: 0,
                        marker: "•".to_owned(),
                        spans,
                    });
                }
                blocks.extend(nested);
            }
            "blockquote" => {
                flush_inline(blocks, inline);
                let mut nested = Vec::new();
                walk_children(&node.children, &mut nested, style, ctx);
                if !nested.is_empty() {
                    blocks.push(Block::Quote(nested));
                }
            }
            "table" => {
                flush_inline(blocks, inline);
                // Jednokomórkowe tabele to zwykle opakowanie układu — rozwijamy
                // je do bloków, żeby zachować obrazy i akapity wewnątrz.
                if let Some(children) = single_cell_children(node) {
                    walk_children(children, blocks, style, ctx);
                } else if let Some(table) = parse_table(node, ctx) {
                    if table.presentation {
                        // Wielowierszowa tabela layoutowa (newsletter): jej komórki
                        // to kolejne sekcje wiadomości — renderujemy je jak zwykłe
                        // bloki, zamiast spłaszczać listy i akapity do komórek.
                        walk_layout_table(node, blocks, style, ctx);
                    } else if !table.rows.is_empty() {
                        blocks.push(Block::Table(table));
                    }
                }
            }
            "pre" => {
                flush_inline(blocks, inline);
                let mut spans = Vec::new();
                collect_preformatted(&node.children, &mut spans, style, ctx);
                normalize_preformatted(&mut spans);
                if !spans.is_empty() {
                    blocks.push(Block::Preformatted(spans));
                }
            }
            "p" | "div" | "section" | "article" | "header" | "footer" | "main" | "aside"
            | "center" | "form" | "fieldset" => {
                flush_inline(blocks, inline);
                let mut nested = Vec::new();
                if preserves_whitespace(node) {
                    let mut spans = Vec::new();
                    collect_preformatted(&node.children, &mut spans, style, ctx);
                    normalize_preformatted(&mut spans);
                    if !spans.is_empty() {
                        nested.push(Block::Preformatted(spans));
                    }
                } else {
                    walk_children(&node.children, &mut nested, style, ctx);
                }
                if is_centered(node) && !nested.is_empty() {
                    blocks.push(Block::Centered(nested));
                } else {
                    blocks.extend(nested);
                }
            }
            "img" => {
                let alt = node.attr("alt").unwrap_or("").trim().to_owned();
                let width = parse_dimension(node.attr("width"));
                let height = parse_dimension(node.attr("height"));
                if let Some(src) = cleaned_image_src(node.attr("src")) {
                    // Pixele śledzące 1×1 pomijamy bez pytania użytkownika.
                    if !(width == Some(1) && height == Some(1)) {
                        flush_inline(blocks, inline);
                        blocks.push(Block::Image(ImageBlock {
                            src,
                            alt,
                            width,
                            height,
                        }));
                    }
                } else if !alt.is_empty() {
                    push_inline(inline, &format!("[{alt}]"), style);
                }
            }
            _ => walk_nodes(&node.children, blocks, inline, style, ctx),
        }
    }
}

fn plain_break_style(style: &Style) -> Style {
    Style {
        link: None,
        ..style.clone()
    }
}

/// Scala styl inline z atrybutu `style` (pogrubienie/pochylenie).
fn apply_inline_style(style: &Style, attr: Option<&str>) -> Style {
    let Some(attr) = attr else {
        return style.clone();
    };
    let mut next = style.clone();
    for declaration in attr.split(';') {
        let Some((property, value)) = declaration.split_once(':') else {
            continue;
        };
        let property = property.trim().to_ascii_lowercase();
        let value = value.trim().to_ascii_lowercase();
        match property.as_str() {
            "font-weight" => {
                if value == "bold"
                    || value == "bolder"
                    || value.parse::<u16>().is_ok_and(|weight| weight >= 600)
                {
                    next.bold = true;
                }
            }
            "font-style" => {
                if value == "italic" || value.starts_with("oblique") {
                    next.italic = true;
                }
            }
            _ => {}
        }
    }
    next
}

/// Czy element ma być wyśrodkowany (`<center>`, `align="center"`, CSS).
fn is_centered(node: &Node) -> bool {
    if node.tag == "center" {
        return true;
    }
    if node
        .attr("align")
        .is_some_and(|align| align.trim().eq_ignore_ascii_case("center"))
    {
        return true;
    }
    node.attr("style")
        .map(|style| {
            let compact: String = style
                .chars()
                .filter(|ch| !ch.is_whitespace())
                .collect::<String>()
                .to_ascii_lowercase();
            compact.contains("text-align:center")
        })
        .unwrap_or(false)
}

/// Czy element zachowuje białe znaki (`<pre>` albo `white-space: pre`).
fn preserves_whitespace(node: &Node) -> bool {
    if node.tag == "pre" {
        return true;
    }
    let Some(style) = node.attr("style") else {
        return false;
    };
    let compact: String = style
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect::<String>()
        .to_ascii_lowercase();
    compact.contains("white-space:pre")
}

/// Zbiera treść elementu preformatowanego bez normalizacji białych znaków.
fn collect_preformatted(nodes: &[Node], out: &mut Vec<Inline>, style: &Style, _ctx: &mut WalkCtx) {
    for node in nodes {
        if let Some(text) = &node.text {
            push_inline(out, text, style);
            continue;
        }
        if node.is_hidden() {
            continue;
        }
        let node_style = apply_inline_style(style, node.attr("style"));
        let style = &node_style;
        match node.tag.as_str() {
            "br" => push_inline(out, "\n", &plain_break_style(style)),
            "a" => {
                let href = cleaned_href(node.attr("href"));
                let link_style = Style {
                    link: href.clone(),
                    ..style.clone()
                };
                let before = inline_len(out);
                collect_preformatted(&node.children, out, &link_style, _ctx);
                if inline_len(out) == before {
                    if let Some(href) = href {
                        push_inline(out, &href, &link_style);
                    }
                }
            }
            "b" | "strong" => {
                let nested = Style {
                    bold: true,
                    ..style.clone()
                };
                collect_preformatted(&node.children, out, &nested, _ctx);
            }
            "i" | "em" => {
                let nested = Style {
                    italic: true,
                    ..style.clone()
                };
                collect_preformatted(&node.children, out, &nested, _ctx);
            }
            "code" | "kbd" | "samp" | "tt" => {
                let nested = Style {
                    code: true,
                    ..style.clone()
                };
                collect_preformatted(&node.children, out, &nested, _ctx);
            }
            "img" => {
                if let Some(alt) = node
                    .attr("alt")
                    .map(str::trim)
                    .filter(|alt| !alt.is_empty())
                {
                    push_inline(out, &format!("[{alt}]"), style);
                }
            }
            "p" | "div" | "section" | "article" | "li" | "tr" => {
                push_inline(out, "\n", &plain_break_style(style));
                collect_preformatted(&node.children, out, style, _ctx);
                push_inline(out, "\n", &plain_break_style(style));
            }
            "script" | "style" | "head" | "title" | "noscript" | "template" | "svg" | "hr" => {}
            _ => collect_preformatted(&node.children, out, style, _ctx),
        }
    }
}

/// Usuwa standardowy pierwszy znak nowej linii po `<pre>` i puste końce.
fn normalize_preformatted(spans: &mut Vec<Inline>) {
    if let Some(first) = spans.iter_mut().find(|span| !span.text.is_empty()) {
        if let Some(stripped) = first.text.strip_prefix("\r\n") {
            first.text = stripped.to_owned();
        } else if let Some(stripped) = first.text.strip_prefix('\n') {
            first.text = stripped.to_owned();
        }
    }
    spans.retain(|span| !span.text.is_empty());
    while spans.last().is_some_and(|span| span.text.ends_with('\n')) {
        if let Some(last) = spans.last_mut() {
            last.text
                .truncate(last.text.trim_end_matches(['\n', '\r']).len());
        }
        spans.retain(|span| !span.text.is_empty());
    }
}

fn inline_len(inline: &[Inline]) -> usize {
    inline
        .iter()
        .map(|span| span.text.trim().len())
        .sum::<usize>()
}

fn cleaned_href(href: Option<&str>) -> Option<String> {
    let href = href?.trim();
    if href.is_empty() {
        return None;
    }
    let lower = href.to_ascii_lowercase();
    if lower.starts_with("javascript:") || lower.starts_with("data:") {
        return None;
    }
    Some(href.to_owned())
}

/// Zwraca adres tylko dla zdalnych obrazów `http(s)` (także `//host/...`).
fn cleaned_image_src(src: Option<&str>) -> Option<String> {
    let src = src?.trim();
    if src.is_empty() {
        return None;
    }
    let lower = src.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        Some(src.to_owned())
    } else if let Some(rest) = src.strip_prefix("//") {
        Some(format!("https://{rest}"))
    } else {
        None
    }
}

fn parse_dimension(value: Option<&str>) -> Option<u32> {
    let value = value?.trim();
    let digits: String = value.chars().take_while(|ch| ch.is_ascii_digit()).collect();
    let parsed = digits.parse::<u32>().ok()?;
    (parsed > 0).then_some(parsed)
}

/// Rozwija tabelę layoutową na bloki (po kolei wiersze i komórki).
fn walk_layout_table(node: &Node, blocks: &mut Vec<Block>, style: &Style, ctx: &mut WalkCtx) {
    let mut rows = Vec::new();
    collect_row_nodes(node, &mut rows);
    for row in rows {
        for cell in &row.children {
            if cell.is_text() || cell.is_hidden() {
                continue;
            }
            if cell.tag != "td" && cell.tag != "th" {
                continue;
            }
            let base = if cell.tag == "th" {
                Style {
                    bold: true,
                    ..style.clone()
                }
            } else {
                style.clone()
            };
            let cell_style = apply_inline_style(&base, cell.attr("style"));
            let mut nested = Vec::new();
            if preserves_whitespace(cell) {
                let mut spans = Vec::new();
                collect_preformatted(&cell.children, &mut spans, &cell_style, ctx);
                normalize_preformatted(&mut spans);
                if !spans.is_empty() {
                    nested.push(Block::Preformatted(spans));
                }
            } else {
                walk_children(&cell.children, &mut nested, &cell_style, ctx);
            }
            if is_centered(cell) && !nested.is_empty() {
                blocks.push(Block::Centered(nested));
            } else {
                blocks.extend(nested);
            }
        }
    }
}

/// Czy styl CSS rysuje realne obramowanie (poza `border-collapse`/`border-radius`).
fn style_has_border(style: &str) -> bool {
    for declaration in style.split(';') {
        let Some((property, value)) = declaration.split_once(':') else {
            continue;
        };
        let property = property.trim().to_ascii_lowercase();
        if property == "border-radius"
            || property == "border-collapse"
            || property == "border-spacing"
        {
            continue;
        }
        if property != "border" && !property.starts_with("border-") {
            continue;
        }
        let value = value.trim().to_ascii_lowercase();
        if value.is_empty() || value == "none" || value == "0" || value == "0px" {
            continue;
        }
        return true;
    }
    false
}

/// Dzieci jedynej komórki w tabeli 1×1 (opakowanie układu).
fn single_cell_children(node: &Node) -> Option<&[Node]> {
    let mut rows = Vec::new();
    collect_row_nodes(node, &mut rows);
    if rows.len() != 1 {
        return None;
    }
    let cells: Vec<&Node> = rows[0]
        .children
        .iter()
        .filter(|child| !child.is_text() && !child.is_hidden())
        .filter(|child| child.tag == "td" || child.tag == "th")
        .collect();
    if cells.len() != 1 {
        return None;
    }
    Some(&cells[0].children)
}

fn collect_row_nodes<'a>(node: &'a Node, rows: &mut Vec<&'a Node>) {
    for child in &node.children {
        if child.is_text() || child.is_hidden() {
            continue;
        }
        match child.tag.as_str() {
            "tr" => rows.push(child),
            "tbody" | "thead" | "tfoot" => collect_row_nodes(child, rows),
            "table" => {}
            _ => collect_row_nodes(child, rows),
        }
    }
}

fn push_inline(out: &mut Vec<Inline>, text: &str, style: &Style) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut() {
        if last.link == style.link
            && last.bold == style.bold
            && last.italic == style.italic
            && last.code == style.code
        {
            last.text.push_str(text);
            return;
        }
    }
    out.push(Inline {
        text: text.to_owned(),
        link: style.link.clone(),
        bold: style.bold,
        italic: style.italic,
        code: style.code,
    });
}

fn flush_inline(blocks: &mut Vec<Block>, inline: &mut Vec<Inline>) {
    normalize_inlines(inline);
    if !inline.is_empty() {
        blocks.push(Block::Paragraph(std::mem::take(inline)));
    } else {
        inline.clear();
    }
}

/// Normalizuje białe znaki w spójnym akapicie i zamienia znacznik `<br>` na `\n`.
fn normalize_inlines(spans: &mut Vec<Inline>) {
    let mut out: Vec<Inline> = Vec::new();
    let mut pending_space = false;
    let mut at_start = true;
    for span in spans.drain(..) {
        let mut text = String::new();
        for ch in span.text.chars() {
            if ch == '\u{1}' {
                if !text.is_empty() {
                    push_normalized(&mut out, &span, std::mem::take(&mut text));
                }
                push_style_span(
                    &mut out,
                    Inline {
                        text: "\n".to_owned(),
                        link: None,
                        bold: span.bold,
                        italic: span.italic,
                        code: span.code,
                    },
                );
                pending_space = false;
                at_start = true;
            } else if ch.is_whitespace() {
                pending_space = true;
            } else {
                if pending_space && !at_start {
                    text.push(' ');
                }
                pending_space = false;
                at_start = false;
                text.push(ch);
            }
        }
        if !text.is_empty() {
            push_normalized(&mut out, &span, text);
        }
    }
    *spans = out;
}

fn push_normalized(out: &mut Vec<Inline>, style: &Inline, text: String) {
    push_style_span(
        out,
        Inline {
            text,
            link: style.link.clone(),
            bold: style.bold,
            italic: style.italic,
            code: style.code,
        },
    );
}

fn push_style_span(out: &mut Vec<Inline>, span: Inline) {
    if span.text.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut() {
        if last.link == span.link
            && last.bold == span.bold
            && last.italic == span.italic
            && last.code == span.code
        {
            last.text.push_str(&span.text);
            return;
        }
    }
    out.push(span);
}

fn walk_list(node: &Node, ordered: bool, blocks: &mut Vec<Block>, ctx: &mut WalkCtx) {
    let depth = ctx.list_depth;
    ctx.list_depth += 1;
    let mut number = 0usize;
    for child in &node.children {
        if child.is_text() {
            continue;
        }
        if child.is_hidden() {
            continue;
        }
        if child.tag == "li" {
            number += 1;
            let marker = if ordered {
                format!("{number}.")
            } else {
                "•".to_owned()
            };
            let mut spans = Vec::new();
            let mut nested = Vec::new();
            collect_list_item(
                &child.children,
                &mut spans,
                &mut nested,
                &Style::default(),
                ctx,
            );
            normalize_inlines(&mut spans);
            if !spans.is_empty() {
                blocks.push(Block::ListItem {
                    depth,
                    marker,
                    spans,
                });
            }
            blocks.extend(nested);
        } else if child.tag == "ul" || child.tag == "ol" {
            walk_list(child, child.tag == "ol", blocks, ctx);
        }
    }
    ctx.list_depth = depth;
}

fn collect_list_item(
    nodes: &[Node],
    spans: &mut Vec<Inline>,
    nested_blocks: &mut Vec<Block>,
    style: &Style,
    ctx: &mut WalkCtx,
) {
    for node in nodes {
        if let Some(text) = &node.text {
            push_inline(spans, text, style);
            continue;
        }
        if node.is_hidden() {
            continue;
        }
        let node_style = apply_inline_style(style, node.attr("style"));
        let style = &node_style;
        match node.tag.as_str() {
            "ul" | "ol" => walk_list(node, node.tag == "ol", nested_blocks, ctx),
            "li" => collect_list_item(&node.children, spans, nested_blocks, style, ctx),
            "a" => {
                let href = cleaned_href(node.attr("href"));
                let link_style = Style {
                    link: href.clone(),
                    ..style.clone()
                };
                let before = inline_len(spans);
                collect_list_item(&node.children, spans, nested_blocks, &link_style, ctx);
                if inline_len(spans) == before {
                    if let Some(href) = href {
                        push_inline(spans, &href, &link_style);
                    }
                }
            }
            "b" | "strong" => collect_list_item(
                &node.children,
                spans,
                nested_blocks,
                &Style {
                    bold: true,
                    ..style.clone()
                },
                ctx,
            ),
            "i" | "em" => collect_list_item(
                &node.children,
                spans,
                nested_blocks,
                &Style {
                    italic: true,
                    ..style.clone()
                },
                ctx,
            ),
            "code" | "kbd" | "samp" | "tt" => collect_list_item(
                &node.children,
                spans,
                nested_blocks,
                &Style {
                    code: true,
                    ..style.clone()
                },
                ctx,
            ),
            "br" => push_inline(spans, "\u{1}", &plain_break_style(style)),
            "p" | "div" | "section" | "article" => {
                if !spans.is_empty() {
                    push_inline(spans, "\u{1}", &plain_break_style(style));
                }
                collect_list_item(&node.children, spans, nested_blocks, style, ctx);
            }
            "table" => {
                if let Some(table) = parse_table(node, ctx) {
                    for (index, row) in table.rows.into_iter().enumerate() {
                        if index > 0 {
                            push_inline(spans, "\u{1}", &plain_break_style(style));
                        }
                        for (cell_index, cell) in row.cells.into_iter().enumerate() {
                            if cell_index > 0 {
                                push_inline(spans, " | ", style);
                            }
                            spans.extend(cell);
                        }
                    }
                }
            }
            "img" => {
                if let Some(alt) = node
                    .attr("alt")
                    .map(str::trim)
                    .filter(|alt| !alt.is_empty())
                {
                    push_inline(spans, &format!("[{alt}]"), style);
                }
            }
            "script" | "style" | "head" | "title" | "noscript" | "template" | "svg" | "hr" => {}
            _ => collect_list_item(&node.children, spans, nested_blocks, style, ctx),
        }
    }
}

fn parse_table(node: &Node, ctx: &mut WalkCtx) -> Option<Table> {
    let mut rows = Vec::new();
    collect_table_rows(node, &mut rows, ctx);
    if rows.is_empty() {
        return None;
    }
    let has_header = rows.iter().any(|row| row.header);
    let border_attr = node.attr("border").map(str::trim).unwrap_or("");
    let explicit_border = border_attr
        .parse::<f32>()
        .map(|value| value > 0.0)
        .unwrap_or_else(|_| border_attr.eq_ignore_ascii_case("yes"));
    let style_border = node.attr("style").map(style_has_border).unwrap_or(false);
    // Nagłówki lub jawne obramowanie = tabela danych. Reszta to układ strony
    // (newslettery, stopki) — renderowany bez siatki, jak w przeglądarce.
    let presentation = !(has_header || explicit_border || style_border);
    Some(Table { rows, presentation })
}

fn collect_table_rows(node: &Node, rows: &mut Vec<TableRow>, ctx: &mut WalkCtx) {
    for child in &node.children {
        if child.is_text() || child.is_hidden() {
            continue;
        }
        match child.tag.as_str() {
            "tr" => rows.push(parse_row(child, ctx)),
            "tbody" | "thead" | "tfoot" => collect_table_rows(child, rows, ctx),
            "table" => {}
            _ => collect_table_rows(child, rows, ctx),
        }
    }
}

fn parse_row(node: &Node, ctx: &mut WalkCtx) -> TableRow {
    let mut cells = Vec::new();
    let mut headers = Vec::new();
    for child in &node.children {
        if child.is_text() || child.is_hidden() {
            continue;
        }
        if child.tag == "td" || child.tag == "th" {
            let header = child.tag == "th";
            let style = Style {
                bold: header,
                ..Style::default()
            };
            let mut spans = Vec::new();
            let mut ignored = Vec::new();
            collect_list_item(&child.children, &mut spans, &mut ignored, &style, ctx);
            normalize_inlines(&mut spans);
            cells.push(spans);
            headers.push(header);
        }
    }
    TableRow {
        header: headers.iter().any(|header| *header),
        cells,
    }
}

// ——— tekstowa reprezentacja ———

fn flatten_blocks(blocks: &[Block], quote_depth: usize, out: &mut String) {
    for block in blocks {
        match block {
            Block::Paragraph(spans) => {
                let text = inline_text(spans);
                if !text.is_empty() {
                    push_lines(out, &text, quote_depth, None);
                }
            }
            Block::Heading { spans, .. } => {
                let text = inline_text(spans);
                if !text.is_empty() {
                    push_lines(out, &text, quote_depth, None);
                }
            }
            Block::ListItem {
                depth,
                marker,
                spans,
            } => {
                let text = inline_text(spans);
                let prefix = format!("{}{} ", "  ".repeat(*depth), marker);
                push_lines(out, &format!("{prefix}{text}"), quote_depth, None);
            }
            Block::Quote(children) => {
                flatten_blocks(children, quote_depth + 1, out);
            }
            Block::Centered(children) => {
                flatten_blocks(children, quote_depth, out);
            }
            Block::Preformatted(spans) => {
                let text = inline_text(spans);
                if !text.trim().is_empty() {
                    push_preformatted(out, &text, quote_depth);
                }
            }
            Block::Table(table) => {
                for row in &table.rows {
                    let cells: Vec<String> =
                        row.cells.iter().map(|cell| inline_text(cell)).collect();
                    let line = cells.join(" | ");
                    if !line.trim().is_empty() {
                        push_lines(out, &line, quote_depth, None);
                    }
                }
            }
            Block::Image(image) => {
                let label = if image.alt.trim().is_empty() {
                    "[image]"
                } else {
                    image.alt.trim()
                };
                push_lines(out, label, quote_depth, None);
            }
            Block::Divider => {
                push_lines(out, "────────────", quote_depth, None);
            }
        }
    }
}

fn inline_text(spans: &[Inline]) -> String {
    let mut out = String::new();
    let mut active_link: Option<String> = None;
    let mut link_label = String::new();
    let flush_link = |out: &mut String, active: &mut Option<String>, label: &mut String| {
        if let Some(url) = active.take() {
            let trimmed = label.trim();
            if !trimmed.is_empty() && !trimmed.contains(&url) {
                out.push_str(" (");
                out.push_str(&url);
                out.push(')');
            }
            label.clear();
        }
    };
    for span in spans {
        if span.link != active_link {
            flush_link(&mut out, &mut active_link, &mut link_label);
            active_link = span.link.clone();
        }
        out.push_str(&span.text);
        if active_link.is_some() {
            link_label.push_str(&span.text);
        }
    }
    flush_link(&mut out, &mut active_link, &mut link_label);
    out
}

fn push_lines(out: &mut String, text: &str, quote_depth: usize, extra: Option<&str>) {
    for line in text.split('\n') {
        if !out.is_empty() {
            out.push('\n');
        }
        for _ in 0..quote_depth {
            out.push_str("> ");
        }
        if let Some(extra) = extra {
            out.push_str(extra);
        }
        out.push_str(line.trim_end());
    }
    out.push('\n');
}

/// Linie preformatowane: zachowuje wcięcia (tylko usuwa końcowe CR).
fn push_preformatted(out: &mut String, text: &str, quote_depth: usize) {
    for line in text.split('\n') {
        if !out.is_empty() {
            out.push('\n');
        }
        for _ in 0..quote_depth {
            out.push_str("> ");
        }
        out.push_str(line.trim_end_matches('\r'));
    }
    out.push('\n');
}

fn clean_text(text: &str) -> String {
    let mut cleaned = String::with_capacity(text.len());
    let mut blank_run = 0;
    for line in text.lines() {
        let line = line.trim_end();
        if line.trim().is_empty() {
            blank_run += 1;
            if blank_run > 2 {
                continue;
            }
        } else {
            blank_run = 0;
        }
        if line.trim().is_empty() {
            cleaned.push('\n');
        } else {
            let indent_len = line.len() - line.trim_start().len();
            let indent = &line[..indent_len];
            let compact = line.split_whitespace().collect::<Vec<_>>().join(" ");
            cleaned.push_str(indent);
            cleaned.push_str(&compact);
            cleaned.push('\n');
        }
    }
    cleaned.trim().to_owned()
}

// ——— encje HTML ———

/// Zamienia encję HTML na tekst; zwraca też liczbę zużytych bajtów.
pub(crate) fn decode_entity(input: &str) -> Option<(String, usize)> {
    let rest = input.strip_prefix('&')?;
    let end = rest.find(';')?;
    if end == 0 || end > 32 {
        return None;
    }
    let name = &rest[..end];
    let consumed = end + 2;
    if let Some(number) = name.strip_prefix('#') {
        let code = if let Some(hex) = number.strip_prefix(['x', 'X']) {
            u32::from_str_radix(hex, 16).ok()?
        } else {
            number.parse::<u32>().ok()?
        };
        let ch = char::from_u32(code)?;
        let replacement = if matches!(ch, '\u{200b}'..='\u{200d}' | '\u{feff}') {
            String::new()
        } else {
            ch.to_string()
        };
        return Some((replacement, consumed));
    }
    let replacement = match name.to_ascii_lowercase().as_str() {
        "nbsp" | "ensp" | "emsp" | "thinsp" => " ",
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        "copy" => "©",
        "reg" => "®",
        "trade" => "™",
        "hellip" => "…",
        "ndash" => "–",
        "mdash" => "—",
        "lsquo" => "‘",
        "rsquo" => "’",
        "ldquo" => "“",
        "rdquo" => "”",
        "laquo" => "«",
        "raquo" => "»",
        "bull" => "•",
        "middot" => "·",
        "times" => "×",
        "divide" => "÷",
        "euro" => "€",
        "pound" => "£",
        "deg" => "°",
        "plusmn" => "±",
        "frac12" => "½",
        "shy" | "zwnj" | "zwj" => "",
        _ => return None,
    };
    Some((replacement.to_owned(), consumed))
}

pub(crate) fn decode_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut index = 0;
    while index < input.len() {
        let rest = &input[index..];
        if rest.starts_with('&') {
            if let Some((replacement, len)) = decode_entity(rest) {
                out.push_str(&replacement);
                index += len;
                continue;
            }
        }
        let Some(ch) = rest.chars().next() else {
            break;
        };
        out.push(ch);
        index += ch.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(spans: &[Inline]) -> String {
        spans.iter().map(|span| span.text.as_str()).collect()
    }

    #[test]
    fn parses_heading_links_and_table_cells() {
        let document = parse_html(
            "<h1>Tytuł</h1><p>Zobacz <a href=\"https://example.org\">stronę</a> i <b>ważne</b>.</p>\
             <table><tr><th>Usługa</th><th>Cena</th></tr>\
             <tr><td>Hosting</td><td><a href=\"https://example.org/cennik\">10 zł</a></td></tr></table>",
        );
        assert!(matches!(
            document.blocks.first(),
            Some(Block::Heading { level: 1, .. })
        ));
        let link = document.blocks.iter().find_map(|block| match block {
            Block::Paragraph(spans) => spans
                .iter()
                .find(|span| span.link.as_deref() == Some("https://example.org")),
            _ => None,
        });
        assert!(link.is_some(), "{:?}", document.blocks);
        assert_eq!(link.unwrap().text.trim(), "stronę");
        let table = document
            .blocks
            .iter()
            .find_map(|block| match block {
                Block::Table(table) => Some(table),
                _ => None,
            })
            .expect("tabela");
        assert_eq!(table.rows.len(), 2);
        assert!(table.rows[0].header);
        assert_eq!(plain(&table.rows[0].cells[0]).trim(), "Usługa");
        assert!(table.rows[1].cells[1]
            .iter()
            .any(|span| span.link.as_deref() == Some("https://example.org/cennik")));
    }

    #[test]
    fn hidden_preheader_and_style_are_skipped() {
        let text = html_to_text(
            "<style>p { color: red; }</style>\
             <div style=\"display: none\">ukryty podgląd</div>\
             <p>Widoczna treść</p>",
        );
        assert!(!text.contains("color"), "{text}");
        assert!(!text.contains("ukryty"), "{text}");
        assert_eq!(text, "Widoczna treść");
    }

    #[test]
    fn remote_images_are_collected_and_local_sources_ignored() {
        let document = parse_html(
            "<table><tr><td><img src=\"https://example.org/a.png\" alt=\"Logo\" width=\"120\"></td></tr></table>\
             <p><img src=\"//cdn.example.org/b.jpg\" width=\"80\" height=\"40\"></p>\
             <img src=\"cid:inline\" alt=\"inline\">\
             <img src=\"https://example.org/pixel.gif\" width=\"1\" height=\"1\">",
        );
        assert_eq!(
            document.remote_images(),
            vec![
                "https://example.org/a.png".to_owned(),
                "https://cdn.example.org/b.jpg".to_owned(),
            ]
        );
        let text = document.to_text();
        assert!(text.contains("Logo"), "{text}");
        assert!(text.contains("[inline]"), "{text}");
        assert!(!text.contains("pixel"), "{text}");
        assert!(document.blocks.iter().any(|block| matches!(
            block,
            Block::Image(image) if image.width == Some(120) && image.alt == "Logo"
        )));
    }

    #[test]
    fn presentation_single_cell_table_is_unwrapped() {
        let document = parse_html(
            "<table role=\"presentation\"><tr><td><p>Treść w komórce</p></td></tr></table>",
        );
        assert!(matches!(document.blocks.as_slice(), [Block::Paragraph(_)]));
        assert_eq!(document.to_text(), "Treść w komórce");
    }

    #[test]
    fn preformatted_text_and_inline_styles_are_preserved() {
        let document = parse_html(
            "<p><span style=\"font-weight:700\">Pogrubione</span> i \
             <span style=\"font-style: italic\">pochylone</span></p>\
             <pre>  linia 1\n    linia 2</pre>",
        );
        let bold = document.blocks.iter().any(|block| match block {
            Block::Paragraph(spans) => spans
                .iter()
                .any(|span| span.bold && span.text.contains("Pogrubione")),
            _ => false,
        });
        assert!(bold, "{:?}", document.blocks);
        let italic = document.blocks.iter().any(|block| match block {
            Block::Paragraph(spans) => spans
                .iter()
                .any(|span| span.italic && span.text.contains("pochylone")),
            _ => false,
        });
        assert!(italic, "{:?}", document.blocks);
        let pre = document
            .blocks
            .iter()
            .find_map(|block| match block {
                Block::Preformatted(spans) => Some(
                    spans
                        .iter()
                        .map(|span| span.text.as_str())
                        .collect::<String>(),
                ),
                _ => None,
            })
            .expect("blok pre");
        assert!(pre.contains("  linia 1"), "{pre:?}");
        assert!(pre.contains("    linia 2"), "{pre:?}");
    }

    #[test]
    fn tables_without_borders_or_headers_are_presentation() {
        let document = parse_html(
            "<table><tr><td>A</td><td>B</td></tr></table>\
             <table border=\"1\"><tr><td>C</td><td>D</td></tr></table>\
             <table><tr><th>H</th></tr><tr><td>E</td></tr></table>",
        );
        let tables: Vec<&Table> = document
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::Table(table) => Some(table),
                _ => None,
            })
            .collect();
        // Tabela bez obramowania i nagłówków jest układem — rozwijana na bloki.
        assert_eq!(tables.len(), 2);
        assert!(!tables[0].presentation);
        assert!(!tables[1].presentation);
        let text = document.to_text();
        assert!(text.contains("A"), "{text}");
        assert!(text.contains("B"), "{text}");
    }

    #[test]
    fn newsletter_layout_tables_keep_lists_and_data_tables() {
        let document = parse_html(
            "<table role=\"presentation\" width=\"100%\" border=\"0\" cellspacing=\"0\">\
             <tr><td>\
             <table role=\"presentation\" width=\"600\" border=\"0\" cellspacing=\"0\" style=\"border-radius: 8px;\">\
             <tr><td><h1>Test</h1></td></tr>\
             <tr><td><p>Cześć,</p><ul><li>Pierwszy</li><li>Drugi</li></ul>\
             <table role=\"presentation\" style=\"border: 1px solid #ddd;\">\
             <tr><th>A</th><th>B</th></tr><tr><td>1</td><td>2</td></tr></table>\
             </td></tr></table></td></tr></table>",
        );
        let text = document.to_text();
        assert!(text.contains("Test"), "{text}");
        assert!(text.contains("• Pierwszy"), "{text}");
        assert!(text.contains("• Drugi"), "{text}");
        assert!(text.contains("A | B"), "{text}");
        assert!(text.contains("1 | 2"), "{text}");
        assert!(!text.contains('<'), "{text}");
        assert!(document
            .blocks
            .iter()
            .any(|block| matches!(block, Block::Table(table) if !table.presentation)));
        assert!(!document
            .blocks
            .iter()
            .any(|block| matches!(block, Block::Table(table) if table.presentation)));
    }

    #[test]
    fn quoted_html_source_is_unwrapped_before_parsing() {
        let document = parse_html(
            "Dnia 10.12.2026, 19:36, Patryk Szkudlarek napisał(a):\n\
             > <!DOCTYPE html>\n\
             > <html><body><p>Cześć</p>\n\
             > <ul><li>Punkt</li></ul></body></html>",
        );
        let text = document.to_text();
        assert!(text.contains("Cześć"), "{text}");
        assert!(text.contains("• Punkt"), "{text}");
        assert!(!text.contains("<!DOCTYPE"), "{text}");
    }

    #[test]
    fn centered_blocks_are_recognized() {
        let document = parse_html("<div style=\"text-align: center\"><p>Środek</p></div>");
        assert!(
            document.blocks.iter().any(|block| matches!(
                block,
                Block::Centered(children)
                    if matches!(children.as_slice(), [Block::Paragraph(_)])
            )),
            "{:?}",
            document.blocks
        );
        assert_eq!(document.to_text(), "Środek");
    }
}
