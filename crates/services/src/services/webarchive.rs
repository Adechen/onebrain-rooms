//! Turns a Safari web archive (`.webarchive`) into text a member can read.
//!
//! The file is a binary property list holding the page plus every script,
//! image and font it loaded. Only the page (and the frames inside it) is read,
//! straight from its place in the file, so the rest is never copied or decoded
//! and a crafted file cannot make it grow.

use std::cell::RefCell;

use html5ever::{
    tendril::StrTendril,
    tokenizer::{
        BufferQueue, Tag, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, states::RawKind,
    },
};
use thiserror::Error;

pub const EXTENSION: &str = ".webarchive";

/// Pages read from one archive: the main one and its frames.
const MAX_PAGES: usize = 20;
/// Frames nested deeper than this are left out.
const MAX_FRAME_DEPTH: usize = 4;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum WebArchiveError {
    #[error("This .webarchive file is damaged or is not a Safari web archive.")]
    Invalid,
    #[error("This .webarchive file has no text to read.")]
    NoText,
}

pub fn is_web_archive(filename: &str) -> bool {
    filename.to_ascii_lowercase().ends_with(EXTENSION)
}

/// The page's text as Markdown, with its title and address first.
pub fn to_markdown(data: &[u8]) -> Result<String, WebArchiveError> {
    let plist = Plist::parse(data).ok_or(WebArchiveError::Invalid)?;
    let mut pages = Vec::new();
    let mut seen = 0;
    collect_pages(&plist, plist.top, 0, &mut seen, &mut pages).ok_or(WebArchiveError::Invalid)?;

    let mut out = String::new();
    for (index, page) in pages.iter().enumerate() {
        if page.text.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push_str("\n\n---\n\n");
        }
        if !page.title.is_empty() {
            out.push_str(&format!("# {}\n\n", page.title));
        }
        if !page.url.is_empty() {
            let label = if index == 0 { "Source" } else { "Frame" };
            out.push_str(&format!("{label}: {}\n\n", page.url));
        }
        out.push_str(&page.text);
    }
    if out.is_empty() {
        return Err(WebArchiveError::NoText);
    }
    out.push('\n');
    Ok(out)
}

struct Page {
    title: String,
    url: String,
    text: String,
}

/// `None` if the archive itself cannot be read; a broken frame is skipped.
fn collect_pages(
    plist: &Plist,
    archive: usize,
    depth: usize,
    seen: &mut usize,
    pages: &mut Vec<Page>,
) -> Option<()> {
    *seen += 1;
    let main = plist.get(archive, "WebMainResource")?;
    let data = plist.data(plist.get(main, "WebResourceData")?)?;
    let field = |key| plist.get(main, key).and_then(|object| plist.string(object));
    let mime = field("WebResourceMIMEType")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let url = field("WebResourceURL").unwrap_or_default();
    let encoding = field("WebResourceTextEncodingName")
        .and_then(|label| encoding_rs::Encoding::for_label(label.as_bytes()))
        .unwrap_or(encoding_rs::UTF_8);

    let (title, text) = match mime.as_str() {
        "text/html" | "application/xhtml+xml" | "" => html_to_markdown(&encoding.decode(data).0),
        other if other.starts_with("text/") => {
            (String::new(), encoding.decode(data).0.trim().to_string())
        }
        _ => Default::default(),
    };
    pages.push(Page {
        title,
        url: safe_address(&url).unwrap_or_default(),
        text,
    });

    if depth < MAX_FRAME_DEPTH
        && let Some(frames) = plist.get(archive, "WebSubframeArchives")
    {
        for index in 0..plist.len(frames) {
            if *seen >= MAX_PAGES {
                break;
            }
            if let Some(frame) = plist.item(frames, index) {
                let _ = collect_pages(plist, frame, depth + 1, seen, pages);
            }
        }
    }
    Some(())
}

