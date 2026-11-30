use crate::i18n::trf;
use std::{collections::HashSet, future::Future, sync::Arc, thread, time::Duration};

use anyhow::{Context, Result, ensure};
use flick_network::{
    podcast::{PodcastClient, SearchResult},
    radio::{RadioClient, Station, StationSearch},
    shares::{self, Share},
    ssdp,
    upnp::{self, Resource, Service, UpnpClient},
};
use gpui::RenderImage;
use reqwest::Url;
use tokio::{sync::oneshot, task::JoinSet};

use crate::store::{PodcastSubscription, RadioStation};

const DISCOVERY_TIME: Duration = Duration::from_secs(3);

/// Runs network requests and artwork decoding away from the window thread.
pub(crate) struct Worker {
    runtime: tokio::runtime::Handle,
    _stop: oneshot::Sender<()>,
    radio: Arc<tokio::sync::OnceCell<RadioClient>>,
    artwork: Arc<tokio::sync::Semaphore>,
}

impl Worker {
    pub(crate) fn start() -> Result<Self> {
        // Creating the current-thread runtime does not start a worker pool.
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let handle = runtime.handle().clone();
        let (stop, stopped) = oneshot::channel();
        thread::Builder::new()
            .name("flick-network".into())
            .spawn(move || {
                let _ = runtime.block_on(stopped);
                runtime.shutdown_background();
            })
            .context("starting the network worker")?;
        Ok(Self {
            runtime: handle,
            _stop: stop,
            radio: Default::default(),
            artwork: Arc::new(tokio::sync::Semaphore::new(4)),
        })
    }

    pub(crate) fn request<T: Send + 'static>(
        &self,
        task: impl Future<Output = Result<T>> + Send + 'static,
    ) -> oneshot::Receiver<Result<T>> {
        let (mut send, receive) = oneshot::channel();
        self.runtime.spawn(async move {
            tokio::select! {
                _ = send.closed() => {}
                result = task => { let _ = send.send(result); }
            }
        });
        receive
    }

    pub(crate) async fn stations(
        radio: Arc<tokio::sync::OnceCell<RadioClient>>,
        query: String,
    ) -> Result<Vec<RadioStation>> {
        let client = radio.get_or_try_init(RadioClient::discover).await?;
        let stations = if query.is_empty() {
            client.top_voted(50).await?
        } else {
            client
                .search(StationSearch {
                    name: Some(&query),
                    limit: Some(50),
                    ..StationSearch::default()
                })
                .await?
        };
        Ok(stations
            .into_iter()
            .filter(|station| web_url(&station.url_resolved).is_some())
            .map(radio_station)
            .collect())
    }

    pub(crate) fn radio(&self) -> Arc<tokio::sync::OnceCell<RadioClient>> {
        self.radio.clone()
    }

    pub(crate) fn count_click(&self, id: String) {
        let radio = self.radio();
        self.runtime.spawn(async move {
            let result = async {
                let client = radio.get_or_try_init(RadioClient::discover).await?;
                client.count_click(&id).await
            }
            .await;
            if let Err(error) = result {
                tracing::debug!(%error, "Could not report radio playback");
            }
        });
    }

    pub(crate) fn artwork(&self, url: Url) -> oneshot::Receiver<Result<Arc<RenderImage>>> {
        let limit = self.artwork.clone();
        self.request(async move {
            let _permit = limit.acquire().await?;
            let mut response = reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(6))
                .build()?
                .get(url)
                .send()
                .await?
                .error_for_status()?;
            const MAX_BYTES: usize = 2 * 1024 * 1024;
            let mut bytes = Vec::new();
            while let Some(chunk) = response.chunk().await? {
                ensure!(
                    bytes.len() + chunk.len() <= MAX_BYTES,
                    "artwork is too large"
                );
                bytes.extend_from_slice(&chunk);
            }
            tokio::task::spawn_blocking(move || decode_artwork(&bytes)).await?
        })
    }
}

fn decode_artwork(bytes: &[u8]) -> Result<Arc<RenderImage>> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let mut pixels = reader.decode()?.thumbnail(144, 144).into_rgba8();
    // GPUI reads BGRA.
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Ok(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])))
}

#[derive(Clone)]
pub(crate) struct Server {
    pub name: String,
    pub directory: Service,
}

