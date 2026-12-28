//! Draws the Markdown that assistants write in their replies. Anything it does
//! not recognize stays visible as written. Replies are untrusted, so parsing
//! takes linear time and only `http://` and `https://` links are clickable,
//! always showing their real destination URL.
use crate::theme::*;
use eframe::egui::{text::LayoutJob, *};
use std::ops::Range;

const CODE: Color32 = rgb(0xa7cde7);
const LINK: Color32 = rgb(0x6da8e8);
/// Table columns line up until a cell is longer than this.
const MAX_COLUMN: usize = 40;

#[derive(Debug, PartialEq)]
enum Block<'a> {
    Blank,
    Rule,
    Heading(usize, &'a str),
    Item { indent: usize, marker: &'a str, text: &'a str },
    Quote(String),
    Code { indent: usize, text: String },
    Table(Vec<Vec<&'a str>>),
    Text { indent: usize, text: String },
}

/// Columns of leading space.
fn indent_of(line: &str) -> usize {
    line.chars().take_while(|c| c.is_whitespace()).map(|c| if c == '\t' { 4 } else { 1 }).sum()
}

/// The fence that opens a code block, such as three backticks.
fn fence(line: &str) -> Option<&str> {
    let line = line.trim_start();
    let mark = line.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let (fence, info) = line.split_at(line.len() - line.trim_start_matches(mark).len());
    (fence.len() >= 3 && !info.contains('`')).then_some(fence)
}

fn is_rule(line: &str) -> bool {
    let mut marks = line.chars().filter(|c| !c.is_whitespace());
    let Some(first) = marks.next().filter(|c| matches!(c, '-' | '*' | '_')) else { return false };
    let mut count = 1;
    marks.all(|c| {
        count += 1;
        c == first
    }) && count >= 3
}

fn heading(line: &str) -> Option<(usize, &str)> {
    let text = line.trim_start_matches('#');
    let level = line.len() - text.len();
    ((1..=6).contains(&level) && text.starts_with(' ')).then(|| (level, text.trim()))
}

/// Splits a list item into its marker and text.
fn item(line: &str) -> Option<(&str, &str)> {
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let length = match line.as_bytes().get(digits)? {
        b'-' | b'*' | b'+' if digits == 0 => 1,
        b'.' | b')' if (1..=9).contains(&digits) => digits + 1,
        _ => return None,
    };
    let (marker, text) = line.split_at(length);
    text.starts_with([' ', '\t']).then(|| (if digits == 0 { "•" } else { marker }, text.trim()))
}

fn is_table_divider(line: &str) -> bool {
    line.contains('|') && line.contains('-') && line.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'))
}

fn cells(line: &str) -> Vec<&str> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let (mut cells, mut start, mut code, mut escaped) = (vec![], 0, false, false);
    for (i, c) in line.char_indices() {
        match c {
            '`' => code = !code,
            '|' if !code && !escaped => {
                cells.push(line[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
        escaped = c == '\\';
    }
    if !line[start..].trim().is_empty() {
        cells.push(line[start..].trim());
    }
    cells
}

fn blocks(source: &str) -> Vec<Block<'_>> {
    let mut blocks = vec![];
    let mut lines = source.lines().peekable();
    // Indented text belongs to the list item above it.
    let mut in_list = false;
    while let Some(line) = lines.next() {
        let text = line.trim();
        if text.is_empty() {
            blocks.push(Block::Blank);
            continue;
        }
        let columns = indent_of(line);
        in_list &= columns > 0;
        let indent = if in_list { columns } else { 0 };
        if let Some(open) = fence(line) {
            let mut code = vec![];
            for line in lines.by_ref() {
                let end = line.trim();
                if end.starts_with(open) && end.trim_start_matches(&open[..1]).is_empty() {
                    break;
                }
                // Drop only the space that the fence itself has.
                let extra = line.char_indices().find(|(i, c)| *i >= columns || !c.is_whitespace());
                code.push(&line[extra.map_or(line.len(), |(i, _)| i)..]);
            }
            blocks.push(Block::Code { indent, text: code.join("\n") });
        } else if is_rule(text) {
            blocks.push(Block::Rule);
        } else if let Some((level, text)) = heading(text) {
            blocks.push(Block::Heading(level, text));
        } else if let Some((marker, text)) = item(text) {
            in_list = true;
            blocks.push(Block::Item { indent: columns, marker, text });
        } else if let Some(quote) = text.strip_prefix('>') {
            let quote = quote.strip_prefix(' ').unwrap_or(quote);
            if let Some(Block::Quote(before)) = blocks.last_mut() {
                before.push('\n');
                before.push_str(quote);
            } else {
                blocks.push(Block::Quote(quote.into()));
            }
        } else if text.contains('|') && lines.next_if(|next| is_table_divider(next)).is_some() {
            let mut rows = vec![cells(text)];
            while let Some(row) = lines.next_if(|next| next.contains('|')) {
                rows.push(cells(row));
            }
            blocks.push(Block::Table(rows));
        } else {
            let text = if in_list { text } else { line.trim_end() };
            match blocks.last_mut() {
                Some(Block::Text { indent: same, text: before }) if *same == indent => {
                    before.push('\n');
                    before.push_str(text);
                }
                _ => blocks.push(Block::Text { indent, text: text.into() }),
            }
        }
    }
    blocks
}

const ITALIC: usize = 0;
const BOLD: usize = 1;
const STRIKE: usize = 2;

enum Token<'a> {
    Text(&'a str),
    Code(&'a str),
    LinkStart(&'a str),
    Url(&'a str),
    BareUrl(&'a str),
    /// A run of `*` or `~~`. `change` starts (1) or ends (-1) each style, and
    /// `spare` is the end of the run that has no partner and stays visible.
    Mark {
        spare: &'a str,
        change: [i8; 3],
    },
}

/// Finds a run of exactly `length` backticks.
fn closing_ticks(text: &str, length: usize) -> Option<usize> {
    let mut at = 0;
    while let Some(i) = text[at..].find('`') {
        let start = at + i;
        let run = text[start..].bytes().take_while(|b| *b == b'`').count();
        if run == length {
            return Some(start);
        }
        at = start + run;
    }
    None
}

fn is_url_unsafe(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn valid_web_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")) else {
        return false;
    };
    let Some(first) = rest.chars().next() else {
        return false;
    };
    !matches!(first, '/' | '?' | '#') && !url.chars().any(is_url_unsafe)
}

/// The places of `]` and `)` in a web link that starts with `[`.
fn link(text: &str) -> Option<(usize, usize)> {
    let middle = 1 + text[1..].find(['[', ']', '\n'])?;
    let address = text[middle..].strip_prefix("](")?;
    let end = address.find(|c: char| matches!(c, '(' | ')') || c.is_whitespace() || is_url_unsafe(c))?;
    (valid_web_url(&address[..end]) && address[end..].starts_with(')')).then_some((middle, middle + 2 + end))
}

/// Length of a bare `http://` or `https://` URL at the start of `text`,
/// trimming trailing sentence punctuation and unbalanced closing brackets.
fn bare_url(text: &str) -> Option<usize> {
    let scheme = if text.starts_with("https://") {
        "https://"
    } else if text.starts_with("http://") {
        "http://"
    } else {
        return None;
    };
    let first = text[scheme.len()..].chars().next()?;
    if first.is_whitespace()
        || is_url_unsafe(first)
        || matches!(first, '/' | '?' | '#' | '<' | '>' | '"' | '\'' | '`' | '[' | ']')
    {
        return None;
    }
    let mut end = text.len();
    let (mut open_paren, mut close_paren, mut open_brace, mut close_brace) = (0usize, 0usize, 0usize, 0usize);
    for (i, c) in text[scheme.len()..].char_indices() {
        if is_url_unsafe(c) {
            return None;
        }
        if c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | '`' | '[' | ']') {
            end = scheme.len() + i;
            break;
        }
        match c {
            '(' => open_paren += 1,
            ')' => close_paren += 1,
            '{' => open_brace += 1,
            '}' => close_brace += 1,
            _ => {}
        }
    }
    while end > scheme.len() {
        let last = text[..end].chars().next_back()?;
        let trim = match last {
            '.' | ',' | ';' | ':' | '!' | '?' => true,
            ')' if close_paren > open_paren => {
                close_paren -= 1;
                true
            }
            '}' if close_brace > open_brace => {
                close_brace -= 1;
                true
            }
            _ => false,
        };
        if !trim {
            break;
        }
        end -= last.len_utf8();
    }
    valid_web_url(&text[..end]).then_some(end)
}

/// Splits a plain-text span into `Text` and `BareUrl` tokens in linear time.
fn push_plain<'a>(tokens: &mut Vec<Token<'a>>, text: &'a str) {
    let mut at = 0;
    let mut plain = 0;
    while let Some(offset) = text[at..].find("http") {
        let start = at + offset;
        let boundary = text[..start].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
        if boundary && let Some(len) = bare_url(&text[start..]) {
            if plain < start {
                tokens.push(Token::Text(&text[plain..start]));
            }
            tokens.push(Token::BareUrl(&text[start..start + len]));
            at = start + len;
            plain = at;
        } else {
            at = start + 4;
        }
    }
    if plain < text.len() {
        tokens.push(Token::Text(&text[plain..]));
    }
}

/// Underscores stay as they are: in this app they are nearly always part of a
/// name, such as `__AVR__` or `_delay_ms`.
fn tokens(source: &str) -> Vec<Token<'_>> {
    let mut tokens = vec![];
    let mut open: [Vec<usize>; 3] = Default::default();
    // Lengths of backtick runs that have no partner in the rest of the text.
    let mut unpaired = [false; 4];
    let mut address = None;
    let (mut at, mut plain) = (0, 0);
    while let Some(i) = source[at..].find(['*', '~', '`', '[', ']', '\\']) {
        let start = at + i;
        let rest = &source[start..];
        let mark = rest.as_bytes()[0];
        // Only these marks work in runs. Counting others would take quadratic time.
        let run = match mark {
            b'*' | b'~' | b'`' => rest.bytes().take_while(|b| *b == mark).count(),
            _ => 1,
        };
        at = start + 1;
        let (token, end) = match mark {
            b'\\' if rest[1..].starts_with(['*', '_', '`', '#', '[', ']', '~', '|']) => {
                // The next character is plain text.
                at = start + 2;
                (Token::Text(&rest[1..2]), at)
            }
            b'`' => {
                at = start + run;
                if run > 3 || unpaired[run] {
                    continue;
                }
                let Some(length) = closing_ticks(&source[at..], run) else {
                    unpaired[run] = true;
                    continue;
                };
                let code = &source[at..at + length];
                let inner = code.strip_prefix(' ').and_then(|c| c.strip_suffix(' '));
                (Token::Code(inner.filter(|c| !c.trim().is_empty()).unwrap_or(code)), at + length + run)
            }
            b'[' => {
                let Some((middle, end)) = link(rest) else { continue };
                if plain < start {
                    push_plain(&mut tokens, &source[plain..start]);
                    plain = start;
                }
                let url = &rest[middle + 2..end];
                address = Some((start + middle, start + end, tokens.len(), url));
                (Token::Text("["), at)
            }
            b']' => {
                let Some((_, end, marker, url)) = address.filter(|(middle, _, _, _)| *middle == start) else {
                    continue;
                };
                address = None;
                tokens[marker] = Token::LinkStart(url);
                (Token::Url(&source[at + 1..end]), end + 1)
            }
            b'*' | b'~' => {
                at = start + run;
                let kinds: &[usize] = match (mark, run) {
                    (b'*', 1) => &[ITALIC],
                    (b'*', 2) => &[BOLD],
                    (b'*', 3) => &[BOLD, ITALIC],
                    (b'~', 2) => &[STRIKE],
                    _ => continue,
                };
                let before = source[..start].chars().next_back();
                let after = source[at..].chars().next();
                // One star between words is a multiplication or a pointer.
                let apart = |c: Option<char>| run > 1 || !c.is_some_and(char::is_alphanumeric);
                let opens = after.is_some_and(|c| !c.is_whitespace()) && apart(before);
                let closes = before.is_some_and(|c| !c.is_whitespace()) && apart(after);
                let (mut change, mut paired) = ([0; 3], 0);
                for &kind in kinds {
                    if closes && let Some(partner) = open[kind].pop() {
                        change[kind] = -1;
                        let size = if kind == ITALIC { 1 } else { 2 };
                        paired += size;
                        if let Token::Mark { spare, change } = &mut tokens[partner] {
                            change[kind] = 1;
                            *spare = &spare[size..];
                        }
                    }
                }
                if opens && paired == 0 {
                    // Push plain text first so the recorded index stays exact.
                    if plain < start {
                        push_plain(&mut tokens, &source[plain..start]);
                        plain = start;
                    }
                    let index = tokens.len();
                    kinds.iter().for_each(|kind| open[*kind].push(index));
                }
                (Token::Mark { spare: &source[start + paired..at], change }, at)
            }
            _ => continue,
        };
        if plain < start {
            push_plain(&mut tokens, &source[plain..start]);
        }
        tokens.push(token);
        (at, plain) = (end, end);
    }
    push_plain(&mut tokens, &source[plain..]);
    tokens
}

type LinkSpan = (Range<usize>, String);

fn append_links(
    job: &mut LayoutJob,
    source: &str,
    size: f32,
    color: Color32,
    strong: bool,
    mut links: Option<&mut Vec<LinkSpan>>,
) {
    let mut depth = [0_i32; 3];
    let tokens = tokens(source);
    let mut previous = "";
    let mut chars = job.text.chars().count();
    let mut active_link: Option<(usize, &str)> = None;
    let push = |job: &mut LayoutJob, chars: &mut usize, text: &str, format: TextFormat| {
        job.append(text, 0., format);
        *chars += text.chars().count();
    };
    let clickable = links.is_some();
    for token in &tokens {
        if let Token::Mark { change, .. } = token {
            (0..3).for_each(|i| depth[i] += i32::from(change[i]));
        }
        let bold = strong || depth[BOLD] > 0;
        let mut format = TextFormat {
            font_id: if bold { FontId::new(size, bold_family()) } else { FontId::monospace(size) },
            color: if bold { Color32::WHITE } else { color },
            italics: depth[ITALIC] > 0,
            ..Default::default()
        };
        if depth[STRIKE] > 0 {
            format.strikethrough = Stroke::new(1_f32, format.color);
        }
        match token {
            Token::LinkStart(url) => {
                active_link = Some((chars, url));
                previous = "";
            }
            Token::Text(text) | Token::Mark { spare: text, .. } => {
                if clickable && active_link.is_some() && !text.is_empty() {
                    format.color = LINK;
                    format.underline = Stroke::new(1_f32, LINK);
                }
                push(job, &mut chars, text, format);
                previous = text;
            }
            Token::Code(text) => {
                format.color = CODE;
                format.background = rgb(0x27282c);
                push(job, &mut chars, text, format);
                previous = text;
            }
            Token::BareUrl(url) => {
                let start = chars;
                if clickable {
                    format.color = LINK;
                    format.underline = Stroke::new(1_f32, LINK);
                }
                push(job, &mut chars, url, format);
                if active_link.is_none()
                    && let Some(links) = links.as_deref_mut()
                {
                    links.push((start..chars, (*url).to_owned()));
                }
                previous = url;
            }
            Token::Url(url) => {
                if let Some((start, target)) = active_link.take()
                    && start < chars
                    && let Some(links) = links.as_deref_mut()
                {
                    links.push((start..chars, target.to_owned()));
                }
                if previous != *url {
                    let mut paren = format.clone();
                    paren.color = MUTED;
                    push(job, &mut chars, " (", paren.clone());
                    let start = chars;
                    if clickable {
                        format.color = LINK;
                        format.underline = Stroke::new(1_f32, LINK);
                    }
                    push(job, &mut chars, url, format);
                    if let Some(links) = links.as_deref_mut() {
                        links.push((start..chars, (*url).to_owned()));
                    }
                    push(job, &mut chars, ")", paren);
                }
            }
        }
    }
}

fn inline_with_links(source: &str, size: f32, color: Color32, strong: bool) -> (LayoutJob, Vec<LinkSpan>) {
    let mut job = LayoutJob::default();
    let mut links = Vec::new();
    append_links(&mut job, source, size, color, strong, Some(&mut links));
    (job, links)
}

/// One line or paragraph, without lists, code blocks and other structure.
pub fn inline(source: &str, size: f32, color: Color32) -> LayoutJob {
    let mut job = LayoutJob::default();
    append_links(&mut job, source, size, color, false, None);
    job
}

/// Lines the columns up with spaces, because all text is monospace.
fn table(rows: &[Vec<&str>], size: f32) -> LayoutJob {
    let mut widths = vec![];
    let rows: Vec<Vec<_>> = rows
        .iter()
        .enumerate()
        .map(|(row, cells)| {
            let cells = cells.iter().enumerate().map(|(column, cell)| {
                let mut job = LayoutJob::default();
                append_links(&mut job, cell, size, INK, row == 0, None);
                let width = job.text.chars().count();
                if column == widths.len() {
                    widths.push(0);
                }
                widths[column] = widths[column].max(width.min(MAX_COLUMN));
                (job, width)
            });
            cells.collect()
        })
        .collect();
    let mut table = LayoutJob::default();
    let space = TextFormat::simple(FontId::monospace(size), INK);
    for (row, cells) in rows.iter().enumerate() {
        if row > 0 {
            table.append("\n", 0., space.clone());
        }
        for (column, (cell, width)) in cells.iter().enumerate() {
            for section in &cell.sections {
                table.append(&cell.text[section.byte_range.clone()], 0., section.format.clone());
            }
            if column + 1 < cells.len() {
                let gap = widths[column].saturating_sub(*width) + 2;
                table.append(&" ".repeat(gap), 0., space.clone());
            }
        }
    }
    table
}

/// The reply without its marks, for places that show plain text. Its lists and
/// code never look like the `- ` and `+ ` lines of a change.
pub fn plain(source: &str) -> String {
    let text = |source: &str| inline(source, 13., INK).text;
    let lines = blocks(source).into_iter().map(|block| match block {
        Block::Blank | Block::Rule => String::new(),
        Block::Heading(_, line) => text(line),
        Block::Item { indent, marker, text: line } => {
            format!("{}{marker} {}", " ".repeat(indent.min(8)), text(line))
        }
        Block::Quote(lines) | Block::Text { text: lines, .. } => text(&lines),
        Block::Code { text, .. } => format!("    {}", text.replace('\n', "\n    ")),
        Block::Table(rows) => table(&rows, 13.).text,
    });
    lines.collect::<Vec<_>>().join("\n")
}

fn paragraph(ui: &mut Ui, mut job: LayoutJob, links: Vec<LinkSpan>) {
    if links.is_empty() {
        ui.add(Label::new(job).wrap().selectable(true));
        return;
    }
    job.wrap.max_width = ui.available_width().max(1.);
    let galley = ui.painter().layout_job(job);
    let res = ui.add(Label::new(galley.clone()).selectable(true));
    let link_at = |pos: Pos2| -> Option<&str> {
        let rel = pos - res.rect.min;
        let mut char_offset = 0;
        for row in &galley.rows {
            let row_rect = row.rect();
            if rel.y >= row_rect.top() && rel.y < row_rect.bottom() {
                for (i, glyph) in row.glyphs.iter().enumerate() {
                    let left = row.pos.x + glyph.pos.x;
                    if rel.x >= left && rel.x < left + glyph.advance_width {
                        let index = char_offset + i;
                        return links
                            .iter()
                            .find(|(range, _)| range.contains(&index))
                            .map(|(_, url)| url.as_str());
                    }
                }
                return None;
            }
            char_offset += row.glyphs.len() + usize::from(row.ends_with_newline);
        }
        None
    };
    if let Some(url) = res.hover_pos().filter(|_| res.hovered()).and_then(link_at) {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        res.clone().on_hover_text(url);
    }
    if res.hovered()
        && ui.input(|i| {
            i.pointer.primary_clicked()
                && !i.pointer.button_double_clicked(PointerButton::Primary)
                && !i.pointer.button_triple_clicked(PointerButton::Primary)
                && !i.modifiers.shift
        })
        && let Some(pos) = ui.input(|i| i.pointer.interact_pos())
        && let Some(url) = link_at(pos)
    {
        ui.ctx().open_url(OpenUrl::new_tab(url));
    }
}

fn boxed(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    Frame::new().inner_margin(Margin::symmetric(8, 6)).corner_radius(2).fill(FIELD).stroke(SEP).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
}

/// Shows a whole reply.
pub fn show(ui: &mut Ui, source: &str, size: f32) {
    // Deep nesting must not squeeze the text out of a narrow panel.
    let space = |indent: usize| indent.min(8) as f32 * 6.;
    let indented = |ui: &mut Ui, indent: usize, add: &mut dyn FnMut(&mut Ui)| {
        if indent == 0 {
            return add(ui);
        }
        ui.horizontal_top(|ui| {
            ui.add_space(space(indent));
            ui.vertical(|ui| add(ui));
        });
    };
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 4.;
        for block in blocks(source) {
            match block {
                Block::Blank => ui.add_space(5.),
                Block::Rule => {
                    ui.separator();
                }
                Block::Heading(level, text) => {
                    let (job, links) = inline_with_links(text, size + 4. - level.min(3) as f32, INK, true);
                    paragraph(ui, job, links);
                }
                Block::Item { indent, marker, text } => {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().interact_size.y = 0.;
                        ui.add_space(space(indent));
                        ui.label(RichText::new(marker).size(size).color(MUTED));
                        ui.vertical(|ui| {
                            let (job, links) = inline_with_links(text, size, INK, false);
                            paragraph(ui, job, links);
                        });
                    });
                }
                Block::Quote(text) => {
                    let quote =
                        Frame::new().inner_margin(Margin { left: 10, ..Default::default() }).show(ui, |ui| {
                            let (job, links) = inline_with_links(&text, size, MUTED, false);
                            paragraph(ui, job, links);
                        });
                    let r = quote.response.rect;
                    ui.painter().vline(r.left() + 2., r.y_range(), Stroke::new(2_f32, BORDER));
                }
                Block::Code { indent, text } => indented(ui, indent, &mut |ui| {
                    boxed(ui, |ui| {
                        let font = FontId::monospace(size);
                        paragraph(ui, LayoutJob::simple(text.clone(), font, INK, 0.), Vec::new());
                    });
                }),
                Block::Table(rows) => boxed(ui, |ui| {
                    ScrollArea::horizontal().id_salt(ui.next_auto_id()).show(ui, |ui| {
                        ui.add(Label::new(table(&rows, size)).extend().selectable(true));
                        // Room for the scroll bar.
                        ui.add_space(4.);
                    });
                }),
                Block::Text { indent, text } => {
                    indented(ui, indent, &mut |ui| {
                        let (job, links) = inline_with_links(&text, size, INK, false);
                        paragraph(ui, job, links);
                    });
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Text with its styles written as tags.
    fn styled(source: &str) -> String {
        let job = inline(source, 13., INK);
        let mut out = String::new();
        for s in job.sections.iter().filter(|s| !s.byte_range.is_empty()) {
            let mut tags = String::new();
            for (on, tag) in [
                (s.format.font_id.family == bold_family(), 'b'),
                (s.format.italics, 'i'),
                (s.format.strikethrough != Stroke::NONE, 's'),
                (s.format.background != Color32::TRANSPARENT, 'c'),
            ] {
                if on {
                    tags.push(tag);
                }
            }
            let text = &job.text[s.byte_range.clone()];
            out += &if tags.is_empty() { text.to_owned() } else { format!("<{tags}:{text}>") };
        }
        out
    }

    #[test]
    fn styles_replace_their_marks() {
        for (source, shown) in [
            ("a **µ bold** word", "a <b:µ bold> word"),
            ("**Pin:**13 and **LED**s", "<b:Pin:>13 and <b:LED>s"),
            ("*soft* and ***both***", "<i:soft> and <bi:both>"),
            ("***a** b*", "<bi:a><i: b>"),
            ("**a *b***", "<b:a ><bi:b>"),
            ("~~old~~ ~5 V", "<s:old> ~5 V"),
            ("**use `a ** b` now**", "<b:use ><bc:a ** b><b: now>"),
            ("`` a`b ``", "<c:a`b>"),
            (r"INPUT\_PULLUP \*x\*", "INPUT_PULLUP *x*"),
            ("[**docs**](https://a.b/c)", "<b:docs> (https://a.b/c)"),
            ("[https://a.b](https://a.b)", "https://a.b"),
        ] {
            assert_eq!(styled(source), shown, "{source}");
        }
    }

    #[test]
    fn code_and_unfinished_marks_stay_as_written() {
        for source in [
            "2 * 3 * 4 and 2*3*4",
            "int *a, *b; (*p)*2",
            "__AVR__ and _delay_ms and INPUT_PULLUP",
            "**not closed",
            "`not closed",
            "**** and `````",
            "[1] table[i](x) [x](file:///etc/passwd)",
            r"C:\Users\n",
            "",
        ] {
            assert_eq!(styled(source), source);
        }
        assert_eq!(styled("**int *p**"), "<b:int ><b:*><b:p>");
    }

    #[test]
    fn blocks_are_recognized() {
        let text = |indent, text: &str| Block::Text { indent, text: text.into() };
        let item = |indent, marker, text| Block::Item { indent, marker, text };
        let code = |indent, text: &str| Block::Code { indent, text: text.into() };
        assert_eq!(blocks("One\r\n  two\r\n\r\nthree"), [text(0, "One\n  two"), Block::Blank, text(0, "three")]);
        assert_eq!(blocks("## Pins\n#include <x.h>"), [Block::Heading(2, "Pins"), text(0, "#include <x.h>")]);
        assert_eq!(
            blocks("- a\n  * b\n  more\n10) c\n-5 V\n---"),
            [
                item(0, "•", "a"),
                item(2, "•", "b"),
                text(2, "more"),
                item(0, "10)", "c"),
                text(0, "-5 V"),
                Block::Rule
            ]
        );
        assert_eq!(blocks("```cpp\n# a\n\n  **b**\n```\nx"), [code(0, "# a\n\n  **b**"), text(0, "x")]);
        assert_eq!(blocks("1. a\n   ```\n   b\n     µ\n   ```"), [item(0, "1.", "a"), code(3, "b\n  µ")]);
        assert_eq!(blocks("```\nunfinished"), [code(0, "unfinished")]);
        assert_eq!(blocks("> a\n> b"), [Block::Quote("a\nb".into())]);
        assert_eq!(
            blocks("| Pin | Use |\n|:--|--|\n| `a|b` | x \\| y |\nend"),
            [Block::Table(vec![vec!["Pin", "Use"], vec!["`a|b`", "x \\| y"]]), text(0, "end")]
        );
        assert_eq!(blocks("a | b"), [text(0, "a | b")]);
    }

    #[test]
    fn table_columns_line_up() {
        let job = table(&[vec!["Pin", "Use"], vec!["**13**", "LED"], vec!["`A0`"]], 13.);
        assert_eq!(job.text, "Pin  Use\n13   LED\nA0");
    }

    #[test]
    fn plain_text_never_looks_like_a_change() {
        let source = "## Now\n**Faster**:\n- `D13`\n  + two\n```\n- x\n```";
        assert_eq!(plain(source), "Now\nFaster:\n• D13\n  • two\n    - x");
    }

    #[test]
    fn links_are_extracted_for_markdown_and_bare_web_urls_only() {
        let (_, links) = inline_with_links(
            "See https://docs.github.com/en/copilot/reference/ai-models/supported-models. Also (https://a.b/c) and https://en.wikipedia.org/wiki/Foo_(bar)!",
            13.,
            INK,
            false,
        );
        let urls: Vec<&str> = links.iter().map(|(_, u)| u.as_str()).collect();
        assert_eq!(
            urls,
            [
                "https://docs.github.com/en/copilot/reference/ai-models/supported-models",
                "https://a.b/c",
                "https://en.wikipedia.org/wiki/Foo_(bar)",
            ]
        );

        let (job, links) =
            inline_with_links("[**docs**](https://a.b/c) and [https://x.y](https://x.y)", 13., INK, false);
        assert_eq!(job.text, "docs (https://a.b/c) and https://x.y");
        let spans: Vec<(String, &str)> = links
            .iter()
            .map(|(r, u)| (job.text.chars().skip(r.start).take(r.end - r.start).collect(), u.as_str()))
            .collect();
        assert_eq!(
            spans,
            [
                ("docs".into(), "https://a.b/c"),
                ("https://a.b/c".into(), "https://a.b/c"),
                ("https://x.y".into(), "https://x.y"),
            ]
        );

        // Code spans, non-HTTP schemes, empty hosts, control and bidi characters never produce clickable links.
        let (_, safe) = inline_with_links(
            "`https://code.example` file:///etc/passwd [bad](javascript:alert(1)) foohttps://no.boundary https:// https:/// https://?q https://#h https://a.\u{202e}b [x](https://a.\u{202e}b)",
            13.,
            INK,
            false,
        );
        assert!(safe.is_empty(), "{safe:?}");

        // An unclosed `[` whose `]` is consumed by code or escape must not poison later links.
        let (_, links) = inline_with_links(
            "[`x](https://a.b)` then https://good.example and [a \\](https://a.b) then https://also.good",
            13.,
            INK,
            false,
        );
        let urls: Vec<&str> = links.iter().map(|(_, u)| u.as_str()).collect();
        assert_eq!(urls, ["https://good.example", "https://a.b", "https://also.good"]);
    }

    #[test]
    fn hostile_replies_parse_quickly() {
        let started = std::time::Instant::now();
        for part in [
            "**a ",
            "`a ``b ",
            "[",
            "[a](http://",
            "https://",
            "http:///",
            "http://a.",
            "*",
            "~~a",
            "> ",
            "|-\n",
            "\\",
        ] {
            let source = part.repeat(64 * 1024 / part.len());
            for block in blocks(&source) {
                if let Block::Text { text, .. } | Block::Quote(text) = block {
                    tokens(&text);
                }
            }
            tokens(&source);
        }
        let parens = format!("https://a{}", ")".repeat(65_536));
        tokens(&parens);
        assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
    }
}
