//! Turns a Safari web archive (`.webarchive`) into text a member can read.
//!
//! The file is a binary property list holding the page plus every script,
//! image and font it loaded. Only the page (and the frames inside it) is read,
//! straight from its place in the file, so the rest is never copied or decoded
//! and a crafted file cannot make it grow.

use std::{cell::RefCell, collections::HashSet};

use html5ever::{
    tendril::StrTendril,
    tokenizer::{
        BufferQueue, Tag, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, states::RawKind,
    },
};
use once_cell::sync::Lazy;
use regex::{Captures, Regex};
use thiserror::Error;

use super::brain_redact;

pub const EXTENSION: &str = ".webarchive";

/// Pages read from one archive: the main one and its frames.
const MAX_PAGES: usize = 20;
/// Frames nested deeper than this are left out.
const MAX_FRAME_DEPTH: usize = 4;
/// Frame list entries looked at in one archive, readable or not.
const MAX_FRAME_ENTRIES: usize = 1_000;
/// Page bytes decoded from one archive. A crafted file can point many frames
/// at the same bytes, so the upload limit alone does not bound the work.
const MAX_DECODED: usize = 32 * 1024 * 1024;
/// Text made from one archive.
const MAX_TEXT: usize = 8 * 1024 * 1024;
/// Longer names, types and addresses are treated as missing.
const MAX_FIELD: usize = 64 * 1024;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum WebArchiveError {
    #[error("This .webarchive file is damaged or is not a Safari web archive.")]
    Invalid,
    #[error("This .webarchive file has no text to read.")]
    NoText,
    #[error("This .webarchive file holds too much text to read.")]
    TooLarge,
}

pub fn is_web_archive(filename: &str) -> bool {
    filename.to_ascii_lowercase().ends_with(EXTENSION)
}

/// The page's text as Markdown, with its title and address first. Logins are
/// taken out where they can be recognised; other private text stays.
pub fn to_markdown(data: &[u8]) -> Result<String, WebArchiveError> {
    let plist = Plist::parse(data).ok_or(WebArchiveError::Invalid)?;
    let mut reader = Reader {
        plist: &plist,
        seen: HashSet::new(),
        pages: 0,
        entries: 0,
        decoded: 0,
        left_out: false,
        out: String::new(),
    };
    reader.read(plist.top, 0)?;
    if reader.out.is_empty() {
        return Err(WebArchiveError::NoText);
    }
    let mut out = without_logins(&reader.out);
    if reader.left_out {
        out.push_str("\n\n---\n\n(More frames of this page were left out.)");
    }
    out.push('\n');
    // Addresses and the marks left in place of logins can make it longer.
    if out.len() > MAX_TEXT {
        return Err(WebArchiveError::TooLarge);
    }
    Ok(out)
}

struct Reader<'a> {
    plist: &'a Plist<'a>,
    /// Archives already read, so one listed again is not repeated.
    seen: HashSet<usize>,
    pages: usize,
    entries: usize,
    decoded: usize,
    /// Some frames were over a limit.
    left_out: bool,
    out: String,
}

