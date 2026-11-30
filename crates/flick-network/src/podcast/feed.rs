use std::cell::{Cell, RefCell};

use anyhow::{Context, Result, bail};
use chrono::DateTime;
use html5ever::tokenizer::states::RawKind;
use html5ever::tokenizer::{BufferQueue, StartTag, Token, TokenSink, TokenSinkResult, Tokenizer};
use reqwest::Url;
use roxmltree::{Document, Node};

use crate::parse_duration;
use crate::xml::{namespaced_child, resolve_url, text};

const ITUNES_NS: &str = "http://www.itunes.com/dtds/podcast-1.0.dtd";
const ITUNES_HTTPS_NS: &str = "https://www.itunes.com/dtds/podcast-1.0.dtd";
const PODCAST_NS: &str = "https://podcastindex.org/namespace/1.0";
const CONTENT_NS: &str = "http://purl.org/rss/1.0/modules/content/";
const DC_NS: &str = "http://purl.org/dc/elements/1.1/";

/// A podcast and its episodes in feed order.
#[derive(Clone, Debug, PartialEq)]
pub struct Feed {
    /// Show title.
    pub title: String,
    /// Author, host, or publisher credit, if supplied.
    pub author: Option<String>,
    /// Show description as plain text.
    pub description: Option<String>,
    /// Resolved show artwork URL.
    pub image: Option<Url>,
    /// Resolved URL of the show's website.
    pub link: Option<Url>,
    /// Episodes in the order listed by the feed.
    pub episodes: Vec<Episode>,
}

/// An episode listed in a podcast feed.
#[derive(Clone, Debug, PartialEq)]
pub struct Episode {
    /// Feed-supplied RSS GUID or Atom ID.
    pub guid: Option<String>,
    /// Episode title.
    pub title: String,
    /// Episode description as plain text.
    pub description: Option<String>,
    /// Publication time as seconds since the Unix epoch.
    pub published_at: Option<i64>,
    /// Media enclosure selected for the episode.
    pub enclosure: Option<Enclosure>,
    /// Duration in whole seconds.
    pub duration_seconds: Option<u64>,
    /// Episode number, which can be fractional in Podcasting 2.0 feeds.
    pub episode_number: Option<f64>,
    /// Season number, if supplied.
    pub season_number: Option<u32>,
    /// Resolved artwork specific to the episode.
    pub image: Option<Url>,
}

/// A media attachment in a podcast feed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Enclosure {
    /// Resolved media URL.
    pub url: Url,
    /// Media MIME type, if supplied.
    pub mime_type: Option<String>,
    /// Length in bytes, if supplied.
    pub length: Option<u64>,
}

#[derive(Clone, Copy)]
enum Format {
    Rss,
    Atom,
}

/// Parse a podcast RSS or Atom document using the feed URL as the base for relative links.
pub fn parse_feed(xml: &str, base: &Url) -> Result<Feed> {
    let doc = Document::parse(xml).context("invalid podcast feed XML")?;
    let root = doc.root_element();
    let (node, format) = match root.tag_name().name() {
        "rss" => (
            child(root, "channel").context("RSS feed has no channel")?,
            Format::Rss,
        ),
        "feed" => (root, Format::Atom),
        name => bail!("expected RSS or Atom podcast feed, got {name}"),
    };
    let (title, author, description, image, link, entry_name) = match format {
        Format::Rss => (
            field(node, "title"),
            namespaced_child(node, DC_NS, "creator")
                .and_then(text)
                .or_else(|| field(node, "managingEditor")),
            rss_description(node),
            child(node, "image").and_then(|image| url_field(image, "url", base)),
            url_field(node, "link", base),
            "item",
        ),
        Format::Atom => (
            child(node, "title").and_then(atom_text),
            child(node, "author").and_then(|author| field(author, "name")),
            child(node, "subtitle").and_then(atom_text),
            url_field(node, "logo", base).or_else(|| url_field(node, "icon", base)),
            atom_links(node, "alternate").find_map(|link| url_attribute(link, "href", base)),
            "entry",
        ),
    };
    Ok(Feed {
        title: title.context("podcast feed has no title")?,
        author: itunes(node, "author")
            .and_then(text)
            .or_else(|| podcast_host(node))
            .or(author),
        description,
        image: episode_image(node, base).or(image),
        link,
        episodes: children(node, entry_name)
            .map(|entry| parse_episode(entry, format, base))
            .collect(),
    })
}

