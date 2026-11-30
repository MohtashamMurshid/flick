//! Search Radio Browser and report playback of directory stations.

use std::collections::HashSet;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use reqwest::{Client, Url};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use tokio::net::lookup_host;
use tokio::task::JoinSet;
use tokio::time::{Instant, timeout_at};

use crate::http::{client_builder, endpoint, read_body, require_http};

const DNS_POOL: &str = "all.api.radio-browser.info";
const FALLBACK_HOSTS: [&str; 3] = [
    "de1.api.radio-browser.info",
    "nl1.api.radio-browser.info",
    "at1.api.radio-browser.info",
];
const MAX_RESULT_BYTES: usize = 8 * 1024 * 1024;

/// A station from the Radio Browser directory.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Station {
    /// Stable Radio Browser station identifier.
    #[serde(rename = "stationuuid")]
    pub station_uuid: String,
    /// Station display name.
    pub name: String,
    /// Stream URL after the directory resolved redirects.
    pub url_resolved: String,
    /// Station website, if provided.
    pub homepage: Option<String>,
    /// Station icon URL, if provided.
    pub favicon: Option<String>,
    /// Nonempty station tags from the comma-separated directory field.
    #[serde(default, deserialize_with = "deserialize_tags")]
    pub tags: Vec<String>,
    /// Two-letter country code, if provided.
    #[serde(rename = "countrycode")]
    pub country_code: Option<String>,
    /// Audio codec, if reported.
    pub codec: Option<String>,
    /// Stream bitrate in kilobits per second. Zero means unknown.
    #[serde(default)]
    pub bitrate: u32,
    /// Whether the station uses HTTP Live Streaming.
    #[serde(default, deserialize_with = "deserialize_hls")]
    pub hls: bool,
}

fn deserialize_tags<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    let csv = Option::<String>::deserialize(deserializer)?.unwrap_or_default();
    Ok(csv
        .split(',')
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .map(str::to_owned)
        .collect())
}

fn deserialize_hls<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Flag {
        Number(u8),
        Boolean(bool),
    }
    Ok(match Flag::deserialize(deserializer)? {
        Flag::Number(value) => value != 0,
        Flag::Boolean(value) => value,
    })
}

/// Filters for a station search. Supplied filters are combined by the directory.
#[derive(Clone, Copy, Debug, Default)]
pub struct StationSearch<'a> {
    /// Search term for station names.
    pub name: Option<&'a str>,
    /// Tag to search for.
    pub tag: Option<&'a str>,
    /// Two-letter country code such as `MY`.
    pub country_code: Option<&'a str>,
    /// Maximum number of results. The directory uses its default if omitted.
    pub limit: Option<u32>,
}

/// An HTTP client for the Radio Browser directory.
#[derive(Clone)]
pub struct RadioClient {
    http: Client,
    bases: Vec<Url>,
}

impl RadioClient {
    /// Resolve the Radio Browser DNS pool and set up fallback servers.
    ///
    /// Discovery uses the pool's IPv4 addresses and their reverse DNS names
    /// so that HTTPS can verify the selected server.
    pub async fn discover() -> Result<Self> {
        let mut builder = client_builder();
        let mut hosts = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(3);
        if let Ok(Ok(addresses)) = timeout_at(deadline, lookup_host((DNS_POOL, 443))).await {
            let mut lookups = JoinSet::new();
            let addresses: HashSet<_> = addresses.filter(|address| address.is_ipv4()).collect();
            for address in addresses {
                lookups.spawn_blocking(move || {
                    dns_lookup::lookup_addr(&address.ip()).map(|name| (name, address))
                });
            }
            while let Ok(Some(result)) = timeout_at(deadline, lookups.join_next()).await {
                if let Ok(Ok((host, address))) = result {
                    let host = host.trim_end_matches('.').to_ascii_lowercase();
                    if host.ends_with(".api.radio-browser.info") && !hosts.contains(&host) {
                        builder = builder.resolve(&host, address);
                        hosts.push(host);
                    }
                }
            }
        }
        for host in FALLBACK_HOSTS {
            if !hosts.iter().any(|existing| existing == host) {
                hosts.push(host.to_owned());
            }
        }
        let bases = hosts
            .iter()
            .map(|host| {
                Url::parse(&format!("https://{host}/")).context("invalid Radio Browser host")
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            http: builder.build().context("creating Radio Browser client")?,
            bases,
        })
    }

    /// Use an explicit Radio Browser API base URL without resolving the public pool.
    pub fn with_base_url(base_url: Url) -> Result<Self> {
        require_http(&base_url)?;
        Ok(Self {
            http: client_builder()
                .no_proxy()
                .build()
                .context("creating Radio Browser client")?,
            bases: vec![base_url],
        })
    }

    /// Search by station name, tag, or two-letter country code.
    pub async fn search(&self, filters: StationSearch<'_>) -> Result<Vec<Station>> {
        let country = filters.country_code.map(str::to_ascii_uppercase);
        let limit = filters.limit.map(|limit| limit.to_string());
        let query: Vec<_> = [
            ("name", filters.name),
            ("tag", filters.tag),
            ("countrycode", country.as_deref()),
            ("limit", limit.as_deref()),
        ]
        .into_iter()
        .filter_map(|(key, value)| Some((key, value?)))
        .collect();
        self.get_json(&["json", "stations", "search"], &query, true)
            .await
    }

    /// List stations ordered by vote count.
    pub async fn top_voted(&self, limit: u32) -> Result<Vec<Station>> {
        self.get_json(
            &["json", "stations", "topvote", &limit.to_string()],
            &[],
            true,
        )
        .await
    }

    /// List stations ordered by click count.
    pub async fn top_clicked(&self, limit: u32) -> Result<Vec<Station>> {
        self.get_json(
            &["json", "stations", "topclick", &limit.to_string()],
            &[],
            true,
        )
        .await
    }

    /// Notify the directory that playback was requested for a station.
    pub async fn count_click(&self, station_uuid: &str) -> Result<()> {
        #[derive(Deserialize)]
        struct ClickReply {
            ok: bool,
            message: Option<String>,
        }

        ensure!(
            !station_uuid.trim().is_empty(),
            "missing Radio Browser station UUID"
        );
        let reply: ClickReply = self
            .get_json(&["json", "url", station_uuid], &[], false)
            .await?;
        ensure!(
            reply.ok,
            "Radio Browser click was rejected: {}",
            reply.message.as_deref().unwrap_or("no reason supplied")
        );
        Ok(())
    }

    async fn get_json<T: DeserializeOwned>(
        &self,
        path: &[&str],
        query: &[(&str, &str)],
        read_only: bool,
    ) -> Result<T> {
        let mut last_error = None;
        for base in &self.bases {
            let mut url = endpoint(base, path)?;
            if !query.is_empty() {
                url.query_pairs_mut().extend_pairs(query);
            }
            let response = match self.http.get(url).send().await {
                Ok(response) => response,
                Err(error) if read_only || error.is_connect() => {
                    last_error = Some(error);
                    continue;
                }
                Err(error) => return Err(error).context("sending Radio Browser click"),
            };
            if read_only && response.status().is_server_error() {
                last_error = response.error_for_status().err();
                continue;
            }
            let (url, bytes) = read_body(response.error_for_status()?, MAX_RESULT_BYTES).await?;
            return serde_json::from_slice(&bytes)
                .with_context(|| format!("invalid Radio Browser JSON from {url}"));
        }
        Err(last_error.context("no Radio Browser servers configured")?)
            .context("no Radio Browser servers responded successfully")
    }
}
