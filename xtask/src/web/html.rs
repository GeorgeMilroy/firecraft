//! A small HTML tokenizer for the page of the web build, and the shape of its `<head>`.
//!
//! The page is FireCraft's own `index.html` after Trunk has filled it in, so this is not a general
//! HTML parser. It reads what such a page holds the way a browser's tokenizer does (WHATWG HTML,
//! section 13.2.5): the doctype, comments, start and end tags with their attributes in any case,
//! quoted or not, the text of raw-text elements (`script`, `style`, `iframe`) and of `title` and
//! `textarea`. Wherever a browser would read something differently from the plain reading (a
//! comment closed by `--!>` or `<!-->`, a script holding `<!--`, an attribute value with a
//! character reference it does not know, a `noscript`, `template` or foreign element, a bogus
//! comment), it refuses the page rather than guessing.
//!
//! Where the standard and Rust's library differ, the standard's definition is written out here:
//! whitespace is HTML's five characters ([`is_html_whitespace`]; Rust's `str::trim` and
//! `char::is_whitespace` also take the vertical tab, the no-break space and others), names are
//! lower-cased in ASCII only, as HTML does, and a numeric character reference is read digit by
//! digit as the tokenizer reads it, never by Rust's integer parsers alone, which also take a sign
//! ([`decode`]). The page the build writes holds no character reference in any attribute, and
//! [`Element::referenced`] lets the build refuse one wherever it matters.
//!
//! [`read`] then gives the elements of the `<head>` in order, which must be written out with an
//! explicit `<html>`, `<head>` and `<body>` and hold only `meta`, `title`, `style`, `script` and
//! `link` elements: anything else would make a browser end the head early, and an element placed
//! after that point (such as a policy) would be read elsewhere.

use std::ops::Range;

/// An attribute's name, in lower case, and its value with character references decoded; an
/// attribute written without a value has `None`.
pub type Attribute = (String, Option<String>);

/// One element's start tag, and for a raw-text element its text and end tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    /// The tag name, in lower case.
    pub name: String,
    pub attributes: Vec<Attribute>,
    /// The byte offset of the `<` of the start tag.
    pub start: usize,
    /// The byte offset just past the `>` of the start tag.
    pub end: usize,
    /// For `script`, `style`, `iframe`, `title` and `textarea`: the text up to the end tag.
    pub text: Option<Range<usize>>,
    /// Just past the end tag of a raw-text element; [`Element::end`] for any other.
    pub close: usize,
    /// The names of the attributes whose value, as written, holds a character reference.
    pub referenced: Vec<String>,
}

impl Element {
    /// The value of the attribute `name`; `Some("")` for an attribute written without a value.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_deref().unwrap_or(""))
    }

    pub fn has(&self, name: &str) -> bool {
        self.attributes.iter().any(|(key, _)| key == name)
    }

    /// The text of a raw-text element, or `""`.
    pub fn text_in<'a>(&self, page: &'a str) -> &'a str {
        self.text
            .clone()
            .and_then(|range| page.get(range))
            .unwrap_or("")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token {
    Doctype(Range<usize>),
    Comment(Range<usize>),
    Text(Range<usize>),
    Start(Element),
    End { name: String, span: Range<usize> },
}

/// Elements whose content is text up to their end tag.
const RAW_TEXT: &[&str] = &["script", "style", "iframe", "title", "textarea"];
/// Elements whose content a browser reads by other rules (or differently with scripting on and
/// off), or that change how the rest of the page is read: refused.
const REFUSED: &[&str] = &[
    "noscript",
    "template",
    "svg",
    "math",
    "plaintext",
    "xmp",
    "noembed",
    "noframes",
    "frameset",
    "base",
];
/// The elements the head may hold.
const HEAD: &[&str] = &["meta", "title", "style", "script", "link"];

/// HTML's whitespace (WHATWG HTML, "ASCII whitespace"): tab, line feed, form feed, carriage
/// return and space. Rust's `char::is_ascii_whitespace` is the same set (it leaves out the
/// vertical tab, as HTML does); `str::trim` and `char::is_whitespace` are not, and are not used.
fn is_html_whitespace(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\x0C' | '\r' | ' ')
}