impl Reader<'_> {
    /// `Invalid` if this archive cannot be read; a broken frame is skipped.
    fn read(&mut self, archive: usize, depth: usize) -> Result<(), WebArchiveError> {
        let plist = self.plist;
        if !self.seen.insert(archive) {
            return Ok(());
        }
        let main = plist
            .get(archive, "WebMainResource")
            .ok_or(WebArchiveError::Invalid)?;
        let data = plist
            .get(main, "WebResourceData")
            .and_then(|object| plist.data(object))
            .ok_or(WebArchiveError::Invalid)?;
        let field = |key| plist.get(main, key).and_then(|object| plist.string(object));
        let mime = field("WebResourceMIMEType")
            .unwrap_or_default()
            .to_ascii_lowercase();

        let html = matches!(mime.as_str(), "text/html" | "application/xhtml+xml" | "");
        if html || mime.starts_with("text/") {
            self.decoded = self.decoded.saturating_add(data.len());
            if self.decoded > MAX_DECODED {
                return Err(WebArchiveError::TooLarge);
            }
            let encoding = field("WebResourceTextEncodingName")
                .and_then(|label| encoding_rs::Encoding::for_label(label.as_bytes()))
                .unwrap_or(encoding_rs::UTF_8);
            let content = encoding.decode(data).0;
            let (title, text) = if html {
                html_to_markdown(&content)?
            } else {
                (String::new(), content.trim().to_string())
            };
            let url = field("WebResourceURL").and_then(|url| safe_address(&url));
            self.add(&title, url.as_deref(), &text)?;
        }
        self.pages += 1;

        let Some(frames) = plist.get(archive, "WebSubframeArchives") else {
            return Ok(());
        };
        for index in 0..plist.len(frames) {
            if depth >= MAX_FRAME_DEPTH
                || self.pages >= MAX_PAGES
                || self.entries >= MAX_FRAME_ENTRIES
            {
                self.left_out = true;
                break;
            }
            self.entries += 1;
            if let Some(frame) = plist.item(frames, index)
                && let Err(WebArchiveError::TooLarge) = self.read(frame, depth + 1)
            {
                return Err(WebArchiveError::TooLarge);
            }
        }
        Ok(())
    }

    fn add(&mut self, title: &str, url: Option<&str>, text: &str) -> Result<(), WebArchiveError> {
        if text.is_empty() {
            return Ok(());
        }
        if self.out.len() + title.len() + text.len() > MAX_TEXT {
            return Err(WebArchiveError::TooLarge);
        }
        if !self.out.is_empty() {
            self.out.push_str("\n\n---\n\n");
        }
        if !title.is_empty() {
            self.out.push_str(&format!("# {title}\n\n"));
        }
        if let Some(url) = url {
            let label = if self.pages == 0 { "Source" } else { "Frame" };
            self.out.push_str(&format!("{label}: {url}\n\n"));
        }
        self.out.push_str(text);
        Ok(())
    }
}

/// A web address without what could sign someone in. A page saved right after a
/// login keeps its tokens in the address (`#access_token=…`), and every member
/// of the chat reads this text.
fn safe_address(address: &str) -> Option<String> {
    /// Query names that only say which page it is. Any other may sign someone
    /// in (`ticket`, `code`, a signature…), so it is dropped. Free text such as
    /// a search is dropped too: it can hold anything, even another address.
    const PAGE_PARAMETERS: [&str; 11] = [
        "id", "v", "p", "page", "lang", "hl", "list", "tab", "category", "sort", "game",
    ];
    /// A number, a word or an id, up to a UUID's length or a little more.
    fn names_a_page(value: &str) -> bool {
        (1..=40).contains(&value.len())
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    }
    if address.len() > MAX_FIELD {
        return None;
    }
    let mut url = url::Url::parse(address.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    url.set_username("").ok()?;
    url.set_password(None).ok()?;
    url.set_fragment(None);
    let kept: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(name, value)| PAGE_PARAMETERS.contains(&name.as_ref()) && names_a_page(value))
        .map(|(name, value)| (name.into_owned(), value.into_owned()))
        .collect();
    url.set_query(None);
    if !kept.is_empty() {
        url.query_pairs_mut().extend_pairs(kept);
    }
    Some(url.into())
}

/// ASCII only, so text written right after an address is not taken with it.
static ADDRESS_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\bhttps?://[!#-;=?-~]+").expect("valid address regex"));

/// `access_token=…` anywhere, and any secret-like name inside an address. The
/// marks around the name may be percent-encoded, once or more (`%3D`, `%253D`).
static LOGIN_PARAMETER_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(concat!(
        r"(?i)((?:[\w.\-]*(?:token|secret|password|passwd|ticket|jwt)[\w.\-]*",
        r"|(?:[?&#;]|%(?:25)*(?:3F|26|23|3B))",
        r"[\w.\-]*(?:key|pass|pwd|auth|code|sig|session|sid|credential|otp)[\w.\-]*)",
        r"(?:=|%(?:25)*3D))",
        r"[^\s&#]+",
    ))
    .expect("valid login parameter regex")
});

