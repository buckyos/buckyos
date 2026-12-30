//! Markdown (CommonMark + GFM tables, strikethrough, task lists) → canonical rich text AST
//! (`richtext.basic.v1`). Used for written wish results on the service and by the `aiws` Block
//! host in the browser, so both sides produce the same document from the same text.
//!
//! Links to other Workspace objects are written `[label](result:<name>)` / `[label](input:<name>)`
//! (or any `scheme:target` the caller resolves) and become `object_link` nodes; unresolved
//! links and disallowed URL schemes keep their text only; bare `http(s)://` addresses become
//! links. Block ids are `<prefix>-<n>`.
//!
//! A picture of the Workspace is `![alt](image:<asset id> "caption"){width=60%}` (the caption and the width, a share of
//! the text column, are optional), an embedded Block `![name](embed:<cell id>)`; both come back as the blocks they were.
//! Where a block cannot stand (a list, a quote, a table cell) they become an `object_link`.

use crate::error::{WsError, WsResult};
use crate::richtext;
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use serde_json::{json, Map, Value};

/// Resolves `scheme:target` links (e.g. `result:monthly`) to a reference `{ entity_id, … }`.
pub type LinkResolver<'a> = &'a dyn Fn(&str) -> Option<Value>;

#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Strong,
    Em,
    Strike,
    Code,
}

impl Mark {
    fn name(self) -> &'static str {
        match self {
            Mark::Strong => "strong",
            Mark::Em => "em",
            Mark::Strike => "strike",
            Mark::Code => "code",
        }
    }
}

enum Link {
    Href(String),
    Object(Value),
    /// `image` or `object_embed`, with the caption
    Block(&'static str, Value, String),
    Plain,
}

/// An open block while parsing.
struct Frame {
    ty: &'static str,
    attrs: Map<String, Value>,
    content: Vec<Value>,
}

struct Builder<'a> {
    prefix: String,
    n: usize,
    stack: Vec<Frame>,
    marks: Vec<Mark>,
    links: Vec<Link>,
    /// Pending object-link label (text between `[` and `]` of an object link).
    object_label: Option<String>,
    resolve: LinkResolver<'a>,
    in_table_head: bool,
    /// The `{width=…%}` right after a picture is still its own.
    after_image: bool,
}

fn allowed_href(h: &str) -> bool {
    ["http:", "https:", "mailto:", "#"].iter().any(|p| h.starts_with(p)) && !h.chars().any(|c| c.is_control())
}

impl<'a> Builder<'a> {
    fn id(&mut self) -> String {
        self.n += 1;
        format!("{}-{}", self.prefix, self.n)
    }

    fn open(&mut self, ty: &'static str, block_id: bool) {
        let mut attrs = Map::new();
        if block_id {
            attrs.insert("block_id".into(), json!(self.id()));
        }
        self.stack.push(Frame { ty, attrs, content: Vec::new() });
    }

    fn top(&mut self) -> &mut Frame {
        self.stack.last_mut().expect("doc frame")
    }

    /// Inline content may only go into a textblock: inside a list item or a quote it gets a paragraph.
    fn ensure_inline_container(&mut self) {
        if matches!(self.top().ty, "list_item" | "blockquote" | "doc") {
            self.open("paragraph", true);
        }
    }

    fn close(&mut self) {
        let f = self.stack.pop().expect("frame");
        let mut node = Map::new();
        node.insert("type".into(), json!(f.ty));
        if !f.attrs.is_empty() {
            node.insert("attrs".into(), Value::Object(f.attrs));
        }
        let mut content = f.content;
        if f.ty == "list_item" {
            content = fix_list_item(content, self);
        }
        if f.ty == "blockquote" && content.is_empty() {
            let id = self.id();
            content.push(json!({ "type": "paragraph", "attrs": { "block_id": id } }));
        }
        if !content.is_empty() {
            node.insert("content".into(), Value::Array(content));
        }
        self.top().content.push(Value::Object(node));
    }