/// A web address without what could sign someone in. A page saved right after a
/// login keeps its tokens in the address (`#access_token=…`), and every member
/// of the chat reads this text. Query values that are long or named like a
/// secret go too; short ones such as `?id=42` stay so the address still works.
fn safe_address(address: &str) -> Option<String> {
    const SECRET_NAMES: [&str; 13] = [
        "token",
        "secret",
        "key",
        "pass",
        "pwd",
        "auth",
        "code",
        "sig",
        "session",
        "sid",
        "jwt",
        "credential",
        "otp",
    ];
    let mut url = url::Url::parse(address.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    url.set_username("").ok()?;
    url.set_password(None).ok()?;
    url.set_fragment(None);
    let kept: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(name, value)| {
            let name = name.to_ascii_lowercase();
            name.len() <= 40
                && value.len() <= 64
                && !SECRET_NAMES.iter().any(|secret| name.contains(secret))
        })
        .map(|(name, value)| (name.into_owned(), value.into_owned()))
        .collect();
    url.set_query(None);
    if !kept.is_empty() {
        url.query_pairs_mut().extend_pairs(kept);
    }
    Some(url.into())
}

/// Just enough of the `bplist00` format to look up one value at a time.
/// Every read is checked against the file's bounds.
struct Plist<'a> {
    data: &'a [u8],
    offsets: &'a [u8],
    offset_size: usize,
    ref_size: usize,
    top: usize,
}

const DATA: u8 = 0x4;
const ASCII: u8 = 0x5;
const UTF16: u8 = 0x6;
const ARRAY: u8 = 0xA;
const DICT: u8 = 0xD;

fn read_uint(bytes: &[u8]) -> Option<usize> {
    if bytes.is_empty() || bytes.len() > 8 {
        return None;
    }
    let value = bytes
        .iter()
        .fold(0_u64, |value, byte| (value << 8) | u64::from(*byte));
    usize::try_from(value).ok()
}

fn slice(data: &[u8], start: usize, len: usize) -> Option<&[u8]> {
    data.get(start..start.checked_add(len)?)
}

impl<'a> Plist<'a> {
    fn parse(data: &'a [u8]) -> Option<Self> {
        if !data.starts_with(b"bplist0") {
            return None;
        }
        let trailer = data.get(data.len().checked_sub(32)?..)?;
        let offset_size = usize::from(trailer[6]);
        let count = read_uint(&trailer[8..16])?;
        let table = read_uint(&trailer[24..32])?;
        Some(Self {
            data,
            offsets: slice(data, table, count.checked_mul(offset_size)?)?,
            offset_size,
            ref_size: usize::from(trailer[7]),
            top: read_uint(&trailer[16..24])?,
        })
    }

    /// An object's type, its length, and where its content starts.
    fn object(&self, object: usize) -> Option<(u8, usize, usize)> {
        let start = read_uint(slice(
            self.offsets,
            object.checked_mul(self.offset_size)?,
            self.offset_size,
        )?)?;
        let marker = *self.data.get(start)?;
        let (kind, short) = (marker >> 4, usize::from(marker & 0xF));
        let start = start.checked_add(1)?;
        if short != 0xF {
            return Some((kind, short, start));
        }
        // Longer values put their length in an integer object that follows.
        let int = *self.data.get(start)?;
        if int >> 4 != 0x1 {
            return None;
        }
        let size = 1_usize.checked_shl(u32::from(int & 0xF))?;
        let len = read_uint(slice(self.data, start.checked_add(1)?, size)?)?;
        Some((kind, len, start.checked_add(1)?.checked_add(size)?))
    }

    fn reference(&self, start: usize, index: usize) -> Option<usize> {
        let at = start.checked_add(index.checked_mul(self.ref_size)?)?;
        read_uint(slice(self.data, at, self.ref_size)?)
    }

    fn get(&self, dict: usize, key: &str) -> Option<usize> {
        let (DICT, len, start) = self.object(dict)? else {
            return None;
        };
        // An archive's dictionaries have a handful of keys.
        let index = (0..len.min(64)).find(|index| {
            self.reference(start, *index)
                .and_then(|object| self.object(object))
                .is_some_and(|(kind, size, at)| {
                    kind == ASCII && slice(self.data, at, size) == Some(key.as_bytes())
                })
        })?;
        self.reference(start, len.checked_add(index)?)
    }

    fn len(&self, array: usize) -> usize {
        match self.object(array) {
            // Never more items than the file has room for.
            Some((ARRAY, len, _)) => len.min(self.data.len()),
            _ => 0,
        }
    }

    fn item(&self, array: usize, index: usize) -> Option<usize> {
        let (ARRAY, _, start) = self.object(array)? else {
            return None;
        };
        self.reference(start, index)
    }

