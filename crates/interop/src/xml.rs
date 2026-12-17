//! A small element tree over `quick-xml`, for the apps that keep their library as XML, and writing it back.

use std::fmt::Write as _;
use std::path::Path;

use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Node {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
    pub text: String,
}

impl Node {
    pub fn new(name: &str) -> Self {
        Self { name: name.into(), ..Self::default() }
    }

    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs.iter().find(|a| a.0 == key).map(|a| a.1.as_str())
    }

    /// The attribute as text, empty when missing.
    pub fn text_of(&self, key: &str) -> String {
        self.attr(key).unwrap_or_default().to_string()
    }

    pub fn num(&self, key: &str) -> Option<f64> {
        self.attr(key)?.trim().parse().ok().filter(|v: &f64| v.is_finite())
    }

    pub fn set(&mut self, key: &str, value: impl ToString) {
        match self.attrs.iter_mut().find(|a| a.0 == key) {
            Some(a) => a.1 = value.to_string(),
            None => self.attrs.push((key.into(), value.to_string())),
        }
    }

    pub fn with(mut self, key: &str, value: impl ToString) -> Self {
        self.set(key, value);
        self
    }

    pub fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.name == name)
    }

    pub fn child_mut(&mut self, name: &str) -> &mut Node {
        match self.children.iter().position(|c| c.name == name) {
            Some(i) => &mut self.children[i],
            None => {
                self.children.push(Node::new(name));
                self.children.last_mut().expect("just pushed")
            }
        }
    }

    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> {
        self.children.iter().filter(move |c| c.name == name)
    }

    /// Written out, children indented under their parent.
    pub fn write(&self, out: &mut String, depth: usize) {
        let pad = " ".repeat(depth);
        let _ = write!(out, "{pad}<{}", self.name);
        for (k, v) in &self.attrs {
            let _ = write!(out, " {k}=\"{}\"", escape(v));
        }
        if self.children.is_empty() && self.text.is_empty() {
            out.push_str("/>\n");
        } else if self.children.is_empty() {
            let _ = writeln!(out, ">{}</{}>", escape(&self.text), self.name);
        } else {
            out.push_str(">\n");
            for c in &self.children {
                c.write(out, depth + 1);
            }
            let _ = writeln!(out, "{pad}</{}>", self.name);
        }
    }
}

/// The text of a file, whatever byte order mark it starts with.
pub fn read_text(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    Ok(match bytes.as_slice() {
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        [0xff, 0xfe, rest @ ..] => String::from_utf16_lossy(
            &rest.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect::<Vec<_>>(),
        ),
        [0xfe, 0xff, rest @ ..] => String::from_utf16_lossy(
            &rest.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c)).collect::<Vec<_>>(),
        ),
        b => String::from_utf8_lossy(b).into_owned(),
    })
}

/// The document's top element.
pub fn parse(text: &str) -> Result<Node, String> {
    let mut reader = quick_xml::Reader::from_str(text);
    let mut stack: Vec<Node> = vec![Node::default()];
    let open = |e: &BytesStart| -> Result<Node, String> {
        let mut n = Node::new(e.name().as_ref());
        for a in e.attributes().with_checks(false) {
            let a = a.map_err(|e| e.to_string())?;
            let value = a.normalized_value(XmlVersion::default()).map_err(|e| e.to_string())?;
            n.attrs.push((a.key.as_ref().to_string(), value.into_owned()));
        }
        Ok(n)
    };
    loop {
        let top = stack.last_mut().ok_or("unbalanced")?;
        match reader.read_event().map_err(|e| format!("not readable XML: {e}"))? {
            Event::Start(e) => stack.push(open(&e)?),
            Event::Empty(e) => top.children.push(open(&e)?),
            Event::End(_) => {
                let done = stack.pop().ok_or("unbalanced")?;
                stack.last_mut().ok_or("unbalanced")?.children.push(done);
            }
            Event::Text(t) => top.text += &t.xml10_content(),
            Event::CData(t) => top.text += &t.xml10_content(),
            Event::GeneralRef(r) => {
                let c = match r.resolve_char_ref().ok().flatten() {
                    Some(c) => c,
                    None => match r.as_ref() {
                        "amp" => '&',
                        "lt" => '<',
                        "gt" => '>',
                        "quot" => '"',
                        "apos" => '\'',
                        _ => continue,
                    },
                };
                top.text.push(c);
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let root = stack.pop().ok_or("unbalanced")?;
    root.children.into_iter().next().ok_or_else(|| "empty document".into())
}

pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    out
}

/// A document: the declaration, then `root`.
pub fn document(root: &Node) -> String {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    root.write(&mut out, 0);
    out
}

/// A number written short: no trailing zeros.
pub fn num(v: f64) -> String {
    let s = format!("{v:.6}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_text_and_attributes() {
        let mut n = Node::new("A").with("x", "a&b \"c\" <d>");
        n.children.push(Node { text: "t & u ö".into(), ..Node::new("B") });
        let back = parse(&document(&n)).unwrap();
        assert_eq!(back.attr("x"), Some("a&b \"c\" <d>"));
        assert_eq!(back.child("B").unwrap().text, "t & u ö");
        assert_eq!(num(1.50), "1.5");
        assert_eq!(num(120.0), "120");
    }
}