/// `text` without HTML whitespace at either end.
fn trim_html(text: &str) -> &str {
    text.trim_matches(is_html_whitespace)
}

/// Where `offset` is, for messages: the line and the column, counted from 1.
fn at(page: &str, offset: usize) -> String {
    let before = page.get(..offset).unwrap_or(page);
    let line = before.matches('\n').count().saturating_add(1);
    let column = before
        .rsplit('\n')
        .next()
        .map_or(0, |last| last.chars().count())
        .saturating_add(1);
    format!("line {line}, column {column}")
}

/// Reads the page into tokens.
pub fn tokenize(page: &str) -> Result<Vec<Token>, String> {
    if let Some(offset) = page.find('\r') {
        return Err(format!(
            "the page holds a carriage return at {}: the hashes of its inline script and style are \
             taken over the bytes as written, so the page must use line feeds only",
            at(page, offset)
        ));
    }
    if let Some(offset) = page.find('\0') {
        return Err(format!(
            "the page holds a NUL character at {}",
            at(page, offset)
        ));
    }
    let bytes = page.as_bytes();
    let mut tokens = Vec::new();
    let mut text_from = 0_usize;
    let mut i = 0_usize;
    while let Some(offset) = page.get(i..).and_then(|rest| rest.find('<')) {
        let lt = i.saturating_add(offset);
        let next = bytes.get(lt.saturating_add(1)).copied();
        let token = match next {
            Some(b'!') => Some(markup_declaration(page, lt)?),
            Some(b'?') => {
                return Err(format!(
                    "`<?` at {} starts a bogus comment, which this reading refuses",
                    at(page, lt)
                ));
            }
            Some(b'/') => Some(end_tag(page, lt)?),
            Some(c) if c.is_ascii_alphabetic() => Some(start_tag(page, lt)?),
            // A `<` that starts no tag is text.
            _ => None,
        };
        let Some(token) = token else {
            i = lt.saturating_add(1);
            continue;
        };
        if lt > text_from {
            tokens.push(Token::Text(text_from..lt));
        }
        let after = match &token {
            Token::Doctype(span) | Token::Comment(span) => span.end,
            Token::End { span, .. } => span.end,
            Token::Start(element) => element.close,
            Token::Text(span) => span.end,
        };
        tokens.push(token);
        text_from = after;
        i = after;
    }
    if page.len() > text_from {
        tokens.push(Token::Text(text_from..page.len()));
    }
    Ok(tokens)
}

/// `<!DOCTYPE …>` or `<!-- … -->`; anything else after `<!` is a bogus comment and refused.
fn markup_declaration(page: &str, lt: usize) -> Result<Token, String> {
    let rest = page.get(lt..).unwrap_or("");
    if let Some(body) = rest.strip_prefix("<!--") {
        // A browser ends `<!-->` and `<!--->` at once, and a comment at `--!>` as well as `-->`.
        if body.starts_with('>') || body.starts_with("->") {
            return Err(format!("the comment at {} closes at once", at(page, lt)));
        }
        let length = body
            .find("-->")
            .ok_or_else(|| format!("the comment at {} is not closed", at(page, lt)))?;
        let inside = body.get(..length).unwrap_or("");
        if inside.contains("--!>") || inside.ends_with("--!") {
            return Err(format!(
                "the comment at {} holds `--!>`, which also ends a comment",
                at(page, lt)
            ));
        }
        let end = lt
            .saturating_add(4)
            .saturating_add(length)
            .saturating_add(3);
        return Ok(Token::Comment(lt..end));
    }
    let doctype = rest
        .get(..9)
        .is_some_and(|start| start.eq_ignore_ascii_case("<!doctype"));
    if doctype {
        let length = rest
            .find('>')
            .ok_or_else(|| format!("the doctype at {} is not closed", at(page, lt)))?;
        // Exactly `html` after HTML whitespace: with anything else (a no-break space, a vertical
        // tab) a browser reads another name or a bogus doctype and renders in quirks mode.
        let inside = rest.get(9..length).unwrap_or("");
        let name = trim_html(inside);
        let separated = inside.starts_with(is_html_whitespace);
        if !separated || !name.eq_ignore_ascii_case("html") {
            return Err(format!(
                "the doctype at {} is not `<!DOCTYPE html>`",
                at(page, lt)
            ));
        }
        return Ok(Token::Doctype(
            lt..lt.saturating_add(length).saturating_add(1),
        ));
    }
    Err(format!(
        "`<!` at {} starts a bogus comment, which this reading refuses",
        at(page, lt)
    ))
}

