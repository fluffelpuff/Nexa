//! CommonMark/GFM text processing. Rendered HTML never contains raw user markup or images.
use super::documents::{input, output, write_json};
use crate::Result;
use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use serde_json::json;

fn events(s: &str) -> Result<Vec<Event<'_>>> {
    input(s)?;
    let mut list = Vec::new();
    let opts = Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS | Options::ENABLE_STRIKETHROUGH;
    for event in Parser::new_ext(s, opts) {
        list.push(event);
    }
    Ok(list)
}

// Only explicit HTTP(S) links and local fragments are emitted as hrefs. All
// other references remain available as data through the extraction API.
fn safe_link(s: &str) -> bool {
    super::validation::url(s)
        || (s.starts_with('#') && !s.chars().any(|c| c.is_control() || c.is_whitespace()))
}

pub(super) fn html(s: &str) -> Result<String> {
    let mut links = Vec::new();
    let mut out_events = Vec::new();
    for event in events(s)? {
        match event {
            Event::Html(t) | Event::InlineHtml(t) => out_events.push(Event::Text(t)),
            Event::Start(Tag::Image { .. }) | Event::End(TagEnd::Image) => {}
            Event::Start(tag @ Tag::Link { .. }) => {
                let allowed = matches!(&tag, Tag::Link { dest_url, .. } if safe_link(dest_url));
                links.push(allowed);
                if allowed {
                    out_events.push(Event::Start(tag));
                }
            }
            Event::End(TagEnd::Link) => {
                if links.pop().ok_or("invalid Markdown link")? {
                    out_events.push(Event::End(TagEnd::Link));
                }
            }
            e => out_events.push(e),
        }
    }
    struct Bounded(Vec<u8>);
    impl std::io::Write for Bounded {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            if self.0.len().saturating_add(data.len()) > crate::MAX_TEXT {
                return Err(std::io::Error::other("Markdown output limit"));
            }
            self.0.extend_from_slice(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut rendered = Bounded(Vec::new());
    pulldown_cmark::html::write_html_io(&mut rendered, out_events.into_iter())
        .map_err(|_| "Markdown output limit")?;
    String::from_utf8(rendered.0).map_err(|_| "invalid Markdown output UTF-8".into())
}

pub(super) fn plain(s: &str) -> Result<String> {
    let mut out = String::new();
    for event in events(s)? {
        match event {
            Event::Text(t) | Event::Code(t) => super::append(&mut out, &t)?,
            Event::SoftBreak
            | Event::HardBreak
            | Event::End(TagEnd::Paragraph)
            | Event::End(TagEnd::Heading(_))
            | Event::End(TagEnd::Item) => super::append(&mut out, "\n")?,
            _ => {}
        }
    }
    output(out)
}

pub(super) fn escape(s: &str) -> Result<String> {
    input(s)?;
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_punctuation() {
            super::append(&mut out, "\\")?;
        }
        super::append(&mut out, c.encode_utf8(&mut [0; 4]))?;
    }
    output(out)
}

// MAX_VALUE_BYTES is currently unlimited; keep the guard for a finite limit.
#[allow(clippy::absurd_extreme_comparisons)]
pub(super) fn extract(s: &str, kind: u8) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let mut heading: Option<String> = None;
    for event in events(s)? {
        match event {
            Event::Start(Tag::Link { dest_url, .. }) if kind == 0 => out.push(dest_url.to_string()),
            Event::Start(Tag::Image { dest_url, .. }) if kind == 2 => {
                out.push(dest_url.to_string())
            }
            Event::Start(Tag::Heading { .. }) if kind == 1 => heading = Some(String::new()),
            Event::Text(t) | Event::Code(t) if heading.is_some() => {
                super::append(heading.as_mut().ok_or("missing heading")?, &t)?
            }
            Event::End(TagEnd::Heading(_)) if kind == 1 => {
                out.push(heading.take().ok_or("missing heading")?)
            }
            _ => {}
        }
    }
    if out.iter().map(String::len).sum::<usize>() > crate::data::MAX_VALUE_BYTES {
        return Err("Markdown output limit".into());
    }
    Ok(out)
}

pub(super) fn parse(s: &str) -> Result<String> {
    // Stable event representation, not a Rust Debug serialization.
    let mut nodes = Vec::new();
    for e in events(s)? {
        let value = match e {
            Event::Start(Tag::Heading { level, .. }) => {
                json!({"event":"start", "tag":"heading", "level":level as u8})
            }
            Event::Start(Tag::Link {
                dest_url, title, ..
            }) => {
                json!({"event":"start", "tag":"link", "destination":dest_url.as_ref(), "title":title.as_ref()})
            }
            Event::Start(Tag::Image {
                dest_url, title, ..
            }) => {
                json!({"event":"start", "tag":"image", "destination":dest_url.as_ref(), "title":title.as_ref()})
            }
            Event::Start(Tag::List(start)) => json!({"event":"start", "tag":"list", "start":start}),
            Event::Start(Tag::CodeBlock(kind)) => {
                let info = match kind {
                    CodeBlockKind::Indented => None,
                    CodeBlockKind::Fenced(s) => Some(s.to_string()),
                };
                json!({"event":"start", "tag":"code_block", "info":info})
            }
            Event::Start(Tag::Table(alignments)) => {
                let columns: Vec<_> = alignments
                    .into_iter()
                    .map(|a| match a {
                        Alignment::None => "none",
                        Alignment::Left => "left",
                        Alignment::Center => "center",
                        Alignment::Right => "right",
                    })
                    .collect();
                json!({"event":"start", "tag":"table", "alignments":columns})
            }
            Event::Start(tag) => json!({"event":"start", "tag":tag_name(tag.to_end())}),
            Event::End(tag) => json!({"event":"end", "tag":tag_name(tag)}),
            Event::Text(t) => json!({"event":"text", "text":t.as_ref()}),
            Event::Code(t) => json!({"event":"code", "text":t.as_ref()}),
            Event::Html(t) | Event::InlineHtml(t) => json!({"event":"html", "text":t.as_ref()}),
            Event::SoftBreak => json!({"event":"soft_break"}),
            Event::HardBreak => json!({"event":"hard_break"}),
            Event::Rule => json!({"event":"rule"}),
            Event::TaskListMarker(b) => json!({"event":"task", "checked":b}),
            _ => return Err("unsupported Markdown event".into()),
        };
        nodes.push(value);
    }
    write_json(&json!(nodes))
}

fn tag_name(tag: TagEnd) -> &'static str {
    match tag {
        TagEnd::Paragraph => "paragraph",
        TagEnd::Heading(_) => "heading",
        TagEnd::BlockQuote(_) => "blockquote",
        TagEnd::CodeBlock => "code_block",
        TagEnd::HtmlBlock => "html_block",
        TagEnd::List(_) => "list",
        TagEnd::Item => "item",
        TagEnd::Table => "table",
        TagEnd::TableHead => "table_head",
        TagEnd::TableRow => "table_row",
        TagEnd::TableCell => "table_cell",
        TagEnd::Emphasis => "emphasis",
        TagEnd::Strong => "strong",
        TagEnd::Strikethrough => "strikethrough",
        TagEnd::Link => "link",
        TagEnd::Image => "image",
        _ => "other",
    }
}

#[cfg(test)]
mod capacity_tests {
    use super::*;

    #[test]
    fn markdown_text_beyond_former_complexity_ceiling() {
        let text = "x".repeat(17000);
        assert_eq!(plain(&text).unwrap(), format!("{text}\n"));
    }
}
