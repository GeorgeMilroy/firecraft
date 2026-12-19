//! Just enough HTML reading for the page Trunk writes: the start tags of one element name, their
//! attributes, and the text of a `script` or `style` element.
//!
//! The page is FireCraft's own `index.html` after Trunk has filled it in, so this is not a general
//! HTML parser. It reads the forms that page uses (lower-case names, quoted or bare attribute
//! values, attributes without a value) and refuses what it cannot read, rather than guessing.

/// An attribute's name, in lower case, and its value, if it has one.
pub type Attribute = (String, Option<String>);

/// One start tag: where it is in the text, and its attributes in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tag {
    /// The byte offset of the `<`.
    pub start: usize,
    /// The byte offset just past the `>`.
    pub end: usize,
    pub attributes: Vec<Attribute>,
}

impl Tag {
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
}

/// Every start tag named `name` (lower case) in `html`, in order.
pub fn tags(html: &str, name: &str) -> Result<Vec<Tag>, String> {
    let opening = format!("<{name}");
    let mut found = Vec::new();
    let mut from = 0_usize;
    while let Some(offset) = html.get(from..).and_then(|rest| rest.find(&opening)) {
        let start = from.saturating_add(offset);
        let after_name = start.saturating_add(opening.len());
        let rest = html.get(after_name..).unwrap_or("");
        // `<linkx` is another element; only whitespace, `>` or `/` end the name.
        match rest.chars().next() {
            Some(next) if next.is_ascii_whitespace() || next == '>' || next == '/' => {
                let (attributes, length) = attributes(rest)
                    .map_err(|problem| format!("<{name}> at byte {start}: {problem}"))?;
                let end = after_name.saturating_add(length);
                found.push(Tag {
                    start,
                    end,
                    attributes,
                });
                from = end;
            }
            _ => from = after_name,
        }
    }
    Ok(found)
}

/// Reads attributes up to and including the `>` that ends the tag. Returns them and the number
/// of bytes read.
fn attributes(text: &str) -> Result<(Vec<Attribute>, usize), String> {
    let mut list = Vec::new();
    let mut chars = text.char_indices().peekable();
    loop {
        while chars.next_if(|(_, c)| c.is_ascii_whitespace()).is_some() {}
        let Some((at, c)) = chars.next() else {
            return Err(String::from("the tag is not closed"));
        };
        match c {
            '>' => return Ok((list, at.saturating_add(1))),
            '/' if chars.peek().is_some_and(|(_, next)| *next == '>') => {}
            '"' | '\'' | '=' | '<' => return Err(format!("unexpected `{c}` at {at}")),
            first => {
                let mut name = String::from(first);
                while let Some((_, c)) = chars.next_if(|(_, c)| {
                    !c.is_ascii_whitespace() && !matches!(c, '=' | '>' | '/' | '"' | '\'')
                }) {
                    name.push(c);
                }
                while chars.next_if(|(_, c)| c.is_ascii_whitespace()).is_some() {}
                let value = if chars.next_if(|(_, c)| *c == '=').is_some() {
                    while chars.next_if(|(_, c)| c.is_ascii_whitespace()).is_some() {}
                    Some(value(&mut chars)?)
                } else {
                    None
                };
                list.push((name.to_ascii_lowercase(), value));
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
        _ => {
            while let Some((_, c)) = chars.next_if(|(_, c)| !c.is_ascii_whitespace() && *c != '>') {
                value.push(c);
            }
            Ok(value)
        }
    }
}

/// The text of the element whose start tag is `tag`, up to its end tag `</name>`.
pub fn text<'a>(html: &'a str, tag: &Tag, name: &str) -> Result<&'a str, String> {
    let rest = html.get(tag.end..).unwrap_or("");
    let close = format!("</{name}>");
    let length = rest
        .find(&close)
        .ok_or_else(|| format!("<{name}> at byte {} has no {close}", tag.start))?;
    Ok(rest.get(..length).unwrap_or(""))
}

#[cfg(test)]
mod tests {
    use super::{tags, text};
    use firecraft_testkit::covers;

    #[test]
    fn reads_the_start_tags_and_attributes_trunk_writes() {
        covers!("SEC-072");
        let html = "<head><link rel=\"modulepreload\" href=\"/a.js\" crossorigin=\"anonymous\" \
                    integrity=\"sha384-x\"><linkx><link rel=preload as='fetch' data-flag>\
                    <script type=\"module\">go();</script></head>";
        let links = tags(html, "link").unwrap();
        assert_eq!(links.len(), 2);
        assert_eq!(links[0].get("href"), Some("/a.js"));
        assert_eq!(links[0].get("integrity"), Some("sha384-x"));
        assert_eq!(links[1].get("rel"), Some("preload"));
        assert_eq!(links[1].get("as"), Some("fetch"));
        assert_eq!(links[1].get("data-flag"), Some(""));
        assert!(!links[1].has("integrity"));
        let scripts = tags(html, "script").unwrap();
        assert_eq!(text(html, &scripts[0], "script").unwrap(), "go();");
    }

    #[test]
    fn refuses_a_tag_it_cannot_read() {
        covers!("SEC-072");
        assert!(tags("<link href=\"/a.js>", "link").is_err());
        assert!(tags("<link href", "link").is_err());
        let html = "<script>never closed";
        let scripts = tags(html, "script").unwrap();
        assert!(text(html, &scripts[0], "script").is_err());
    }
}