    fn data(&self, object: usize) -> Option<&'a [u8]> {
        let (DATA, len, start) = self.object(object)? else {
            return None;
        };
        slice(self.data, start, len)
    }

    fn string(&self, object: usize) -> Option<String> {
        let (kind, len, start) = self.object(object)?;
        match kind {
            ASCII => Some(String::from_utf8_lossy(slice(self.data, start, len)?).into_owned()),
            UTF16 => {
                let bytes = slice(self.data, start, len.checked_mul(2)?)?;
                Some(
                    encoding_rs::UTF_16BE
                        .decode_without_bom_handling(bytes)
                        .0
                        .into_owned(),
                )
            }
            _ => None,
        }
    }
}

/// Reads the tags one by one instead of building the page's tree, so a page
/// with very deep nesting cannot run out of stack.
fn html_to_markdown(html: &str) -> (String, String) {
    let input = BufferQueue::default();
    input.push_back(StrTendril::from_slice(html));
    let tokenizer = Tokenizer::new(MarkdownSink::default(), Default::default());
    // The sink never asks to pause, so one call reads everything.
    let _ = tokenizer.feed(&input);
    tokenizer.end();
    let writer = tokenizer.sink.0.into_inner();
    (
        writer
            .title
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
        writer.out.trim().to_string(),
    )
}

#[derive(Default)]
struct MarkdownSink(RefCell<Writer>);

#[derive(Default)]
struct Writer {
    title: String,
    out: String,
    /// The tag whose content is being left out, e.g. a script.
    skipping: Option<(String, usize)>,
    in_title: bool,
    pre: usize,
    /// Line breaks and a space owed before the next text.
    breaks: usize,
    space: bool,
    /// List marker or heading marks for the next text.
    prefix: String,
    /// One entry per open list: the next number, or `None` for bullets.
    lists: Vec<Option<usize>>,
    link: Option<(String, usize)>,
}

impl Writer {
    fn block(&mut self, breaks: usize) {
        self.breaks = self.breaks.max(breaks);
        self.space = false;
    }

    fn flush(&mut self) {
        if !self.out.is_empty() {
            if self.breaks > 0 {
                self.out.extend(std::iter::repeat_n('\n', self.breaks));
            } else if self.space && !self.out.ends_with([' ', '\n']) {
                self.out.push(' ');
            }
        }
        self.breaks = 0;
        self.space = false;
        self.out.push_str(&std::mem::take(&mut self.prefix));
    }

    fn text(&mut self, text: &str) {
        if self.skipping.is_some() {
            return;
        }
        if self.in_title {
            self.title.push_str(text);
            return;
        }
        if self.pre > 0 {
            if !text.is_empty() {
                self.flush();
                self.out.push_str(text);
            }
            return;
        }
        if text.starts_with(char::is_whitespace) {
            self.space = true;
        }
        for word in text.split_whitespace() {
            self.flush();
            self.out.push_str(word);
            self.space = true;
        }
        if !text.ends_with(char::is_whitespace) && !text.is_empty() {
            self.space = false;
        }
    }

    fn close_link(&mut self) {
        if let Some((href, start)) = self.link.take()
            && self.out.len() > start
        {
            self.out.push_str(&format!(" ({href})"));
        }
    }