/// The tag name starting at `from`: up to whitespace, `/` or `>`.
fn tag_name(page: &str, from: usize) -> (String, usize) {
    let rest = page.get(from..).unwrap_or("");
    let length = rest
        .find(|c: char| is_html_whitespace(c) || c == '/' || c == '>')
        .unwrap_or(rest.len());
    (
        rest.get(..length).unwrap_or("").to_ascii_lowercase(),
        from.saturating_add(length),
    )
}

/// `</name>`, with nothing but whitespace between the name and the `>`.
fn end_tag(page: &str, lt: usize) -> Result<Token, String> {
    let name_from = lt.saturating_add(2);
    if !page
        .as_bytes()
        .get(name_from)
        .is_some_and(u8::is_ascii_alphabetic)
    {
        return Err(format!(
            "`</` at {} is not followed by a tag name, which a browser reads as a bogus comment or \
             ignores",
            at(page, lt)
        ));
    }
    let (name, after) = tag_name(page, name_from);
    let rest = page.get(after..).unwrap_or("");
    let close = rest
        .find('>')
        .ok_or_else(|| format!("the end tag at {} is not closed", at(page, lt)))?;
    if !trim_html(rest.get(..close).unwrap_or("")).is_empty() {
        return Err(format!(
            "the end tag </{name}> at {} carries more than its name",
            at(page, lt)
        ));
    }
    Ok(Token::End {
        name,
        span: lt..after.saturating_add(close).saturating_add(1),
    })
}

fn start_tag(page: &str, lt: usize) -> Result<Token, String> {
    let (name, after_name) = tag_name(page, lt.saturating_add(1));
    if REFUSED.contains(&name.as_str()) {
        return Err(format!(
            "<{name}> at {}: this reading refuses it, because a browser reads its content or the \
             rest of the page by other rules",
            at(page, lt)
        ));
    }
    let rest = page.get(after_name..).unwrap_or("");
    let (read, length) =
        attributes(rest).map_err(|problem| format!("<{name}> at {}: {problem}", at(page, lt)))?;
    let referenced = read
        .iter()
        .filter(|(_, _, referenced)| *referenced)
        .map(|(name, _, _)| name.clone())
        .collect();
    let attributes: Vec<Attribute> = read
        .into_iter()
        .map(|(name, value, _)| (name, value))
        .collect();
    for (index, (attribute, _)) in attributes.iter().enumerate() {
        if attributes
            .iter()
            .skip(index.saturating_add(1))
            .any(|(other, _)| other == attribute)
        {
            return Err(format!(
                "<{name}> at {} has the attribute {attribute} twice",
                at(page, lt)
            ));
        }
    }
    let end = after_name.saturating_add(length);
    let (text, close) = if RAW_TEXT.contains(&name.as_str()) {
        let (text, close) = raw_text(page, end, &name)?;
        (Some(text), close)
    } else {
        (None, end)
    };
    Ok(Token::Start(Element {
        name,
        attributes,
        start: lt,
        end,
        text,
        close,
        referenced,
    }))
}