fn parse_episode(node: Node<'_, '_>, format: Format, base: &Url) -> Episode {
    let (guid, title, description, date, enclosure) = match format {
        Format::Rss => (
            field(node, "guid"),
            field(node, "title"),
            rss_description(node),
            field(node, "pubDate").or_else(|| namespaced_child(node, DC_NS, "date").and_then(text)),
            children(node, "enclosure")
                .find_map(|enclosure| parse_enclosure(enclosure, "url", base)),
        ),
        Format::Atom => (
            field(node, "id"),
            child(node, "title").and_then(atom_text),
            child(node, "summary")
                .and_then(atom_text)
                .or_else(|| child(node, "content").and_then(atom_text)),
            field(node, "published").or_else(|| field(node, "updated")),
            atom_links(node, "enclosure").find_map(|link| parse_enclosure(link, "href", base)),
        ),
    };
    Episode {
        guid,
        title: title.unwrap_or_default(),
        description,
        published_at: date.and_then(|date| {
            DateTime::parse_from_rfc2822(&date)
                .or_else(|_| DateTime::parse_from_rfc3339(&date))
                .ok()
                .map(|date| date.timestamp())
        }),
        enclosure: enclosure.or_else(|| alternate_enclosure(node, base)),
        duration_seconds: itunes(node, "duration")
            .and_then(text)
            .and_then(|duration| parse_duration(&duration))
            .map(|duration| duration.as_secs()),
        episode_number: episode_field(node, "episode")
            .and_then(|number| number.parse::<f64>().ok())
            .filter(|number| number.is_finite() && *number >= 0.0),
        season_number: episode_field(node, "season").and_then(|number| number.parse().ok()),
        image: episode_image(node, base),
    }
}

fn children<'a, 'input>(
    node: Node<'a, 'input>,
    name: &str,
) -> impl Iterator<Item = Node<'a, 'input>> {
    let namespace = node.tag_name().namespace();
    node.children()
        .filter(move |child| child.has_tag_name(name) && child.tag_name().namespace() == namespace)
}

fn child<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    children(node, name).next()
}

fn field(node: Node<'_, '_>, name: &str) -> Option<String> {
    child(node, name).and_then(text)
}

fn itunes<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    namespaced_child(node, ITUNES_NS, name)
        .or_else(|| namespaced_child(node, ITUNES_HTTPS_NS, name))
}

fn episode_field(node: Node<'_, '_>, name: &str) -> Option<String> {
    namespaced_child(node, PODCAST_NS, name)
        .and_then(text)
        .or_else(|| itunes(node, name).and_then(text))
}

fn episode_image(node: Node<'_, '_>, base: &Url) -> Option<Url> {
    itunes(node, "image")
        .and_then(|image| url_attribute(image, "href", base))
        .or_else(|| {
            let images = namespaced_child(node, PODCAST_NS, "images")?;
            images
                .attribute("srcset")?
                .split(',')
                .find_map(|candidate| {
                    resolve_url(images, base, candidate.split_whitespace().next()?)
                })
        })
}

fn podcast_host(node: Node<'_, '_>) -> Option<String> {
    node.children().find_map(|person| {
        (person.has_tag_name((PODCAST_NS, "person"))
            && person
                .attribute("role")
                .is_none_or(|role| role.eq_ignore_ascii_case("host")))
        .then(|| text(person))
        .flatten()
    })
}

fn atom_links<'a, 'input>(
    node: Node<'a, 'input>,
    relation: &'a str,
) -> impl Iterator<Item = Node<'a, 'input>> {
    children(node, "link")
        .filter(move |link| link.attribute("rel").unwrap_or("alternate") == relation)
}

fn url_field(node: Node<'_, '_>, name: &str, base: &Url) -> Option<Url> {
    let child = child(node, name)?;
    resolve_url(child, base, &text(child)?)
}