    /// Close an implicit paragraph opened for loose inline content.
    fn close_implicit(&mut self) {
        if self.top().ty == "paragraph" && self.stack.len() >= 2 && matches!(self.stack[self.stack.len() - 2].ty, "list_item" | "blockquote" | "doc") {
            self.close();
        }
    }

    fn text(&mut self, t: &str) {
        if t.is_empty() {
            return;
        }
        if let Some(label) = self.object_label.as_mut() {
            label.push_str(t);
            return;
        }
        // what follows a picture in the same Markdown paragraph starts a paragraph of its own
        let t = if self.stack.len() == 1 { t.trim_start() } else { t };
        if t.is_empty() {
            return;
        }
        self.ensure_inline_container();
        let in_code_block = self.top().ty == "code_block";
        let mut node = json!({ "type": "text", "text": t });
        if !in_code_block {
            let mut marks: Vec<Value> = Vec::new();
            if self.marks.contains(&Mark::Code) {
                // `code` excludes every other mark
                marks.push(json!({ "type": "code" }));
            } else {
                for m in &self.marks {
                    let v = json!({ "type": m.name() });
                    if !marks.contains(&v) {
                        marks.push(v);
                    }
                }
                if let Some(Link::Href(h)) = self.links.iter().rev().find(|l| !matches!(l, Link::Plain)) {
                    marks.push(json!({ "type": "link", "attrs": { "href": h } }));
                }
            }
            if !marks.is_empty() {
                node["marks"] = Value::Array(marks);
            }
        }
        self.top().content.push(node);
    }

    fn atom(&mut self, node: Value) {
        self.ensure_inline_container();
        self.top().content.push(node);
    }

    /// A picture or an embedded Block: a block of its own between the text before and after it.
    fn block(&mut self, ty: &'static str, reference: Value, alt: String, caption: String) {
        let at_top = self.stack.len() == 1 || (self.stack.len() == 2 && self.top().ty == "paragraph");
        if !at_top {
            self.atom(json!({ "type": "object_link", "attrs": { "ref": reference, "label": alt } }));
            return;
        }
        let split = self.stack.len() == 2;
        let mut id = Value::Null;
        if split {
            while self.top().content.last().is_some_and(|n| n["type"] == json!("hard_break") || n["text"].as_str().is_some_and(|t| t.trim().is_empty())) {
                self.top().content.pop();
            }
            if self.top().content.is_empty() {
                id = self.stack.pop().and_then(|f| f.attrs.get("block_id").cloned()).unwrap_or(Value::Null);
            } else {
                self.close();
            }
        }
        if id.is_null() {
            id = json!(self.id());
        }
        let mut attrs = json!({ "ref": reference, "block_id": id });
        if ty == "image" {
            attrs["alt"] = json!(alt);
            attrs["caption"] = json!(caption);
            self.after_image = true;
        }
        self.top().content.push(json!({ "type": ty, "attrs": attrs }));
    }

    fn last_image(&mut self) -> Option<&mut Value> {
        self.stack.first_mut()?.content.last_mut().filter(|n| n["type"] == json!("image"))
    }
}

/// `image:<id>` and `embed:<id>`: the node they stand for and what the resolver is asked.
fn block_scheme(url: &str) -> Option<(&'static str, &str)> {
    match url.split_once(':')? {
        ("image", id) if !id.is_empty() => Some(("image", url)),
        ("embed", id) if !id.is_empty() => Some(("object_embed", url)),
        _ => None,
    }
}

/// `{width=60%}…` → the width and what follows it.
fn width_of(text: &str) -> Option<(u64, &str)> {
    let (n, rest) = text.strip_prefix("{width=")?.split_once("%}")?;
    n.parse().ok().filter(|n| (5..=100).contains(n)).map(|n| (n, rest))
}

