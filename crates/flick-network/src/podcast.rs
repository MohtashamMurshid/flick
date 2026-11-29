//! Read RSS and Atom podcasts and search for feeds through iTunes.

mod feed;

pub use feed::{Enclosure, Episode, Feed, parse_feed};

use anyhow::{Context, Result, ensure};
use reqwest::{Client, Url};
use serde::Deserialize;

use crate::http::{client_builder, endpoint, read_body, require_http};

const SEARCH_BASE_URL: &str = "https://itunes.apple.com/";
const MAX_SEARCH_BYTES: usize = 8 * 1024 * 1024;

/// Default maximum size in bytes of a fetched podcast feed.
pub const DEFAULT_FEED_SIZE_LIMIT: usize = 8 * 1024 * 1024;

/// An iTunes podcast directory result with a usable feed URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchResult {
    /// Podcast name.
    pub name: String,
    /// Podcast author or publisher, if supplied.
    pub artist: Option<String>,
    /// Best available artwork URL from the directory.
    pub artwork: Option<Url>,
    /// RSS or Atom feed URL.
    pub feed_url: Url,
}

/// A client for podcast feeds and the iTunes Search API.
#[derive(Clone)]
pub struct PodcastClient {
    http: Client,
    search_base: Url,
    feed_size_limit: usize,
}

impl PodcastClient {
    /// Create a client using the public iTunes Search API.
    pub fn new() -> Result<Self> {
        Ok(Self {
            http: client_builder()
                .build()
                .context("creating podcast client")?,
            search_base: Url::parse(SEARCH_BASE_URL)?,
            feed_size_limit: DEFAULT_FEED_SIZE_LIMIT,
        })
    }

    /// Create a client with an explicit iTunes-compatible API base URL.
    pub fn with_base_url(search_base: Url) -> Result<Self> {
        require_http(&search_base)?;
        Ok(Self {
            http: client_builder()
                .no_proxy()
                .build()
                .context("creating podcast client")?,
            search_base,
            feed_size_limit: DEFAULT_FEED_SIZE_LIMIT,
        })
    }

    /// Set the maximum number of bytes read when fetching a podcast feed.
    pub fn with_feed_size_limit(mut self, bytes: usize) -> Self {
        self.feed_size_limit = bytes;
        self
    }

    /// Fetch a podcast feed, following redirects and applying the feed size limit.
    pub async fn fetch_feed(&self, url: &Url) -> Result<Feed> {
        require_http(url)?;
        let response = self
            .http
            .get(url.clone())
            .send()
            .await
            .with_context(|| format!("fetching podcast feed {url}"))?
            .error_for_status()?;
        let (url, bytes) = read_body(response, self.feed_size_limit).await?;
        let xml = std::str::from_utf8(&bytes).context("podcast feed is not UTF-8")?;
        parse_feed(xml, &url).with_context(|| format!("parsing podcast feed from {url}"))
    }

    /// Search iTunes for podcasts. The limit must be between 1 and 200.
    pub async fn search(&self, term: &str, limit: u32) -> Result<Vec<SearchResult>> {
        ensure!(
            (1..=200).contains(&limit),
            "iTunes search limit must be between 1 and 200"
        );
        let mut url = endpoint(&self.search_base, &["search"])?;
        url.query_pairs_mut().extend_pairs([
            ("media", "podcast"),
            ("term", term),
            ("limit", &limit.to_string()),
        ]);
        let response = self
            .http
            .get(url)
            .send()
            .await
            .context("searching iTunes for podcasts")?
            .error_for_status()?;
        let (url, bytes) = read_body(response, MAX_SEARCH_BYTES).await?;
        let response: SearchResponse = serde_json::from_slice(&bytes)
            .with_context(|| format!("invalid iTunes search JSON from {url}"))?;
        Ok(response
            .results
            .into_iter()
            .filter_map(SearchResult::from_record)
            .collect())
    }
}

#[derive(Deserialize)]
struct SearchResponse {
    results: Vec<SearchRecord>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchRecord {
    collection_name: Option<String>,
    track_name: Option<String>,
    artist_name: Option<String>,
    artwork_url_600: Option<String>,
    artwork_url_100: Option<String>,
    artwork_url_60: Option<String>,
    artwork_url_30: Option<String>,
    feed_url: Option<String>,
}

impl SearchResult {
    fn from_record(record: SearchRecord) -> Option<Self> {
        fn http_url(value: &str) -> Option<Url> {
            let url = Url::parse(value).ok()?;
            require_http(&url).ok()?;
            Some(url)
        }
        Some(Self {
            name: record.collection_name.or(record.track_name)?,
            artist: record.artist_name,
            artwork: [
                record.artwork_url_600,
                record.artwork_url_100,
                record.artwork_url_60,
                record.artwork_url_30,
            ]
            .into_iter()
            .flatten()
            .find_map(|value| http_url(&value)),
            feed_url: http_url(record.feed_url.as_deref()?)?,
        })
    }
}