fn url_attribute(node: Node<'_, '_>, name: &str, base: &Url) -> Option<Url> {
    let value = node.attribute(name)?.trim();
    (!value.is_empty())
        .then(|| resolve_url(node, base, value))
        .flatten()
}

fn parse_enclosure(node: Node<'_, '_>, url_attr: &str, base: &Url) -> Option<Enclosure> {
    Some(Enclosure {
        url: url_attribute(node, url_attr, base)?,
        mime_type: node
            .attribute("type")
            .filter(|value| !value.is_empty())
            .map(str::to_owned),
        length: node
            .attribute("length")
            .and_then(|length| length.parse().ok()),
    })
}

fn alternate_enclosure(node: Node<'_, '_>, base: &Url) -> Option<Enclosure> {
    node.children()
        .filter(|node| node.has_tag_name((PODCAST_NS, "alternateEnclosure")))
        .find_map(|enclosure| {
            let source = namespaced_child(enclosure, PODCAST_NS, "source")?;
            Some(Enclosure {
                url: url_attribute(source, "uri", base)?,
                mime_type: enclosure
                    .attribute("type")
                    .filter(|value| !value.is_empty())
                    .map(str::to_owned),
                length: enclosure
                    .attribute("length")
                    .and_then(|length| length.parse().ok()),
            })
        })
}

fn rss_description(node: Node<'_, '_>) -> Option<String> {
    child(node, "description")
        .and_then(html_text)
        .or_else(|| namespaced_child(node, CONTENT_NS, "encoded").and_then(html_text))
        .or_else(|| itunes(node, "summary").and_then(html_text))
}

fn atom_text(node: Node<'_, '_>) -> Option<String> {
    match node.attribute("type") {
        Some("html" | "xhtml" | "text/html" | "application/xhtml+xml") => html_text(node),
        _ => text(node),
    }
}

fn html_text(node: Node<'_, '_>) -> Option<String> {
    let source = node.document().input_text();
    let markup: String = node
        .children()
        .filter_map(|child| {
            if child.is_text() {
                child.text()
            } else if child.is_element() {
                source.get(child.range())
            } else {
                None
            }
        })
        .collect();
    let input = BufferQueue::default();
    input.push_back(markup.into());
    let tokenizer = Tokenizer::new(PlainText::default(), Default::default());
    let _ = tokenizer.feed(&input);
    tokenizer.end();
    let output = tokenizer.sink.output.into_inner();
    let plain = output.split_whitespace().collect::<Vec<_>>().join(" ");
    (!plain.is_empty()).then_some(plain)
}

#[derive(Default)]
struct PlainText {
    output: RefCell<String>,
    in_raw_text: Cell<bool>,
    template_depth: Cell<usize>,
}

impl PlainText {
    fn visible(&self) -> bool {
        !self.in_raw_text.get() && self.template_depth.get() == 0
    }
}

impl TokenSink for PlainText {
    type Handle = ();

    fn process_token(&self, token: Token, _line: u64) -> TokenSinkResult<()> {
        match token {
            Token::CharacterTokens(text) if self.visible() => {
                self.output.borrow_mut().push_str(&text);
            }
            Token::TagToken(tag) => {
                let name: &str = tag.name.as_ref();
                match name.rsplit(':').next().unwrap_or(name) {
                    name @ ("script" | "style") if tag.kind == StartTag => {
                        self.in_raw_text.set(true);
                        return TokenSinkResult::RawData(if name == "script" {
                            RawKind::ScriptData
                        } else {
                            RawKind::Rawtext
                        });
                    }
                    "script" | "style" => self.in_raw_text.set(false),
                    "template" if tag.kind == StartTag => {
                        self.template_depth
                            .set(self.template_depth.get().saturating_add(1));
                    }
                    "template" => {
                        self.template_depth
                            .set(self.template_depth.get().saturating_sub(1));
                    }
                    "br" | "hr" | "p" | "div" | "article" | "section" | "blockquote" | "pre"
                    | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "li" | "dt" | "dd" | "td"
                    | "th"
                        if self.visible() =>
                    {
                        self.output.borrow_mut().push(' ');
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        TokenSinkResult::Continue
    }
}