/// Page text with the logins in it taken out: in the addresses it shows, in
/// loose `name=value` pairs, and in the key formats Brain Recall knows.
fn without_logins(text: &str) -> String {
    let text = ADDRESS_RE.replace_all(text, |found: &Captures<'_>| {
        let found = &found[0];
        let address =
            found.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '}', '\'', '*']);
        if !address.contains(['?', '#', '@']) {
            return found.to_string();
        }
        let safe = safe_address(address).unwrap_or_else(|| "[address left out]".to_string());
        format!("{safe}{}", &found[address.len()..])
    });
    let text = LOGIN_PARAMETER_RE.replace_all(&text, "${1}[REDACTED:login]");
    brain_redact::redact(&text).0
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
        if len > MAX_FIELD {
            return None;
        }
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
fn html_to_markdown(html: &str) -> Result<(String, String), WebArchiveError> {
    let input = BufferQueue::default();
    input.push_back(StrTendril::from_slice(html));
    let tokenizer = Tokenizer::new(MarkdownSink::default(), Default::default());
    // The sink never asks to pause, so one call reads everything.
    let _ = tokenizer.feed(&input);
    tokenizer.end();
    let writer = tokenizer.sink.0.into_inner();
    if writer.full() {
        return Err(WebArchiveError::TooLarge);
    }
    Ok((
        writer
            .title
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
        writer.out.trim().to_string(),
    ))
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

/// Page tags that end an `<svg>` left open, as they do in a browser.
fn ends_svg(name: &str) -> bool {
    const TAGS: [&str; 27] = [
        "p",
        "div",
        "span",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "ul",
        "ol",
        "li",
        "dl",
        "dt",
        "dd",
        "table",
        "pre",
        "blockquote",
        "br",
        "hr",
        "img",
        "body",
        "main",
        "section",
        "article",
        "button",
        "nav",
    ];
    TAGS.contains(&name)
}

impl Writer {
    /// Over the limit: nothing more is written and the page is refused.
    fn full(&self) -> bool {
        self.out.len() + self.title.len() > MAX_TEXT
    }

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

        let raw = match name {
            "script" if start => Some(RawKind::ScriptData),
            "style" | "noscript" if start => Some(RawKind::Rawtext),
            _ => None,
        };
        // Only an svg closes itself with `/>`.
        let opens = start && !(tag.self_closing && name == "svg");

        if self
            .skipping
            .as_ref()
            .is_some_and(|(skipped, _)| skipped == "svg")
            && ends_svg(name)
        {
            self.skipping = None;
        }
        if let Some((skipped, depth)) = &mut self.skipping {
            // `</template>` inside a template's script is not its end.
            let raw = raw.filter(|_| skipped == "template");
            if name == skipped {
                if opens {
                    *depth += 1;
                } else if !start {
                    *depth -= 1;
                }
                if *depth == 0 {
                    self.skipping = None;
                }
            }
            return raw;
        }
        if opens {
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
                    // Deeper lists share the last one's numbering.
                    if self.lists.len() < 64 {
                        self.lists.push((name == "ol").then_some(1));
                    }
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
        if writer.full() {
            return TokenSinkResult::Continue;
        }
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

    fn frame(text: &str, mime: &'static str) -> Value {
        Value::Dict(vec![(
            "WebMainResource",
            resource(text.as_bytes(), mime, "UTF-8"),
        )])
    }

    fn with_frames(html: &str, frames: Vec<Value>) -> Vec<u8> {
        encode(Value::Dict(vec![
            (
                "WebMainResource",
                resource(html.as_bytes(), "text/html", "UTF-8"),
            ),
            ("WebSubframeArchives", Value::Array(frames)),
        ]))
    }

    fn body(html: &str) -> String {
        html_to_markdown(html).unwrap().1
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
                format!("https://me:SECRET@a.b/?code=SECRET&ticket=SECRET&state=SECRET&id={long}"),
                Some("https://a.b/"),
            ),
            // Hidden, encoded, in the value of a harmless-looking parameter.
            (
                "https://a.b/?q=access_token%3DSECRET&id=access_token%3DSECRET&page=a%253DSECRET&v=7"
                    .to_string(),
                Some("https://a.b/?v=7"),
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

    /// Title, body, image text, links, code and plain-text frames.
    #[test]
    fn no_part_of_the_page_keeps_a_recognisable_login() {
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.abcdefghijklmnop";
        let archive = with_frames(
            &format!(
                r##"<title>Back https://a.b/#access_token=SECRET1</title>
                <p>Go to https://a.b/cb?ticket=SECRET2, or (https://a.b/x?id=7&code=SECRET3).</p>
                <p>#access_token=SECRET4&refresh_token=SECRET5 then /cb?sid=SECRET6 end</p>
                <p>https://me:SECRET7@a.b/p 與 https://a.b/頁?ticket=SECRET8 完</p>
                <img alt="https://a.b/i?sig=SECRET9"><a href="https://a.b/l?ticket=SECRET10">link</a>
                <pre>{jwt}</pre><p>access_<b>token</b>=SECRET11 last</p>
                <p>https://a.b/?q=access_token%3DSECRET13 and https://a.b/r/access_token%3DSECRET14</p>
                <p>/cb%3Fcode%3DSECRET15 or id_token%253DSECRET16 done</p>
                <a href="https://a.b/s?q=access_token%3DSECRET17">search</a>"##
            ),
            vec![frame(
                "see https://a.b/f#id_token=SECRET12 ok",
                "text/plain",
            )],
        );
        let text = to_markdown(&archive).unwrap();
        assert!(!text.contains("SECRET"), "{text}");
        assert!(!text.contains("eyJ"), "{text}");
        for kept in [
            "# Back https://a.b/\n",
            "Go to https://a.b/cb, or (https://a.b/x?id=7).",
            " end",
            "與 https://a.b/頁",
            " 完",
            "link (https://a.b/l)",
            " last",
            "see https://a.b/f ok",
            "https://a.b/ and https://a.b/r/",
            " done",
            "search (https://a.b/s)",
        ] {
            assert!(text.contains(kept), "{kept}: {text}");
        }
    }

    #[test]
    fn ordinary_text_is_not_changed() {
        let text =
            "Read https://a.b/c, https://a.b/d(e). 密碼學 code = 5; a?b:c 5% @all #tag token 數量";
        assert_eq!(without_logins(text), text);
    }

    #[test]
    fn text_after_a_skipped_part_is_kept() {
        for (html, expected) in [
            ("<svg><svg/></svg><p>END</p>", "END"),
            ("<svg><svg><text>x</text></svg>y</svg>END", "END"),
            ("<svg/>END", "END"),
            ("<svg><path><text>x</text><p>END</p>", "END"),
            ("<div><svg><text>x</text></div>END", "END"),
            ("<template><template/>x</template>y</template>END", "END"),
            (
                "<template><script>'</template>'</script>x</template>END",
                "END",
            ),
            ("<script>'<svg>'</script>END", "END"),
            // Left open, these hide the rest in a browser too.
            ("<p>START</p><template>x<p>y", "START"),
            ("<p>START</p><script>x<p>y", "START"),
        ] {
            assert_eq!(body(html), expected, "{html}");
        }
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
        let archive = with_frames(
            "<p>outside</p>",
            vec![Value::Text("broken"), frame("inside", "text/plain")],
        );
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
        assert_eq!(text.matches("hi").count(), 1);
    }

    #[test]
    fn too_much_text_is_refused() {
        let half = "a".repeat(MAX_TEXT / 2 + 1);
        assert!(to_markdown(&page(&half)).is_ok());
        assert_eq!(
            to_markdown(&page(&format!("{half}<p>{half}"))),
            Err(WebArchiveError::TooLarge)
        );
        // Also when it is spread over frames.
        assert_eq!(
            to_markdown(&with_frames(&half, vec![frame(&half, "text/plain")])),
            Err(WebArchiveError::TooLarge)
        );
        // Also when only the marks put in place of logins make it too long.
        let logins = "token=x ".repeat(MAX_TEXT / 16);
        assert_eq!(to_markdown(&page(&logins)), Err(WebArchiveError::TooLarge));
        // Pages without text still count as work.
        let script = format!("<script>{}</script>", "a".repeat(MAX_DECODED / 2));
        assert_eq!(
            to_markdown(&with_frames(&script, vec![frame(&script, "text/html")])),
            Err(WebArchiveError::TooLarge)
        );
    }

    #[test]
    fn frames_over_the_limits_are_left_out_and_said_so() {
        let note = "(More frames of this page were left out.)\n";
        let many = (0..MAX_PAGES + 5)
            .map(|_| frame("inside", "text/plain"))
            .collect();
        let text = to_markdown(&with_frames("main", many)).unwrap();
        assert_eq!(text.matches("inside").count(), MAX_PAGES - 1);
        assert!(text.ends_with(note), "{text}");

        let mut broken: Vec<Value> = (0..MAX_FRAME_ENTRIES).map(|_| Value::Text("x")).collect();
        broken.push(frame("inside", "text/plain"));
        let text = to_markdown(&with_frames("main", broken)).unwrap();
        assert!(!text.contains("inside"));
        assert!(text.ends_with(note), "{text}");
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