/// A list item holds one paragraph, then paragraphs and lists only.
fn fix_list_item(content: Vec<Value>, b: &mut Builder) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for node in content {
        match node["type"].as_str().unwrap_or("") {
            "paragraph" | "bullet_list" | "ordered_list" => out.push(node),
            "heading" | "code_block" => {
                let mut p = node.clone();
                p["type"] = json!("paragraph");
                if let Some(a) = p.get_mut("attrs").and_then(Value::as_object_mut) {
                    a.retain(|k, _| k == "block_id");
                }
                out.push(p);
            }
            "blockquote" => out.extend(node["content"].as_array().cloned().unwrap_or_default().into_iter().filter(|c| c["type"] == json!("paragraph"))),
            _ => {}
        }
    }
    if out.first().map_or(true, |f| f["type"] != json!("paragraph")) {
        let id = b.id();
        out.insert(0, json!({ "type": "paragraph", "attrs": { "block_id": id } }));
    }
    out
}

/// Convert Markdown to a canonical, validated document. `prefix` must make valid block ids
/// (lowercase letters, digits, `_`, `-`).
pub fn to_richtext(markdown: &str, prefix: &str, resolve: LinkResolver) -> WsResult<Value> {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TASKLISTS);
    let mut b = Builder {
        prefix: prefix.to_string(),
        n: 0,
        stack: vec![Frame { ty: "doc", attrs: Map::new(), content: Vec::new() }],
        marks: Vec::new(),
        links: Vec::new(),
        object_label: None,
        resolve,
        in_table_head: false,
        after_image: false,
    };
    for event in Parser::new_ext(markdown, opts) {
        let after_image = std::mem::take(&mut b.after_image);
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => {
                    if b.top().ty == "table_cell" || b.top().ty == "code_block" {
                        continue;
                    }
                    b.close_implicit();
                    b.open("paragraph", true);
                }
                Tag::Heading { level, .. } => {
                    b.close_implicit();
                    b.open("heading", true);
                    let l = match level {
                        HeadingLevel::H1 => 1,
                        HeadingLevel::H2 => 2,
                        _ => 3,
                    };
                    if l != 1 {
                        b.top().attrs.insert("level".into(), json!(l));
                    }
                }
                Tag::BlockQuote(_) => {
                    b.close_implicit();
                    b.open("blockquote", true);
                }
                Tag::CodeBlock(kind) => {
                    b.close_implicit();
                    b.open("code_block", true);
                    if let CodeBlockKind::Fenced(lang) = kind {
                        let lang = lang.split_whitespace().next().unwrap_or("").chars().take(32).collect::<String>();
                        if !lang.is_empty() {
                            b.top().attrs.insert("language".into(), json!(lang));
                        }
                    }
                }
                Tag::List(start) => {
                    b.close_implicit();
                    match start {
                        Some(n) => {
                            b.open("ordered_list", true);
                            if n != 1 {
                                b.top().attrs.insert("start".into(), json!(n.max(1)));
                            }
                        }
                        None => b.open("bullet_list", true),
                    }
                }
                Tag::Item => {
                    b.close_implicit();
                    b.open("list_item", true);
                }
                Tag::Table(_) => {
                    b.close_implicit();
                    b.open("table", true);
                }
                Tag::TableHead => {
                    b.in_table_head = true;
                    b.open("table_row", false);
                }
                Tag::TableRow => b.open("table_row", false),
                Tag::TableCell => {
                    b.open("table_cell", false);
                    if b.in_table_head {
                        b.top().attrs.insert("header".into(), json!(1));
                    }
                }
                Tag::Emphasis => b.marks.push(Mark::Em),
                Tag::Strong => b.marks.push(Mark::Strong),
                Tag::Strikethrough => b.marks.push(Mark::Strike),
                Tag::Image { ref dest_url, ref title, .. } if block_scheme(dest_url).is_some() => {
                    let (node, target) = block_scheme(dest_url).expect("checked");
                    let link = match (b.resolve)(target) {
                        Some(r) => Link::Block(node, r, title.to_string()),
                        None => Link::Plain,
                    };
                    if matches!(link, Link::Block(..)) {
                        b.object_label = Some(String::new());
                    }
                    b.links.push(link);
                }
                Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. } => {
                    let url = dest_url.to_string();
                    let link = match url.split_once(':') {
                        Some((scheme, target)) if !scheme.is_empty() && !matches!(scheme, "http" | "https" | "mailto") && !url.starts_with('#') => {
                            match (b.resolve)(&format!("{scheme}:{target}")) {
                                Some(r) => Link::Object(r),
                                None => Link::Plain,
                            }
                        }
                        _ if allowed_href(&url) => Link::Href(url),
                        _ => Link::Plain,
                    };
                    if matches!(link, Link::Object(_)) {
                        b.object_label = Some(String::new());
                    }
                    b.links.push(link);
                }
                _ => {}
            },
            Event::End(end) => match end {
                TagEnd::Paragraph => {
                    if b.top().ty == "paragraph" {
                        b.close();
                    }
                }
                TagEnd::Heading(_) | TagEnd::CodeBlock | TagEnd::TableCell => b.close(),
                TagEnd::BlockQuote(_) | TagEnd::List(_) | TagEnd::Item | TagEnd::Table => {
                    b.close_implicit();
                    b.close();
                }
                TagEnd::TableHead => {
                    b.in_table_head = false;
                    b.close();
                }
                TagEnd::TableRow => b.close(),
                TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => {
                    b.marks.pop();
                }
                TagEnd::Link | TagEnd::Image => match b.links.pop() {
                    Some(Link::Object(r)) => {
                        let label = b.object_label.take().unwrap_or_default();
                        b.atom(json!({ "type": "object_link", "attrs": { "ref": r, "label": label } }));
                    }
                    Some(Link::Block(ty, r, caption)) => {
                        let label = b.object_label.take().unwrap_or_default();
                        b.block(ty, r, label, caption);
                    }
                    _ => {}
                },
                _ => {}
            },
            Event::Text(t) => {
                let t = match after_image.then(|| width_of(&t)).flatten() {
                    Some((width, rest)) => {
                        if let Some(n) = b.last_image() {
                            n["attrs"]["width"] = json!(width);
                        }
                        rest.trim_start().to_string().into()
                    }
                    None => t,
                };
                if b.top().ty == "code_block" {
                    let t = t.strip_suffix('\n').map(str::to_string).unwrap_or_else(|| t.to_string());
                    // a code block keeps its lines as one text run
                    match b.top().content.last_mut() {
                        Some(last) => {
                            let joined = format!("{}\n{}", last["text"].as_str().unwrap_or(""), t);
                            last["text"] = json!(joined);
                        }
                        None => b.text(&t),
                    }
                } else {
                    b.text(&t);
                }
            }
            Event::Code(t) => {
                b.marks.push(Mark::Code);
                b.text(&t);
                b.marks.pop();
            }
            Event::InlineMath(t) | Event::DisplayMath(t) => b.text(&t),
            Event::Html(t) | Event::InlineHtml(t) => {
                let t = t.trim_end_matches('\n');
                if !t.trim().is_empty() {
                    b.text(t);
                }
            }
            Event::SoftBreak => b.text(" "),
            Event::HardBreak => {
                if b.object_label.is_none() && b.stack.len() > 1 {
                    b.atom(json!({ "type": "hard_break" }));
                }
            }
            Event::Rule => {
                b.close_implicit();
                let id = b.id();
                b.top().content.push(json!({ "type": "horizontal_rule", "attrs": { "block_id": id } }));
            }
            Event::TaskListMarker(done) => b.text(if done { "☑ " } else { "☐ " }),
            Event::FootnoteReference(t) => b.text(&format!("[{t}]")),
        }
    }
    while b.stack.len() > 1 {
        b.close();
    }
    let mut doc = b.stack.pop().expect("doc");
    if doc.content.is_empty() {
        doc.content.push(json!({ "type": "paragraph", "attrs": { "block_id": format!("{prefix}-1") } }));
    }
    let ast = json!({ "type": "doc", "content": doc.content });
    let canonical = |ast: &Value| richtext::canonicalize(ast).map_err(|e| WsError::invalid_schema(format!("markdown conversion: {}", e.detail)));
    let mut canon = canonical(&ast)?;
    autolink(&mut canon, false);
    let canon = canonical(&canon)?;
    richtext::validate_ast(&canon, &richtext::Limits::default())?;
    Ok(canon)
}