    fn tag(&mut self, tag: &Tag) -> Option<RawKind> {
        let name: &str = &tag.name;
        let start = tag.kind == TagKind::StartTag;

        if let Some((skipped, depth)) = &mut self.skipping {
            if name == skipped {
                if start {
                    *depth += 1;
                } else {
                    *depth -= 1;
                }
                if *depth == 0 {
                    self.skipping = None;
                }
            }
            return None;
        }
        if start && !(tag.self_closing && name == "svg") {
            let raw = match name {
                "script" => Some(RawKind::ScriptData),
                "style" | "noscript" => Some(RawKind::Rawtext),
                _ => None,
            };
            if raw.is_some() || matches!(name, "svg" | "template") {
                self.skipping = Some((name.to_string(), 1));
                return raw;
            }
        }

        match name {
            "title" => {
                self.in_title = start;
                return start.then_some(RawKind::Rcdata);
            }
            "textarea" => {
                self.block(1);
                return start.then_some(RawKind::Rcdata);
            }
            "br" => self.breaks = (self.breaks + 1).min(2),
            "hr" if start => {
                self.block(2);
                self.flush();
                self.out.push_str("---");
                self.block(2);
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.block(2);
                self.prefix.clear();
                if start {
                    let level = usize::from(name.as_bytes()[1] - b'0');
                    self.prefix = format!("{} ", "#".repeat(level));
                }
            }
            "ul" | "ol" => {
                self.block(if self.lists.is_empty() { 2 } else { 1 });
                if start {
                    self.lists.push((name == "ol").then_some(1));
                } else {
                    self.lists.pop();
                    self.block(if self.lists.is_empty() { 2 } else { 1 });
                }
            }
            "li" => {
                self.block(1);
                self.prefix.clear();
                if start {
                    let indent = "  ".repeat(self.lists.len().saturating_sub(1).min(8));
                    self.prefix = match self.lists.last_mut() {
                        Some(Some(number)) => {
                            let marker = format!("{indent}{number}. ");
                            *number += 1;
                            marker
                        }
                        _ => format!("{indent}- "),
                    };
                }
            }
            "pre" => {
                if start {
                    self.block(2);
                    self.flush();
                    self.out.push_str("```\n");
                    self.pre += 1;
                } else if self.pre > 0 {
                    self.pre -= 1;
                    self.out.push_str(if self.out.ends_with('\n') {
                        "```"
                    } else {
                        "\n```"
                    });
                    self.block(2);
                }
            }
            "td" | "th" if !start => {
                self.space = true;
                self.text("|");
                self.space = true;
            }
            "img" if start => {
                if let Some(alt) = attribute(tag, "alt") {
                    let alt = alt.split_whitespace().collect::<Vec<_>>().join(" ");
                    if !alt.is_empty() {
                        self.space = true;
                        self.text(&format!("[image: {alt}]"));
                        self.space = true;
                    }
                }
            }
            "a" => {
                self.close_link();
                if start
                    && let Some(href) = attribute(tag, "href")
                    && let Some(address) = safe_address(href)
                {
                    self.link = Some((address, self.out.len()));
                }
            }
            "p" | "blockquote" | "table" | "section" | "article" => self.block(2),
            "div" | "tr" | "header" | "footer" | "main" | "nav" | "aside" | "form" | "fieldset"
            | "figure" | "figcaption" | "dl" | "dt" | "dd" | "option" | "button" | "label"
            | "address" | "details" | "summary" | "body" | "caption" => self.block(1),
            _ => {}
        }
        None
    }
}

fn attribute<'a>(tag: &'a Tag, name: &str) -> Option<&'a str> {
    tag.attrs
        .iter()
        .find(|attribute| &*attribute.name.local == name)
        .map(|attribute| &*attribute.value)
}

impl TokenSink for MarkdownSink {
    type Handle = ();