/// The text of a raw-text element from `from` up to its end tag (`</name` in any case, then
/// whitespace, `/` or `>`), and the offset past the end tag.
fn raw_text(page: &str, from: usize, name: &str) -> Result<(Range<usize>, usize), String> {
    let rest = page.get(from..).unwrap_or("");
    let lower = rest.to_ascii_lowercase();
    let opening = format!("</{name}");
    let mut search = 0_usize;
    let length = loop {
        let Some(offset) = lower.get(search..).and_then(|tail| tail.find(&opening)) else {
            return Err(format!("<{name}> at {} has no end tag", at(page, from)));
        };
        let found = search.saturating_add(offset);
        let after = found.saturating_add(opening.len());
        match lower.as_bytes().get(after) {
            Some(c) if is_html_whitespace(char::from(*c)) || *c == b'/' || *c == b'>' => {
                break found;
            }
            _ => search = after,
        }
    };
    let text = rest.get(..length).unwrap_or("");
    // In a script, `<!--` switches a browser into the escaped states, where `</script>` may not
    // end the element.
    if name == "script" && text.contains("<!--") {
        return Err(format!(
            "the script at {} holds `<!--`, after which a browser may not end it where this \
             reading does",
            at(page, from)
        ));
    }
    let tail = rest.get(length..).unwrap_or("");
    let close = tail.find('>').ok_or_else(|| {
        format!(
            "the end tag of <{name}> at {} is not closed",
            at(page, from)
        )
    })?;
    let between = tail.get(opening.len()..close).unwrap_or("");
    if !trim_html(between).is_empty() {
        return Err(format!(
            "the end tag of <{name}> at {} carries more than its name",
            at(page, from)
        ));
    }
    let start = from;
    let text_end = from.saturating_add(length);
    Ok((
        start..text_end,
        text_end.saturating_add(close).saturating_add(1),
    ))
}

/// An attribute as read, and whether its value held a character reference.
type Read = (String, Option<String>, bool);

/// Reads attributes up to and including the `>` that ends the tag. Returns them and the number
/// of bytes read.
fn attributes(text: &str) -> Result<(Vec<Read>, usize), String> {
    let mut list = Vec::new();
    let mut chars = text.char_indices().peekable();
    loop {
        while chars
            .next_if(|(_, c)| is_html_whitespace(*c) || *c == '/')
            .is_some()
        {}
        let Some((at, c)) = chars.next() else {
            return Err(String::from("the tag is not closed"));
        };
        match c {
            '>' => return Ok((list, at.saturating_add(1))),
            '"' | '\'' | '=' | '<' | '`' => {
                return Err(format!(
                    "`{c}` where an attribute name starts, which a browser reads differently"
                ));
            }
            first => {
                let mut name = String::from(first);
                while let Some((_, c)) =
                    chars.next_if(|(_, c)| !is_html_whitespace(*c) && !matches!(c, '=' | '>' | '/'))
                {
                    if matches!(c, '"' | '\'' | '<') {
                        return Err(format!("`{c}` in the attribute name {name}"));
                    }
                    name.push(c);
                }
                while chars.next_if(|(_, c)| is_html_whitespace(*c)).is_some() {}
                let (value, referenced) = if chars.next_if(|(_, c)| *c == '=').is_some() {
                    while chars.next_if(|(_, c)| is_html_whitespace(*c)).is_some() {}
                    let raw = value(&mut chars)?;
                    (Some(decode(&raw)?), raw.contains('&'))
                } else {
                    (None, false)
                };
                list.push((name.to_ascii_lowercase(), value, referenced));
            }
        }
    }
}

fn value(chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>) -> Result<String, String> {
    let mut value = String::new();
    match chars.peek().map(|(_, c)| *c) {
        Some(quote @ ('"' | '\'')) => {
            chars.next();
            loop {
                match chars.next() {
                    Some((_, c)) if c == quote => return Ok(value),
                    Some((_, c)) => value.push(c),
                    None => return Err(String::from("an attribute value is not closed")),
                }
            }
        }
        Some('>') | None => Err(String::from("an attribute has `=` but no value")),
        _ => {
            while let Some((_, c)) = chars.next_if(|(_, c)| !is_html_whitespace(*c) && *c != '>') {
                if matches!(c, '"' | '\'' | '<' | '=' | '`') {
                    return Err(format!(
                        "`{c}` in an unquoted attribute value, which a browser reads differently"
                    ));
                }
                value.push(c);
            }
            Ok(value)
        }
    }
}