fn url_char(c: char) -> bool {
    !(c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | '"' | '`' | '\u{2000}'..='\u{206f}' | '\u{3000}'..='\u{303f}' | '\u{ff00}'..='\u{ffff}'))
}

fn web_addresses(text: &str) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(i) = text[from..].find("http").map(|n| n + from) {
        let rest = &text[i..];
        let scheme = if rest.starts_with("https://") { 8 } else if rest.starts_with("http://") { 7 } else { 0 };
        if scheme == 0 {
            from = i + 4;
            continue;
        }
        let body = text[i + scheme..].find(|c: char| !url_char(c)).map_or(text.len(), |n| i + scheme + n);
        from = body.max(i + scheme);
        if text[..i].chars().next_back().is_some_and(|c| c.is_ascii_alphanumeric()) {
            continue;
        }
        let mut end = body;
        loop {
            let s = &text[i..end];
            match s.chars().next_back() {
                Some('.' | ',' | ';' | ':' | '!' | '?' | '\'' | '*' | '_' | '~') => end -= 1,
                Some(')') if s.matches('(').count() < s.matches(')').count() => end -= 1,
                Some(']') if s.matches('[').count() < s.matches(']').count() => end -= 1,
                _ => break,
            }
        }
        if end > i + scheme {
            found.push((i, end));
        }
    }
    found
}

