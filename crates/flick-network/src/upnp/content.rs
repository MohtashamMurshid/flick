use std::time::Duration;

use anyhow::{Context, Result, ensure};
use reqwest::Url;
use roxmltree::{Document, Node};

use crate::parse_duration;
use crate::xml::{child, field, namespaced_child, resolve_url, text};

use super::{CONTENT_DIRECTORY, UpnpClient, check_service};

pub(super) const DIDL_NS: &str = "urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/";
pub(super) const DC_NS: &str = "http://purl.org/dc/elements/1.1/";
pub(super) const UPNP_NS: &str = "urn:schemas-upnp-org:metadata-1-0/upnp/";
const PAGE_SIZE: &str = "128";

/// A folder or media item returned by ContentDirectory.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    /// Folder, album, or another browsable collection.
    Container(Container),
    /// Individual media item.
    Item(Box<Item>),
}

/// A browsable ContentDirectory container.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Container {
    /// Object ID to pass back to `UpnpClient::browse`.
    pub id: String,
    /// Display title.
    pub title: String,
    /// Number of direct children, if the server reported it.
    pub child_count: Option<u32>,
}

/// An individual media item and its available media resources.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// ContentDirectory object ID.
    pub id: String,
    /// Display title.
    pub title: String,
    /// UPnP class such as `object.item.videoItem`.
    pub class: Option<String>,
    /// Available renditions or media URLs.
    pub resources: Vec<Resource>,
    /// Resolved album artwork URL, if advertised.
    pub album_art_uri: Option<Url>,
    /// Artist credit, if advertised.
    pub artist: Option<String>,
    /// Album title, if advertised.
    pub album: Option<String>,
    /// Creator credit, if advertised.
    pub creator: Option<String>,
}

/// One playable resource advertised for a ContentDirectory item.
#[derive(Clone, Debug, PartialEq)]
pub struct Resource {
    /// Resolved media URL.
    pub url: Url,
    /// Full DLNA protocol info string, if advertised.
    pub protocol_info: Option<String>,
    /// MIME type from the content-format field of protocol info.
    pub mime_type: Option<String>,
    /// File size in bytes, if advertised.
    pub size: Option<u64>,
    /// Running time in seconds, including any fraction.
    pub duration_seconds: Option<f64>,
    /// Image or video dimensions as width and height in pixels.
    pub resolution: Option<(u32, u32)>,
}

impl UpnpClient {
    /// Browse all direct children of a ContentDirectory object, in server order.
    ///
    /// Use object ID `0` to start at the root. Each SOAP request has an HTTP
    /// timeout, and the full paged browse has a one-minute timeout.
    pub async fn browse(&self, service: &super::Service, object_id: &str) -> Result<Vec<Entry>> {
        check_service(service, CONTENT_DIRECTORY)?;
        tokio::time::timeout(
            Duration::from_secs(60),
            self.browse_pages(service, object_id),
        )
        .await
        .context("timed out browsing UPnP ContentDirectory")?
    }

    async fn browse_pages(&self, service: &super::Service, object_id: &str) -> Result<Vec<Entry>> {
        let mut entries = Vec::new();
        let mut index = 0_u32;
        loop {
            let (page, returned, total) = self
                .action(
                    service,
                    "Browse",
                    &[
                        ("ObjectID", object_id),
                        ("BrowseFlag", "BrowseDirectChildren"),
                        ("Filter", "*"),
                        ("StartingIndex", &index.to_string()),
                        ("RequestedCount", PAGE_SIZE),
                        ("SortCriteria", ""),
                    ],
                    |node, url| {
                        let returned = response_count(node, "NumberReturned")?;
                        let total = response_count(node, "TotalMatches")?;
                        let page = match field(node, "Result") {
                            Some(didl) => parse_didl_lite(&didl, url)?,
                            None if returned == 0 => Vec::new(),
                            None => {
                                anyhow::bail!("Browse returned entries without DIDL-Lite Result")
                            }
                        };
                        ensure!(
                            page.len() == returned as usize,
                            "Browse reported {returned} entries but returned {}",
                            page.len()
                        );
                        Ok((page, returned, total))
                    },
                )
                .await?;
            if returned == 0 {
                ensure!(
                    total <= index,
                    "UPnP Browse stopped at index {index} before reaching {total} matches"
                );
                break;
            }
            entries.extend(page);
            index = index
                .checked_add(returned)
                .context("UPnP Browse index overflow")?;
            if total != 0 && index >= total {
                break;
            }
        }
        Ok(entries)
    }
}

fn response_count(node: Node<'_, '_>, name: &str) -> Result<u32> {
    field(node, name)
        .with_context(|| format!("missing Browse {name}"))?
        .parse()
        .with_context(|| format!("invalid Browse {name}"))
}

/// Parse DIDL-Lite and resolve relative media and artwork URLs against `base`.
pub fn parse_didl_lite(xml: &str, base: &Url) -> Result<Vec<Entry>> {
    let doc = Document::parse(xml).context("invalid DIDL-Lite XML")?;
    let root = doc.root_element();
    ensure!(root.has_tag_name("DIDL-Lite"), "missing DIDL-Lite root");
    root.children()
        .filter(|node| node.has_tag_name("container") || node.has_tag_name("item"))
        .map(|node| {
            let id = node
                .attribute("id")
                .context("DIDL-Lite entry has no id")?
                .to_owned();
            let title = metadata(node, DC_NS, "title").unwrap_or_default();
            if node.has_tag_name("container") {
                return Ok(Entry::Container(Container {
                    id,
                    title,
                    child_count: node
                        .attribute("childCount")
                        .and_then(|count| count.parse().ok()),
                }));
            }
            let album_art_uri = metadata_node(node, UPNP_NS, "albumArtURI")
                .and_then(|art| resolve_url(art, base, &text(art)?));
            Ok(Entry::Item(Box::new(Item {
                id,
                title,
                class: metadata(node, UPNP_NS, "class"),
                resources: node
                    .children()
                    .filter(|node| node.has_tag_name("res"))
                    .filter_map(|node| parse_resource(node, base))
                    .collect(),
                album_art_uri,
                artist: metadata(node, UPNP_NS, "artist"),
                album: metadata(node, UPNP_NS, "album"),
                creator: metadata(node, DC_NS, "creator"),
            })))
        })
        .collect()
}

fn metadata_node<'a, 'input>(
    node: Node<'a, 'input>,
    namespace: &str,
    name: &str,
) -> Option<Node<'a, 'input>> {
    namespaced_child(node, namespace, name).or_else(|| child(node, name))
}

fn metadata(node: Node<'_, '_>, namespace: &str, name: &str) -> Option<String> {
    metadata_node(node, namespace, name).and_then(text)
}

fn parse_resource(node: Node<'_, '_>, base: &Url) -> Option<Resource> {
    let url = resolve_url(node, base, &text(node)?)?;
    let protocol_info = node.attribute("protocolInfo");
    let mime_type = protocol_info
        .and_then(|value| value.split(':').nth(2))
        .map(str::trim)
        .filter(|value| !value.is_empty() && *value != "*")
        .map(str::to_owned);
    let resolution = node
        .attribute("resolution")
        .and_then(|value| value.split_once(['x', 'X']))
        .and_then(|(width, height)| Some((width.parse().ok()?, height.parse().ok()?)));
    Some(Resource {
        url,
        protocol_info: protocol_info.map(str::to_owned),
        mime_type,
        size: node.attribute("size").and_then(|value| value.parse().ok()),
        duration_seconds: node
            .attribute("duration")
            .and_then(parse_duration)
            .map(|value| value.as_secs_f64()),
        resolution,
    })
}