pub(crate) async fn media_servers() -> Result<Vec<Server>> {
    let replies = ssdp::discover(ssdp::MEDIA_SERVER, DISCOVERY_TIME).await?;
    let client = UpnpClient::new()?;
    let mut seen = HashSet::new();
    let mut requests = JoinSet::new();
    let limit = Arc::new(tokio::sync::Semaphore::new(8));
    for reply in replies {
        if seen.insert(reply.location.clone()) {
            let client = client.clone();
            let limit = limit.clone();
            requests.spawn(async move {
                let _permit = limit.acquire().await?;
                client.fetch_device(&reply.location).await
            });
        }
    }
    let mut servers = Vec::new();
    let mut last_error = None;
    seen.clear();
    while let Some(reply) = requests.join_next().await {
        match reply? {
            Ok(device) => {
                if let Some(directory) = device.service(upnp::CONTENT_DIRECTORY)
                    && seen.insert(directory.control_url.clone())
                {
                    servers.push(Server {
                        name: device.friendly_name.clone(),
                        directory: directory.clone(),
                    });
                }
            }
            Err(error) => {
                tracing::debug!(%error, "Could not read a media server description");
                last_error = Some(error);
            }
        }
    }
    if servers.is_empty()
        && let Some(error) = last_error
    {
        return Err(error);
    }
    servers.sort_by_cached_key(|server| server.name.to_lowercase());
    Ok(servers)
}

pub(crate) async fn shared_folders() -> Result<Vec<Share>> {
    Ok(unique_shares(shares::discover(DISCOVERY_TIME).await?))
}

fn unique_shares(shares: Vec<Share>) -> Vec<Share> {
    let mut seen = HashSet::new();
    shares
        .into_iter()
        .filter(|share| seen.insert(share.url.clone()))
        .collect()
}

pub(crate) async fn browse(server: Server, id: String) -> Result<Vec<upnp::Entry>> {
    Ok(UpnpClient::new()?
        .browse(&server.directory, &id)
        .await?
        .into_iter()
        .filter(|entry| match entry {
            upnp::Entry::Container(_) => true,
            upnp::Entry::Item(item) => media_resource(item).is_some(),
        })
        .collect())
}

pub(crate) fn media_resource(item: &upnp::Item) -> Option<&Resource> {
    fn media_mime(mime: &str) -> bool {
        mime.split_once('/').is_some_and(|(kind, _)| {
            kind.eq_ignore_ascii_case("video") || kind.eq_ignore_ascii_case("audio")
        })
    }
    let resources = || item.resources.iter().filter(|res| is_web(&res.url));
    let media_class = item.class.as_deref().is_some_and(|class| {
        class.starts_with("object.item.videoItem") || class.starts_with("object.item.audioItem")
    });
    resources()
        .find(|res| res.mime_type.as_deref().is_some_and(media_mime))
        .or_else(|| {
            resources().find(|res| match res.mime_type.as_deref() {
                Some(mime)
                    if mime
                        .split_once('/')
                        .is_some_and(|(kind, _)| kind.eq_ignore_ascii_case("image")) =>
                {
                    false
                }
                Some(mime) => media_class || mime == "application/octet-stream",
                None => {
                    media_class
                        || item
                            .class
                            .as_deref()
                            .is_none_or(|class| !class.starts_with("object.item.imageItem"))
                }
            })
        })
}

pub(crate) fn web_url(value: &str) -> Option<Url> {
    Url::parse(value).ok().filter(is_web)
}

fn is_web(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https") && url.has_host()
}

pub(crate) async fn connect_share(share: Share) -> Result<()> {
    #[cfg(target_os = "macos")]
    let opener = "open";
    #[cfg(target_os = "linux")]
    let opener = "xdg-open";
    #[cfg(windows)]
    let opener = "explorer";
    let mut command = std::process::Command::new(opener);
    command.arg(share.url.as_str());
    let status = tokio::time::timeout(
        Duration::from_secs(10),
        tokio::process::Command::from(command).status(),
    )
    .await
    .context("waiting for the system to open the share")??;
    // Explorer can return 1 after handing the request to the existing shell.
    ensure!(
        status.success() || (cfg!(windows) && status.code() == Some(1)),
        trf("system opener exited with {0}", &[&status])
    );
    Ok(())
}

fn radio_station(station: Station) -> RadioStation {
    RadioStation {
        id: station.station_uuid,
        name: station.name,
        url: station.url_resolved,
        country: station.country_code,
        codec: station.codec,
        bitrate: station.bitrate,
        favicon: station.favicon,
    }
}

pub(crate) fn radio_rows(
    favorites: &[RadioStation],
    directory: &[RadioStation],
) -> Vec<RadioStation> {
    let current: std::collections::HashMap<_, _> = directory
        .iter()
        .map(|station| (&station.id, station))
        .collect();
    let mut seen = HashSet::new();
    favorites
        .iter()
        .map(|station| current.get(&station.id).copied().unwrap_or(station))
        .chain(directory)
        .filter(|station| seen.insert(&station.id))
        .cloned()
        .collect()
}