fn autolink(node: &mut Value, in_code: bool) {
    let in_code = in_code || node["type"] == json!("code_block");
    let Some(content) = node.get_mut("content").and_then(Value::as_array_mut) else { return };
    let mut out = Vec::with_capacity(content.len());
    for mut child in content.drain(..) {
        let marks = child.get("marks").and_then(Value::as_array).cloned().unwrap_or_default();
        let linkable = !in_code && child["type"] == json!("text") && !marks.iter().any(|m| m["type"] == json!("link") || m["type"] == json!("code"));
        let text = if linkable { child["text"].as_str().unwrap_or("").to_string() } else { String::new() };
        let ranges = web_addresses(&text);
        if ranges.is_empty() {
            autolink(&mut child, in_code);
            out.push(child);
            continue;
        }
        let piece = |s: &str, link: Option<&str>| {
            let mut m = marks.clone();
            if let Some(href) = link {
                m.push(json!({ "type": "link", "attrs": { "href": href } }));
            }
            if m.is_empty() { json!({ "type": "text", "text": s }) } else { json!({ "type": "text", "text": s, "marks": m }) }
        };
        let mut at = 0;
        for (start, end) in ranges {
            if start > at {
                out.push(piece(&text[at..start], None));
            }
            out.push(piece(&text[start..end], Some(&text[start..end])));
            at = end;
        }
        if at < text.len() {
            out.push(piece(&text[at..], None));
        }
    }
    *content = out;
}

/// Plain Markdown of a document (headings, lists, quotes, code, tables) — what programs and
/// models read back (`content.md`, `aiws.input(name).markdown()`).
pub fn from_richtext(ast: &Value) -> String {
    let mut out = String::new();
    blocks(ast.get("content").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]), "", &mut out);
    out.trim_end().to_string() + "\n"
}