    fn process_token(&self, token: Token, _line: u64) -> TokenSinkResult<()> {
        let mut writer = self.0.borrow_mut();
        match token {
            Token::CharacterTokens(text) => writer.text(&text),
            Token::TagToken(tag) => {
                if let Some(kind) = writer.tag(&tag) {
                    return TokenSinkResult::RawData(kind);
                }
            }
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    enum Value {
        Data(Vec<u8>),
        Text(&'static str),
        Array(Vec<Value>),
        Dict(Vec<(&'static str, Value)>),
    }

    fn marker(kind: u8, len: usize) -> Vec<u8> {
        if len < 15 {
            return vec![(kind << 4) | len as u8];
        }
        let mut bytes = vec![(kind << 4) | 0xF, 0x12];
        bytes.extend((len as u32).to_be_bytes());
        bytes
    }

    /// Adds a value's objects and returns its number.
    fn add(value: Value, objects: &mut Vec<Vec<u8>>) -> u16 {
        let bytes = match value {
            Value::Data(data) => [marker(DATA, data.len()), data].concat(),
            Value::Text(text) if text.is_ascii() => {
                [marker(ASCII, text.len()), text.as_bytes().to_vec()].concat()
            }
            Value::Text(text) => {
                let units: Vec<u16> = text.encode_utf16().collect();
                let mut bytes = marker(UTF16, units.len());
                bytes.extend(units.iter().flat_map(|unit| unit.to_be_bytes()));
                bytes
            }
            Value::Array(items) => {
                let mut bytes = marker(ARRAY, items.len());
                for item in items {
                    bytes.extend(add(item, objects).to_be_bytes());
                }
                bytes
            }
            Value::Dict(entries) => {
                let mut bytes = marker(DICT, entries.len());
                let mut values = Vec::new();
                for (key, value) in entries {
                    bytes.extend(add(Value::Text(key), objects).to_be_bytes());
                    values.extend(add(value, objects).to_be_bytes());
                }
                bytes.extend(values);
                bytes
            }
        };
        objects.push(bytes);
        (objects.len() - 1) as u16
    }

    fn encode(value: Value) -> Vec<u8> {
        let mut objects = Vec::new();
        let top = add(value, &mut objects);
        let mut file = b"bplist00".to_vec();
        let mut table = Vec::new();
        for object in &objects {
            table.extend((file.len() as u32).to_be_bytes());
            file.extend(object);
        }
        let table_at = file.len() as u64;
        file.extend(table);
        file.extend([0, 0, 0, 0, 0, 0, 4, 2]);
        file.extend((objects.len() as u64).to_be_bytes());
        file.extend(u64::from(top).to_be_bytes());
        file.extend(table_at.to_be_bytes());
        file
    }

    fn resource(data: &[u8], mime: &'static str, encoding: &'static str) -> Value {
        Value::Dict(vec![
            ("WebResourceData", Value::Data(data.to_vec())),
            ("WebResourceMIMEType", Value::Text(mime)),
            ("WebResourceTextEncodingName", Value::Text(encoding)),
            ("WebResourceURL", Value::Text("https://example.com/頁")),
        ])
    }

    fn page(html: &str) -> Vec<u8> {
        encode(Value::Dict(vec![(
            "WebMainResource",
            resource(html.as_bytes(), "text/html", "UTF-8"),
        )]))
    }

    fn body(html: &str) -> String {
        html_to_markdown(html).1
    }

    #[test]
    fn page_becomes_readable_text_without_scripts_or_other_files() {
        let archive = encode(Value::Dict(vec![
            (
                "WebSubresources",
                Value::Array(vec![resource(b"SECRET_JS", "text/javascript", "UTF-8")]),
            ),
            (
                "WebMainResource",
                resource(
                    "<title>遊戲 &amp; 對話</title><style>b{}</style><script>if (a<b) x('</div>')</script>\
                     <noscript><p>off</p></noscript><h2>開始</h2><p>你好，\n <b>勇者</b>！</p>\
                     <svg><text>icon</text></svg><p>下一段</p>"
                        .as_bytes(),
                    "text/html",
                    "UTF-8",
                ),
            ),
        ]));
        assert_eq!(
            to_markdown(&archive).unwrap(),
            "# 遊戲 & 對話\n\nSource: https://example.com/%E9%A0%81\n\n## 開始\n\n你好， 勇者！\n\n下一段\n"
        );
    }

    #[test]
    fn addresses_never_carry_a_login() {
        let long = "a".repeat(65);
        for (address, expected) in [
            (
                "https://a.b/play?game=fb49-58#access_token=SECRET&refresh_token=SECRET"
                    .to_string(),
                Some("https://a.b/play?game=fb49-58"),
            ),
            (
                format!("https://me:SECRET@a.b/?code=SECRET&X-Amz-Signature=SECRET&x={long}"),
                Some("https://a.b/"),
            ),
            ("file:///Users/me/page.html".to_string(), None),
            ("javascript:alert(1)".to_string(), None),
            ("#top".to_string(), None),
        ] {
            assert_eq!(safe_address(&address).as_deref(), expected, "{address}");
        }
        assert_eq!(
            body(r##"<a href="https://a.b/c?token=SECRET#t=SECRET">open</a>"##),
            "open (https://a.b/c)"
        );
    }

    #[test]
    fn lists_links_tables_and_code_stay_readable() {
        assert_eq!(
            body("<ul><li>a<ol><li>b</li><li>c</li></ol></li><li>d</li></ul>"),
            "- a\n  1. b\n  2. c\n- d"
        );
        assert_eq!(
            body(r##"See <a href="https://a.b/c">this</a>, <a href="#x">that</a>."##),
            "See this (https://a.b/c), that."
        );
        assert_eq!(
            body("<table><tr><td>a</td><td>b</td></tr><tr><td>c</td></tr></table>"),
            "a | b |\nc |"
        );
        assert_eq!(
            body("<p>x</p><pre>a\n  b</pre><p>y<br>z</p>"),
            "x\n\n```\na\n  b\n```\n\ny\nz"
        );
        assert_eq!(body(r#"<img alt="a map"><img>"#), "[image: a map]");
    }

    #[test]
    fn page_text_follows_its_own_encoding() {
        let (big5, _, _) = encoding_rs::BIG5.encode("<p>繁體中文</p>");
        let archive = encode(Value::Dict(vec![(
            "WebMainResource",
            resource(&big5, "text/html", "Big5"),
        )]));
        assert!(to_markdown(&archive).unwrap().ends_with("繁體中文\n"));
    }

    #[test]
    fn frames_are_included_and_a_broken_one_is_skipped() {
        let frame = Value::Dict(vec![(
            "WebMainResource",
            resource(b"inside", "text/plain", "UTF-8"),
        )]);
        let archive = encode(Value::Dict(vec![
            (
                "WebMainResource",
                resource(b"<p>outside</p>", "text/html", "UTF-8"),
            ),
            (
                "WebSubframeArchives",
                Value::Array(vec![Value::Text("broken"), frame]),
            ),
        ]));
        let text = to_markdown(&archive).unwrap();
        assert!(text.contains("outside\n\n---\n\nFrame: "), "{text}");
        assert!(text.ends_with("inside\n"), "{text}");
    }

    #[test]
    fn unreadable_files_are_refused() {
        assert_eq!(to_markdown(b""), Err(WebArchiveError::Invalid));
        assert_eq!(to_markdown(b"<html>"), Err(WebArchiveError::Invalid));
        assert_eq!(
            to_markdown(&encode(Value::Dict(vec![]))),
            Err(WebArchiveError::Invalid)
        );
        assert_eq!(
            to_markdown(&page("<script>x</script>")),
            Err(WebArchiveError::NoText)
        );
        let image = encode(Value::Dict(vec![(
            "WebMainResource",
            resource(b"\x89PNG", "image/png", ""),
        )]));
        assert_eq!(to_markdown(&image), Err(WebArchiveError::NoText));
    }

    /// A frame list that holds the archive itself must still end.
    #[test]
    fn an_archive_inside_itself_ends() {
        let mut archive = encode(Value::Dict(vec![
            (
                "WebSubframeArchives",
                Value::Array(vec![Value::Text("x"), Value::Text("y")]),
            ),
            ("WebMainResource", resource(b"hi", "text/plain", "UTF-8")),
        ]));
        let plist = Plist::parse(&archive).unwrap();
        let (top, frames) = (
            plist.top as u16,
            plist.get(plist.top, "WebSubframeArchives"),
        );
        let (_, _, at) = plist.object(frames.unwrap()).unwrap();
        archive[at..at + 2].copy_from_slice(&top.to_be_bytes());
        archive[at + 2..at + 4].copy_from_slice(&top.to_be_bytes());
        let text = to_markdown(&archive).unwrap();
        assert_eq!(text.matches("hi").count(), MAX_PAGES);
    }

    /// No damage to any byte, or cut at any length, may crash the reader.
    #[test]
    fn damaged_files_never_crash() {
        let archive = page("<p>text &amp; more</p>");
        for len in 0..archive.len() {
            let _ = to_markdown(&archive[..len]);
        }
        for at in 0..archive.len() {
            for value in [0, 0x0F, 0x1F, 0x7F, 0xAF, 0xDF, 0xFF] {
                let mut damaged = archive.clone();
                damaged[at] = value;
                let _ = to_markdown(&damaged);
            }
        }
    }

    #[test]
    fn very_deep_pages_are_read() {
        let html = format!(
            "{}deep{}",
            "<div>".repeat(200_000),
            "</div>".repeat(200_000)
        );
        assert_eq!(body(&html), "deep");
    }

    /// `WEBARCHIVE_SAMPLE=<file> cargo test -p services webarchive -- --ignored --nocapture`
    #[test]
    #[ignore = "reads the file named in WEBARCHIVE_SAMPLE"]
    fn sample_file() {
        let path = std::env::var("WEBARCHIVE_SAMPLE").expect("WEBARCHIVE_SAMPLE");
        let started = std::time::Instant::now();
        let text = to_markdown(&std::fs::read(path).unwrap()).unwrap();
        println!("[{} chars, {:?}]", text.chars().count(), started.elapsed());
        if let Ok(out) = std::env::var("WEBARCHIVE_OUT") {
            std::fs::write(out, text).unwrap();
        }
    }
}