pub(crate) async fn search_podcasts(query: String) -> Result<Vec<SearchResult>> {
    let mut seen = HashSet::new();
    Ok(PodcastClient::new()?
        .search(&query, 50)
        .await?
        .into_iter()
        .filter(|podcast| seen.insert(podcast.feed_url.clone()))
        .collect())
}

pub(crate) async fn podcast_episodes(
    podcast: PodcastSubscription,
) -> Result<Vec<flick_network::podcast::Episode>> {
    let url = web_url(&podcast.feed_url).context("invalid podcast feed URL")?;
    Ok(PodcastClient::new()?.fetch_feed(&url).await?.episodes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flick_network::shares::share_from_record;

    #[test]
    fn a_media_resource_wins_over_thumbnails_and_other_schemes() {
        let xml = r#"<DIDL-Lite xmlns:dc="http://purl.org/dc/elements/1.1/">
          <item id="1"><dc:title>千と千尋の神隠し</dc:title>
            <res protocolInfo="http-get:*:image/jpeg:*">/poster.jpg</res>
            <res protocolInfo="http-get:*:application/octet-stream:*">/original</res>
            <res protocolInfo="http-get:*:Video/mp4:*" duration="10:42:07">/video.mp4</res>
          </item>
          <item id="2"><class>object.item.audioItem.musicTrack</class>
            <res>rtsp://127.0.0.1/alternate</res><res>/track</res>
          </item>
          <item id="3"><class>object.item.imageItem</class>
            <res>/photo.jpg</res>
          </item>
        </DIDL-Lite>"#;
        let base = Url::parse("http://127.0.0.1/upnp/").unwrap();
        let entries = upnp::parse_didl_lite(xml, &base).unwrap();
        let resources: Vec<_> = entries
            .iter()
            .filter_map(|entry| match entry {
                upnp::Entry::Item(item) => media_resource(item),
                _ => None,
            })
            .collect();
        assert_eq!(resources.len(), 2);
        assert_eq!(resources[0].url.path(), "/video.mp4");
        assert_eq!(resources[0].duration_seconds, Some(38_527.));
        assert_eq!(resources[1].url.path(), "/track");
        assert!(web_url("file:///tmp/audio").is_none());
    }

    #[test]
    fn shared_folders_collapse_addresses_for_the_same_url() {
        let make = |ty, address: &str, port| {
            share_from_record(ty, "office.local.", address.parse().unwrap(), port).unwrap()
        };
        let shares = unique_shares(vec![
            make("_smb._tcp", "127.0.0.1", 445),
            make("_smb._tcp", "::1", 445),
            make("_smb._tcp", "::1", 1445),
            make("_nfs._tcp", "::1", 2049),
        ]);
        assert_eq!(shares.len(), 3);
        assert_eq!(shares[0].url.as_str(), "smb://office.local/");
        assert_eq!(shares[1].url.as_str(), "smb://office.local:1445/");
        assert_eq!(shares[2].url.as_str(), "nfs://office.local/");
    }

    #[test]
    fn favorites_come_first_and_refresh_without_duplicate_rows() {
        let station = |id: usize, name: String| RadioStation {
            id: id.to_string(),
            name,
            url: "http://127.0.0.1/audio".to_owned(),
            country: Some("MY".to_owned()),
            codec: Some("AAC".to_owned()),
            bitrate: 128,
            favicon: None,
        };
        let favorites = vec![
            station(10_000, "🎬 Family Trip 2024 🏖️ Radio".to_owned()),
            station(9_999, "Old name".to_owned()),
        ];
        let directory: Vec<_> = (0..10_000)
            .map(|id| station(id, format!("千と千尋の神隠し {id}")))
            .collect();
        let rows = radio_rows(&favorites, &directory);
        assert_eq!(rows.len(), 10_001);
        assert_eq!(rows[0], favorites[0]);
        assert_eq!(rows[1], directory[9_999]);
        assert_eq!(rows[2], directory[0]);
        assert_eq!(rows[10_000], directory[9_998]);
    }

    #[test]
    fn artwork_decodes_from_a_local_fixture_and_rejects_bad_bytes() {
        let image = image::RgbaImage::from_pixel(300, 150, image::Rgba([230, 75, 20, 255]));
        let mut encoded = std::io::Cursor::new(Vec::new());
        image
            .write_to(&mut encoded, image::ImageFormat::Png)
            .unwrap();

        let artwork = decode_artwork(encoded.get_ref()).unwrap();
        assert_eq!(artwork.size(0), gpui::size(144.into(), 72.into()));
        assert!(decode_artwork(b"missing artwork").is_err());
    }
}