fn inline(nodes: &[Value]) -> String {
    let mut s = String::new();
    for n in nodes {
        match n["type"].as_str().unwrap_or("") {
            "text" => {
                let mut t = n["text"].as_str().unwrap_or("").to_string();
                for m in n.get("marks").and_then(Value::as_array).into_iter().flatten() {
                    t = match m["type"].as_str().unwrap_or("") {
                        "strong" => format!("**{t}**"),
                        "em" => format!("*{t}*"),
                        "strike" => format!("~~{t}~~"),
                        "code" => format!("`{t}`"),
                        "link" => format!("[{t}]({})", m["attrs"]["href"].as_str().unwrap_or("")),
                        _ => t,
                    };
                }
                s.push_str(&t);
            }
            "hard_break" => s.push_str("  \n"),
            "object_link" => {
                let label = n["attrs"]["label"].as_str().filter(|l| !l.is_empty()).unwrap_or("link");
                s.push_str(&format!("[{label}](entity:{})", n["attrs"]["ref"]["entity_id"].as_str().unwrap_or("")));
            }
            _ => {}
        }
    }
    s
}

fn kids(n: &Value) -> &[Value] {
    n.get("content").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
}

fn blocks(nodes: &[Value], indent: &str, out: &mut String) {
    for n in nodes {
        match n["type"].as_str().unwrap_or("") {
            "paragraph" => out.push_str(&format!("{indent}{}\n\n", inline(kids(n)))),
            "heading" => {
                let level = n["attrs"]["level"].as_u64().unwrap_or(1) as usize;
                out.push_str(&format!("{indent}{} {}\n\n", "#".repeat(level), inline(kids(n))));
            }
            "bullet_list" | "ordered_list" => {
                let ordered = n["type"] == json!("ordered_list");
                let start = n["attrs"]["start"].as_u64().unwrap_or(1);
                for (i, item) in kids(n).iter().enumerate() {
                    let marker = if ordered { format!("{}. ", start + i as u64) } else { "- ".to_string() };
                    let mut inner = String::new();
                    blocks(kids(item), "", &mut inner);
                    let pad = " ".repeat(marker.len());
                    for (j, line) in inner.trim_end().lines().enumerate() {
                        if j == 0 {
                            out.push_str(&format!("{indent}{marker}{line}\n"));
                        } else if line.is_empty() {
                            continue;
                        } else {
                            out.push_str(&format!("{indent}{pad}{line}\n"));
                        }
                    }
                }
                out.push('\n');
            }
            "blockquote" => {
                let mut inner = String::new();
                blocks(kids(n), "", &mut inner);
                for line in inner.trim_end().lines() {
                    out.push_str(&format!("{indent}> {line}\n"));
                }
                out.push('\n');
            }
            "code_block" => {
                let lang = n["attrs"]["language"].as_str().unwrap_or("");
                out.push_str(&format!("{indent}```{lang}\n{}\n{indent}```\n\n", inline(kids(n))));
            }
            "horizontal_rule" => out.push_str(&format!("{indent}---\n\n")),
            "table" => {
                for (i, row) in kids(n).iter().enumerate() {
                    let cells: Vec<String> = kids(row).iter().map(|c| inline(kids(c)).replace('|', "\\|")).collect();
                    out.push_str(&format!("{indent}| {} |\n", cells.join(" | ")));
                    if i == 0 {
                        out.push_str(&format!("{indent}|{}\n", " --- |".repeat(cells.len())));
                    }
                }
                out.push('\n');
            }
            "object_embed" => out.push_str(&format!("{indent}![](embed:{})\n\n", n["attrs"]["ref"]["entity_id"].as_str().unwrap_or(""))),
            "image" => {
                let a = &n["attrs"];
                let words = |k: &str, special: &[char]| {
                    a[k].as_str().unwrap_or("").chars().fold(String::new(), |mut s, c| {
                        if c == '\\' || special.contains(&c) {
                            s.push('\\');
                        }
                        s.push(if c.is_control() { ' ' } else { c });
                        s
                    })
                };
                let (alt, caption) = (words("alt", &['[', ']', '*', '_', '`', '~', '<', '&']), words("caption", &['"', '&']));
                let caption = if caption.is_empty() { String::new() } else { format!(" \"{caption}\"") };
                let width = a["width"].as_u64().map(|w| format!("{{width={w}%}}")).unwrap_or_default();
                out.push_str(&format!("{indent}![{alt}](image:{}{caption}){width}\n\n", a["ref"]["entity_id"].as_str().unwrap_or("")));
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none(_: &str) -> Option<Value> {
        None
    }

    #[test]
    fn commonmark_and_gfm() {
        // i18n-exempt (this test): Chinese Markdown from the model is input (CJK punctuation next to emphasis)
        let md = "# 季度解读\n\n本季度销售额 **1,234.5**，环比 *+12%*，见 [月度汇总](result:monthly)。\n\n- 华东 `52%`\n- 华南\n  1. 深圳\n  2. 广州\n\n> 注意：已排除未结算订单\n\n```js\nconst a = 1\nconst b = 2\n```\n\n| 月份 | 销售额 |\n| --- | ---: |\n| 7 | 100 |\n\n---\n\n- [x] 已核对\n\n~~旧口径~~ [官网](https://example.com) [坏链接](javascript:alert(1))\n";
        let resolve = |s: &str| (s == "result:monthly").then(|| json!({ "entity_id": "res-monthly" }));
        let ast = to_richtext(md, "c1", &resolve).unwrap();
        let types: Vec<&str> = ast["content"].as_array().unwrap().iter().map(|n| n["type"].as_str().unwrap()).collect();
        assert_eq!(types, ["heading", "paragraph", "bullet_list", "blockquote", "code_block", "table", "horizontal_rule", "bullet_list", "paragraph"]);
        let p = &ast["content"][1];
        // i18n-exempt: see above
        assert!(p["content"].as_array().unwrap().iter().any(|n| n["type"] == json!("object_link") && n["attrs"]["ref"]["entity_id"] == json!("res-monthly") && n["attrs"]["label"] == json!("月度汇总")));
        assert!(p["content"].as_array().unwrap().iter().any(|n| n["marks"] == json!([{ "type": "strong" }]) && n["text"] == json!("1,234.5")));
        assert_eq!(ast["content"][4]["attrs"]["language"], json!("js"));
        assert_eq!(ast["content"][4]["content"][0]["text"], json!("const a = 1\nconst b = 2"));
        assert_eq!(ast["content"][5]["content"][0]["content"][0]["attrs"]["header"], json!(1));
        let last = serde_json::to_string(&ast["content"][8]).unwrap();
        // i18n-exempt: see above
        assert!(last.contains("https://example.com") && !last.contains("javascript:") && last.contains("坏链接"));
        // the nested ordered list lives inside the second item, after its paragraph
        let item = &ast["content"][2]["content"][1];
        assert_eq!(item["content"][0]["type"], json!("paragraph"));
        assert_eq!(item["content"][1]["type"], json!("ordered_list"));
        // back to Markdown keeps the structure
        let back = from_richtext(&ast);
        // i18n-exempt: see above
        assert!(back.contains("# 季度解读") && back.contains("| 月份 | 销售额 |") && back.contains("> 注意") && back.contains("```js"));
    }

    #[test]
    fn pictures_and_embedded_blocks_come_back() {
        let ast = json!({ "type": "doc", "content": [
            { "type": "paragraph", "attrs": { "block_id": "p1" }, "content": [{ "type": "text", "text": "before" }] },
            { "type": "image", "attrs": { "block_id": "i1", "ref": { "entity_id": "pic-1" }, "width": 60, "alt": "a [b] *c* \\ & ~d~", "caption": "say \"hi\" & go" } },
            { "type": "image", "attrs": { "block_id": "i2", "ref": { "entity_id": "pic-2" } } },
            { "type": "object_embed", "attrs": { "block_id": "e1", "ref": { "entity_id": "cell-1" } } },
            { "type": "paragraph", "attrs": { "block_id": "p2" }, "content": [{ "type": "text", "text": "after" }] }
        ] });
        let resolve = |s: &str| s.split_once(':').filter(|(_, id)| *id != "gone").map(|(_, id)| json!({ "entity_id": id }));
        let md = from_richtext(&ast);
        assert!(md.contains("(image:pic-1 ") && md.contains("{width=60%}") && md.contains("![](embed:cell-1)"), "{md}");
        let back = to_richtext(&md, "x", &resolve).unwrap();
        let bare = |v: &Value| -> Vec<Value> {
            v["content"].as_array().unwrap().iter().map(|n| { let mut n = n.clone(); n["attrs"]["block_id"] = json!("-"); n }).collect()
        };
        assert_eq!(bare(&back), bare(&richtext::canonicalize(&ast).unwrap()));

        // inside a line, in a list and with a target that is not there
        let types = |md: &str| -> Vec<Value> {
            to_richtext(md, "x", &resolve).unwrap()["content"].as_array().unwrap().iter().map(|n| json!([n["type"], n["content"][0]["text"]])).collect()
        };
        assert_eq!(types("one ![](image:pic) two"), [json!(["paragraph", "one "]), json!(["image", null]), json!(["paragraph", "two"])]);
        assert_eq!(types("one\n![](image:pic){width=40%}\n![](image:pic)\ntwo"), [json!(["paragraph", "one"]), json!(["image", null]), json!(["image", null]), json!(["paragraph", "two"])]);
        assert_eq!(types("![words](image:gone)"), [json!(["paragraph", "words"])]);
        let list = to_richtext("- ![words](image:pic)", "x", &resolve).unwrap();
        assert_eq!(list["content"][0]["content"][0]["content"][0]["content"][0]["type"], json!("object_link"));
    }

    #[test]
    fn bare_addresses_become_links() {
        let md = "见 https://example.com/a_b?utm_source=x&y=1，详情。\n\n(https://en.wikipedia.org/wiki/Rust_(language)). **https://b.org/x** `https://c.org` [https://d.org](https://e.org) xhttps://f.org http:// <https://g.org>\n\n```\nhttps://h.org\n```\n";
        let ast = to_richtext(md, "u", &none).unwrap();
        let mut links: Vec<(String, String)> = Vec::new();
        fn walk(n: &Value, out: &mut Vec<(String, String)>) {
            if let Some(h) = n.get("marks").and_then(Value::as_array).and_then(|m| m.iter().find(|m| m["type"] == json!("link"))) {
                out.push((n["text"].as_str().unwrap().to_string(), h["attrs"]["href"].as_str().unwrap().to_string()));
            }
            for c in n.get("content").and_then(Value::as_array).into_iter().flatten() {
                walk(c, out);
            }
        }
        walk(&ast, &mut links);
        let pair = |t: &str, h: &str| (t.to_string(), h.to_string());
        assert_eq!(links, [
            pair("https://example.com/a_b?utm_source=x&y=1", "https://example.com/a_b?utm_source=x&y=1"),
            pair("https://en.wikipedia.org/wiki/Rust_(language)", "https://en.wikipedia.org/wiki/Rust_(language)"),
            pair("https://b.org/x", "https://b.org/x"),
            pair("https://d.org", "https://e.org"),
            pair("https://g.org", "https://g.org"),
        ]);
        let strong = &ast["content"][1]["content"].as_array().unwrap().iter().find(|n| n["text"] == json!("https://b.org/x")).unwrap()["marks"];
        assert_eq!(strong.as_array().unwrap().len(), 2);
        assert_eq!(to_richtext(&from_richtext(&ast), "u", &none).unwrap(), ast);
    }

    #[test]
    fn degenerate_inputs_stay_valid() {
        for md in ["", "   \n", "<div>x</div>", "- ", "> ", "1. a\n\n   ```\n   code\n   ```\n", "####### h7", "| a |\n|---|\n"] {
            let ast = to_richtext(md, "x", &none).unwrap_or_else(|e| panic!("{md:?}: {e:?}"));
            assert_eq!(ast["type"], json!("doc"));
        }
    }
}