/// Decodes the character references of an attribute value: the five that escape markup, with
/// their `;`, and numeric ones as the HTML tokenizer's numeric character reference states read
/// them (WHATWG HTML 13.2.5.79 to 13.2.5.81): `&#`, an optional `x` or `X`, one or more ASCII
/// digits (hexadecimal after the `x`) and the `;`. Nothing else is a number here: no sign, no
/// space, no `_` (Rust's integer parsers take a leading `+`, which a browser leaves as text). A
/// reference that the browser would replace (zero, a surrogate, past U+10FFFF, a C1 control,
/// which it maps through windows-1252) or that names a control character is refused, as is any
/// other `&`, since a browser would decode some of them (even without the `;`) and this reading
/// does not know which.
fn decode(raw: &str) -> Result<String, String> {
    let mut decoded = String::new();
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        decoded.push_str(rest.get(..amp).unwrap_or(""));
        let after = rest.get(amp.saturating_add(1)..).unwrap_or("");
        let semicolon = after
            .find(';')
            .filter(|end| *end <= 10)
            .ok_or_else(|| format!("the attribute value {raw:?} holds a bare `&`"))?;
        let reference = after.get(..semicolon).unwrap_or("");
        let refused = || format!("the attribute value {raw:?} holds the reference &{reference};");
        let c = match reference {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => numeric(reference).ok_or_else(refused)?,
        };
        decoded.push(c);
        rest = after.get(semicolon.saturating_add(1)..).unwrap_or("");
    }
    decoded.push_str(rest);
    Ok(decoded)
}

/// The character of a numeric reference without its `&` and `;` (`#101`, `#x2F`), if it is one
/// that a browser decodes to itself and that is no control character.
fn numeric(reference: &str) -> Option<char> {
    let digits = reference.strip_prefix('#')?;
    let (digits, radix) = match digits.strip_prefix(['x', 'X']) {
        Some(hex) => (hex, 16),
        None => (digits, 10),
    };
    let valid = !digits.is_empty()
        && digits.chars().all(|c| {
            if radix == 16 {
                c.is_ascii_hexdigit()
            } else {
                c.is_ascii_digit()
            }
        });
    if !valid {
        return None;
    }
    // At most ten characters in all, so a number that does not fit is refused, not wrapped.
    let number = u32::from_str_radix(digits, radix).ok()?;
    if number < 0x20 || (0x7f..=0x9f).contains(&number) {
        return None;
    }
    // `None` for a surrogate and past U+10FFFF, which a browser replaces with U+FFFD.
    char::from_u32(number)
}

/// Escapes a value for a double-quoted attribute.
pub fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The page, read: its tokens, and which of them are the elements of the head.
pub struct Document {
    pub tokens: Vec<Token>,
    /// Indices into [`Document::tokens`] of the elements of the head, in order.
    pub head: Vec<usize>,
}

impl Document {
    /// Every element of the page, in order.
    pub fn elements(&self) -> impl Iterator<Item = &Element> {
        self.tokens.iter().filter_map(|token| match token {
            Token::Start(element) => Some(element),
            _ => None,
        })
    }

    /// The elements of the head, in order.
    pub fn head(&self) -> Vec<&Element> {
        self.head
            .iter()
            .filter_map(|index| match self.tokens.get(*index) {
                Some(Token::Start(element)) => Some(element),
                _ => None,
            })
            .collect()
    }
}

/// Reads the page: see the module documentation.
pub fn read(page: &str) -> Result<Document, String> {
    let tokens = tokenize(page)?;
    let mut head = Vec::new();
    // 0: before <html>, 1: before <head>, 2: in the head, 3: before <body>, 4: in the body.
    let mut stage = 0_u8;
    let mut doctype = false;
    for (index, token) in tokens.iter().enumerate() {
        let blank = |span: &Range<usize>| {
            page.get(span.clone())
                .is_some_and(|text| trim_html(text).is_empty())
        };
        match (stage, token) {
            (_, Token::Comment(_)) => {}
            (0..=3, Token::Text(span)) if blank(span) => {}
            (0, Token::Doctype(_)) if !doctype => doctype = true,
            (0, Token::Start(element)) if element.name == "html" && doctype => stage = 1,
            (1, Token::Start(element)) if element.name == "head" => stage = 2,
            (2, Token::Start(element)) if HEAD.contains(&element.name.as_str()) => {
                head.push(index);
            }
            (2, Token::End { name, .. }) if name == "head" => stage = 3,
            (3, Token::Start(element)) if element.name == "body" => stage = 4,
            (4, Token::Start(element))
                if !matches!(element.name.as_str(), "html" | "head" | "body") => {}
            (4, Token::End { .. } | Token::Text(_)) => {}
            (_, token) => {
                let (what, offset) = match token {
                    Token::Doctype(span) | Token::Comment(span) => ("a doctype", span.start),
                    Token::Text(span) => ("text", span.start),
                    Token::Start(element) => (element.name.as_str(), element.start),
                    Token::End { name, span } => (name.as_str(), span.start),
                };
                let expected = match stage {
                    0 if doctype => "<html>",
                    0 => "<!DOCTYPE html>",
                    1 => "<head>",
                    2 => "only meta, title, style, script and link elements, then </head>",
                    3 => "<body>",
                    _ => "no second html, head or body element",
                };
                return Err(format!(
                    "{what} at {}, where the page must have {expected}: this reading accepts \
                     only a page whose head a browser reads as written",
                    at(page, offset)
                ));
            }
        }
    }
    if stage < 4 {
        return Err(String::from(
            "the page ends before its <body>: it must be written with <html>, <head>, </head> \
             and <body>",
        ));
    }
    Ok(Document { tokens, head })
}

#[cfg(test)]
mod tests {
    use super::{Token, escape, read, tokenize};
    use firecraft_testkit::covers;

    fn starts(page: &str) -> Vec<String> {
        tokenize(page)
            .unwrap()
            .into_iter()
            .filter_map(|token| match token {
                Token::Start(element) => Some(element.name),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn reads_tags_and_attributes_as_a_browser_does() {
        covers!("SEC-072", "SEC-071");
        let page = "<head><link rel=\"modulepreload\" href=\"/a.js\" crossorigin \
                    integrity='sha384-x'><linkx><LINK REL=preload /As=fetch data-flag>\
                    <IFRAME SRC=//evil.example/x></IFRAME><img/src=/b.png alt=\"&quot;&#47;&#x2F;\">\
                    <script type=\"module\">go();</SCRIPT ></head>";
        let tokens = tokenize(page).unwrap();
        let elements: Vec<_> = tokens
            .iter()
            .filter_map(|token| match token {
                Token::Start(element) => Some(element),
                _ => None,
            })
            .collect();
        let names: Vec<&str> = elements.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            ["head", "link", "linkx", "link", "iframe", "img", "script"]
        );
        assert_eq!(elements[1].get("href"), Some("/a.js"));
        assert_eq!(elements[1].get("crossorigin"), Some(""));
        assert_eq!(elements[1].get("integrity"), Some("sha384-x"));
        assert_eq!(elements[3].get("rel"), Some("preload"));
        assert_eq!(elements[3].get("as"), Some("fetch"));
        assert!(elements[3].has("data-flag"));
        assert_eq!(elements[4].get("src"), Some("//evil.example/x"));
        assert_eq!(elements[5].get("src"), Some("/b.png"));
        assert_eq!(elements[5].get("alt"), Some("\"//"));
        assert_eq!(elements[6].text_in(page), "go();");
        assert_eq!(page.get(elements[6].close..), Some("</head>"));
    }

    #[test]
    fn finds_no_tag_inside_a_comment_or_a_script_or_style() {
        covers!("SEC-070");
        let page = "<!-- <meta charset=\"utf-8\"> --><style>p::after{content:'<link href=x>'}\
                    </style><script>let s = '<img src=//x>' + '</scrip' + 't>';</script><p>";
        assert_eq!(starts(page), ["style", "script", "p"]);
    }

    #[test]
    fn refuses_what_a_browser_would_read_otherwise() {
        covers!("SEC-070");
        for page in [
            "<link href=\"/a.js>",
            "<link href",
            "<link href=>",
            "<script>never closed",
            "<!-- never closed",
            "<!--> early <meta charset=\"utf-8\"> -->",
            "<!-- a --!> <meta charset=\"utf-8\"> -->",
            "<noscript><meta charset=\"utf-8\"></noscript>",
            "<template><p></template>",
            "<svg><style></style></svg>",
            "<base href=\"/\">",
            "<script><!--<script></script>--></script>",
            "<?xml?>",
            "<!ELEMENT x>",
            "</ p>",
            "</p class=x>",
            "<p a=x\"y>",
            "<p \"a=x>",
            "<p a=\"x\" a=\"y\">",
            "<p title=\"a &amp b\">",
            "<p title=\"&copy;\">",
            "<p title=\"&#0;\">",
            // Rust's integer parsers take a sign, a browser does not.
            "<p title=\"&#+101;\">",
            "<p title=\"&#x+2F;\">",
            "<p title=\"&#-1;\">",
            "<p title=\"&#X-2F;\">",
            // No `;`, no digits, other characters among the digits.
            "<p title=\"&#101\">",
            "<p title=\"&#101 x\">",
            "<p title=\"&#x;\">",
            "<p title=\"&#;\">",
            "<p title=\"&# 65;\">",
            "<p title=\"&#1_0;\">",
            "<p title=\"&#xG;\">",
            // Too long to be read here, out of range, a surrogate, zero, controls and C1 controls
            // (which a browser maps through windows-1252).
            "<p title=\"&#0000000101;\">",
            "<p title=\"&#4294967397;\">",
            "<p title=\"&#x110000;\">",
            "<p title=\"&#xD800;\">",
            "<p title=\"&#xdfff;\">",
            "<p title=\"&#x0;\">",
            "<p title=\"&#9;\">",
            "<p title=\"&#x80;\">",
            "<p title=\"&#159;\">",
            "<p title=\"&AMP;\">",
            // A doctype a browser reads with another name or as bogus (quirks mode).
            "<!DOCTYPE\u{a0}html>",
            "<!DOCTYPE html\u{b}>",
            "<!DOCTYPE\u{b}html>",
            // An end tag of a raw-text element with a character HTML does not count as space.
            "<style>p{}</style \u{b}>",
            "</p \u{a0}>",
            "<p>\r\n",
            "<p>\0",
        ] {
            assert!(tokenize(page).is_err(), "{page:?} was read");
        }
    }

    #[test]
    fn decodes_the_numeric_references_a_browser_decodes_and_marks_them() {
        covers!("SEC-070", "SEC-071");
        let page = "<p a=\"&#101;&#X2f;&#x2F;&#0101;&#x1F600;&lt;\" b=x c>";
        let tokens = tokenize(page).unwrap();
        let Token::Start(element) = &tokens[0] else {
            panic!("{tokens:?}")
        };
        assert_eq!(element.get("a"), Some("e//e\u{1F600}<"));
        assert_eq!(element.referenced, ["a"]);
    }

    #[test]
    fn reads_the_head_only_when_written_out() {
        covers!("SEC-070");
        let good = "<!DOCTYPE html>\n<html lang=\"en\">\n<!-- c -->\n<head>\n\
                    <meta charset=\"utf-8\">\n<title>T</title>\n<style>p{}</style>\n</head>\n\
                    <body><p>x</p><meta http-equiv=refresh content=0></body>\n</html>\n";
        let document = read(good).unwrap();
        let head: Vec<&str> = document.head().iter().map(|e| e.name.as_str()).collect();
        assert_eq!(head, ["meta", "title", "style"]);
        assert_eq!(document.elements().count(), 8);
        for (from, to) in [
            ("<!DOCTYPE html>\n", ""),
            ("<html lang=\"en\">", ""),
            ("<head>", ""),
            ("</head>", ""),
            ("<body>", "<div>"),
            ("<title>T</title>", "<div></div>"),
            ("<title>T</title>", "text"),
            ("<title>T</title>", "<base href=/>"),
            ("<title>T</title>", "<img src=\"/a.png\">"),
            ("<p>x</p>", "<head>"),
        ] {
            let bad = good.replacen(from, to, 1);
            assert!(read(&bad).is_err(), "{bad:?} was read");
        }
    }

    #[test]
    fn escapes_what_it_writes_into_an_attribute() {
        covers!("SEC-072");
        assert_eq!(escape("a&b\"c<d>"), "a&amp;b&quot;c&lt;d&gt;");
        let page = format!("<p title=\"{}\">", escape("a&b\"c<d>"));
        let tokens = tokenize(&page).unwrap();
        let Token::Start(element) = &tokens[0] else {
            panic!("{tokens:?}")
        };
        assert_eq!(element.get("title"), Some("a&b\"c<d>"));
    }
}
