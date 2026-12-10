//! Serve local files and generated media over HTTP on the receiver's network.

use std::{
    collections::{HashMap, hash_map::Entry},
    io::SeekFrom,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result, bail};
use axum::{
    Router,
    body::{Body, Bytes},
    extract::{Path as RoutePath, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::Response,
    routing::get,
};
use if_addrs::{IfAddr, IfOperStatus, get_if_addrs};
use tokio::{
    fs::File,
    io::{AsyncReadExt, AsyncSeekExt},
    net::TcpListener,
    sync::{RwLock, oneshot},
};
use tokio_util::io::ReaderStream;

use crate::browser::{self, BrowserPage};

type Resources = Arc<RwLock<HashMap<String, Resource>>>;

#[derive(Clone)]
struct Resource {
    content_type: HeaderValue,
    source: Source,
    /// What a browser's player page shows; see [`MediaServer::set_page`].
    page: Option<Arc<BrowserPage>>,
}

#[derive(Clone)]
enum Source {
    File(PathBuf),
    Bytes(Bytes),
    /// The files in a folder, each at `/media/{token}/{name}`, such as an
    /// HLS playlist and the segments written beside it.
    Folder(PathBuf),
}

enum Opened {
    File(File),
    Bytes(Bytes),
}

impl Source {
    async fn open(self) -> std::io::Result<(Opened, u64)> {
        match self {
            Self::File(path) => {
                let file = File::open(path).await?;
                let metadata = file.metadata().await?;
                if !metadata.is_file() {
                    return Err(std::io::Error::other("Cast media path is no longer a file"));
                }
                Ok((Opened::File(file), metadata.len()))
            }
            Self::Folder(_) => Err(std::io::Error::from(std::io::ErrorKind::NotFound)),
            Self::Bytes(bytes) => {
                let length = bytes.len() as u64;
                Ok((Opened::Bytes(bytes), length))
            }
        }
    }
}

/// A registered media resource. The URL and token grant access while registered.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ServedMedia {
    /// The HTTP URL to send to the receiver.
    pub url: String,
    /// The MIME type to use in the Cast load request.
    pub content_type: String,
    /// The opaque token to pass to [`MediaServer::remove`].
    pub token: String,
}

/// An HTTP server for registered Cast media. Dropping it shuts down the server
/// after any in-flight responses finish.
///
/// A browser that opens a registered file's or HLS playlist's URL as a page
/// gets a player page for it instead (see [`BrowserPage`]); everything else,
/// including the page's own `<video>` element, gets the media.
pub struct MediaServer {
    port: u16,
    resources: Resources,
    _shutdown: oneshot::Sender<()>,
}

impl MediaServer {
    /// Listens on all IPv4 interfaces. Pass port zero for an OS-assigned port.
    pub async fn start(port: u16) -> Result<Self> {
        Self::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port)).await
    }

    /// Listens on all IPv4 interfaces and also answers `routes`, such as a
    /// conversion a [`BrowserPage`] names. They must not use the `/media`
    /// and `/web` paths, which the server answers itself.
    pub async fn start_with(port: u16, routes: Router) -> Result<Self> {
        Self::bind_with(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port), routes).await
    }

    /// Listens on a specific IPv4 interface and port.
    pub async fn bind(address: SocketAddrV4) -> Result<Self> {
        Self::bind_with(address, Router::new()).await
    }

    /// Listens on a specific IPv4 interface and port, and also answers
    /// `routes`; see [`MediaServer::start_with`].
    pub async fn bind_with(address: SocketAddrV4, routes: Router) -> Result<Self> {
        let listener = TcpListener::bind(address)
            .await
            .with_context(|| format!("bind Cast media server to {address}"))?;
        let port = listener.local_addr()?.port();
        let resources = Resources::default();
        let router = Router::new()
            .route("/media/{token}", get(media).options(preflight))
            .route("/media/{token}/{name}", get(folder_file).options(preflight))
            .with_state(resources.clone())
            .route("/web/{name}", get(browser::asset))
            .merge(routes);
        let (shutdown, signal) = oneshot::channel();
        tokio::spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    let _ = signal.await;
                })
                .await;
        });
        Ok(Self {
            port,
            resources,
            _shutdown: shutdown,
        })
    }

    /// Returns the bound TCP port.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Registers a file for streaming and builds its URL with the supplied host.
    /// The file must remain available while the receiver uses it.
    pub async fn serve_file(&self, path: impl AsRef<Path>, host: Ipv4Addr) -> Result<ServedMedia> {
        let path = path.as_ref();
        let file_type = HeaderValue::from_static(content_type(path));
        let path = tokio::fs::canonicalize(path)
            .await
            .with_context(|| format!("resolve Cast media file {}", path.display()))?;
        if !tokio::fs::metadata(&path).await?.is_file() {
            bail!("Cast media path is not a file: {}", path.display());
        }
        self.register(Source::File(path), file_type, host).await
    }

    /// Registers in-memory media such as a generated WebVTT subtitle.
    pub async fn serve_bytes(
        &self,
        bytes: impl Into<Bytes>,
        content_type: &str,
        host: Ipv4Addr,
    ) -> Result<ServedMedia> {
        let content_type = HeaderValue::from_str(content_type).context("invalid Cast MIME type")?;
        self.register(Source::Bytes(bytes.into()), content_type, host)
            .await
    }

    /// Registers the files in `folder` (not its subfolders), each at the
    /// returned URL followed by `/` and its name, read as they are when
    /// asked for, so files written later, such as live HLS segments, are
    /// served too.
    pub async fn serve_folder(
        &self,
        folder: impl AsRef<Path>,
        host: Ipv4Addr,
    ) -> Result<ServedMedia> {
        let folder = tokio::fs::canonicalize(folder.as_ref())
            .await
            .with_context(|| format!("resolve served folder {}", folder.as_ref().display()))?;
        if !tokio::fs::metadata(&folder).await?.is_dir() {
            bail!("Served path is not a folder: {}", folder.display());
        }
        self.register(
            Source::Folder(folder),
            HeaderValue::from_static("text/html"),
            host,
        )
        .await
    }

    /// Revokes a token for subsequent requests. Returns whether it was registered.
    pub async fn remove(&self, token: &str) -> bool {
        self.resources.write().await.remove(token).is_some()
    }

    /// Sets what the player page shows for a registered file or folder: its
    /// title, the codecs that decide whether a browser can play it as it
    /// is, and a conversion for browsers that can't. Without one, the page
    /// shows the file's name and asks the browser about its container
    /// alone. Returns whether the token was registered.
    pub async fn set_page(&self, token: &str, page: BrowserPage) -> bool {
        match self.resources.write().await.get_mut(token) {
            Some(resource) => {
                resource.page = Some(Arc::new(page));
                true
            }
            None => false,
        }
    }

    async fn register(
        &self,
        source: Source,
        content_type: HeaderValue,
        host: Ipv4Addr,
    ) -> Result<ServedMedia> {
        let mime = content_type.to_str().context("invalid Cast MIME type")?;
        let mut resources = self.resources.write().await;
        loop {
            let mut random = [0u8; 24];
            getrandom::fill(&mut random)
                .map_err(|error| anyhow::anyhow!("generate Cast media token: {error}"))?;
            let token = random.map(|byte| format!("{byte:02x}")).concat();
            if let Entry::Vacant(entry) = resources.entry(token.clone()) {
                let served = ServedMedia {
                    url: format!("http://{host}:{}/media/{token}", self.port),
                    content_type: mime.to_owned(),
                    token,
                };
                entry.insert(Resource {
                    source,
                    content_type,
                    page: None,
                });
                return Ok(served);
            }
        }
    }
}

/// Returns a MIME type for a media or subtitle file extension.
pub fn content_type(path: impl AsRef<Path>) -> &'static str {
    let extension = path
        .as_ref()
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match extension.as_str() {
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "avi" => "video/x-msvideo",
        "mpg" | "mpeg" | "vob" => "video/mpeg",
        "ts" | "mts" | "m2ts" => "video/mp2t",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        "wav" => "audio/wav",
        "ogg" | "opus" => "audio/ogg",
        "vtt" => "text/vtt",
        "m3u8" => "application/vnd.apple.mpegurl",
        "srt" => "application/x-subrip",
        _ => "application/octet-stream",
    }
}

/// Finds a local IPv4 address on the device's subnet, preferring the most
/// specific match. Falls back to the IPv4 source address of the default route.
pub fn local_ipv4_for(device: SocketAddr) -> Result<Ipv4Addr> {
    let ipv4 = match device {
        SocketAddr::V4(device) => Some(*device.ip()),
        SocketAddr::V6(device) => device.ip().to_ipv4_mapped(),
    };
    if let Some(device) = ipv4 {
        let matching = get_if_addrs()
            .unwrap_or_default()
            .into_iter()
            .filter(|interface| {
                matches!(
                    interface.oper_status,
                    IfOperStatus::Up | IfOperStatus::Unknown
                )
            })
            .filter_map(|interface| match interface.addr {
                IfAddr::V4(address) => Some((address.ip, address.netmask)),
                IfAddr::V6(_) => None,
            });
        if let Some(address) = on_subnet(device, matching) {
            return Ok(address);
        }
    }

    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    // A UDP connect selects a route without sending a datagram. Use an address
    // reserved for documentation to query routing without a public service.
    socket
        .connect((Ipv4Addr::new(192, 0, 2, 1), 9))
        .context("find the default IPv4 route for Cast media")?;
    match socket.local_addr()? {
        SocketAddr::V4(address) if !address.ip().is_unspecified() => Ok(*address.ip()),
        _ => bail!("no local IPv4 address for Cast media"),
    }
}

fn on_subnet(
    device: Ipv4Addr,
    addresses: impl IntoIterator<Item = (Ipv4Addr, Ipv4Addr)>,
) -> Option<Ipv4Addr> {
    let device = u32::from(device);
    addresses
        .into_iter()
        .filter(|&(ip, mask)| {
            let mask = u32::from(mask);
            mask != 0 && !ip.is_unspecified() && u32::from(ip) & mask == device & mask
        })
        .max_by_key(|&(_, mask)| u32::from(mask).count_ones())
        .map(|(ip, _)| ip)
}

async fn preflight() -> Response {
    let mut response = response(StatusCode::NO_CONTENT, Body::empty());
    let headers = response.headers_mut();
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, HEAD, OPTIONS"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("Range"),
    );
    response
}

/// A file in a served folder: a plain name, never a path out of it.
async fn folder_file(
    State(resources): State<Resources>,
    RoutePath((token, name)): RoutePath<(String, String)>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    let folder = match resources.read().await.get(&token).map(|r| r.source.clone()) {
        Some(Source::Folder(folder)) => folder,
        _ => return response(StatusCode::NOT_FOUND, Body::empty()),
    };
    let plain = !name.is_empty()
        && !name.starts_with('.')
        && !name.contains(['/', '\\', '\0'])
        && Path::new(&name)
            .file_name()
            .is_some_and(|file| file == name.as_str());
    if !plain {
        return response(StatusCode::NOT_FOUND, Body::empty());
    }
    let playlist = name.ends_with(".m3u8");
    if playlist && method == Method::GET && browser::wants_page(&headers) {
        let page = resources
            .read()
            .await
            .get(&token)
            .and_then(|resource| resource.page.clone());
        let stream = format!("/media/{token}/{name}");
        return browser::page(&browser::Config::Stream {
            title: page.as_ref().map_or("", |page| page.title.as_str()),
            stream: &stream,
            hlsjs: browser::HLS_JS_PATH,
        });
    }
    let path = folder.join(&name);
    let source = if playlist {
        match tokio::fs::read_to_string(&path).await {
            Ok(text) => Source::Bytes(start_at_beginning(text).into()),
            Err(_) => return response(StatusCode::NOT_FOUND, Body::empty()),
        }
    } else {
        Source::File(path)
    };
    let resource = Resource {
        content_type: HeaderValue::from_static(content_type(&name)),
        source,
        page: None,
    };
    let mut served = serve(resource, method, headers).await;
    if playlist {
        let headers = served.headers_mut();
        // A live playlist grows; players must ask again.
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
        headers.insert(header::VARY, HeaderValue::from_static(browser::VARY));
    }
    served
}

/// An event playlist, one an encoder is still adding to, made to start at
/// its beginning. Players otherwise start one near its end, as for live
/// television, but a file converts faster than it plays, so its end is
/// far ahead of the moment streaming started.
fn start_at_beginning(playlist: String) -> String {
    let event = playlist
        .lines()
        .any(|line| line.trim() == "#EXT-X-PLAYLIST-TYPE:EVENT");
    if !event || playlist.contains("#EXT-X-START:") {
        return playlist;
    }
    match playlist.split_once('\n') {
        Some((first, rest)) if first.trim() == "#EXTM3U" => {
            format!("{first}\n#EXT-X-START:TIME-OFFSET=0\n{rest}")
        }
        _ => playlist,
    }
}

async fn media(
    State(resources): State<Resources>,
    RoutePath(token): RoutePath<String>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    let resource = resources.read().await.get(&token).cloned();
    let Some(resource) = resource else {
        return response(StatusCode::NOT_FOUND, Body::empty());
    };
    let playable = match (&resource.source, resource.content_type.to_str()) {
        (Source::File(path), Ok(mime))
            if mime.starts_with("video/") || mime.starts_with("audio/") =>
        {
            Some(path.clone())
        }
        _ => None,
    };
    let Some(path) = playable else {
        return serve(resource, method, headers).await;
    };
    if method == Method::GET && browser::wants_page(&headers) {
        return file_page(&token, &path, &resource);
    }
    let mut served = serve(resource, method, headers).await;
    served
        .headers_mut()
        .insert(header::VARY, HeaderValue::from_static(browser::VARY));
    served
}

/// The player page for a served file.
fn file_page(token: &str, path: &Path, resource: &Resource) -> Response {
    let page = resource.page.as_deref();
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (video, audio, video_known) = match page {
        Some(page) => (
            page.video_codec.as_deref(),
            page.audio_codec.as_deref(),
            true,
        ),
        None => (None, None, false),
    };
    let format = browser::format(path, video, audio);
    let has_video = if video_known {
        video.is_some()
    } else {
        resource
            .content_type
            .to_str()
            .is_ok_and(|mime| mime.starts_with("video/"))
    };
    let src = format!("/media/{token}");
    browser::page(&browser::Config::File {
        title: page
            .map(|page| page.title.as_str())
            .filter(|title| !title.is_empty())
            .unwrap_or(&name),
        src: &src,
        mime: format.mime,
        codecs: format.codecs.as_deref(),
        unplayable: format.unplayable,
        video: has_video,
        converted: page.and_then(|page| page.converted.as_deref()),
        hlsjs: browser::HLS_JS_PATH,
    })
}

async fn serve(resource: Resource, method: Method, headers: HeaderMap) -> Response {
    let (opened, length) = match resource.source.open().await {
        Ok(opened) => opened,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return response(StatusCode::NOT_FOUND, Body::empty());
        }
        Err(_) => return response(StatusCode::INTERNAL_SERVER_ERROR, Body::empty()),
    };

    let mut ranges = headers.get_all(header::RANGE).iter();
    let (start, size, partial) = match ranges.next() {
        Some(range) if method == Method::GET => {
            match parse_range(range, length).filter(|_| ranges.next().is_none()) {
                Some((start, end)) => (start, end - start + 1, true),
                None => {
                    let mut response = response(StatusCode::RANGE_NOT_SATISFIABLE, Body::empty());
                    response.headers_mut().insert(
                        header::CONTENT_RANGE,
                        HeaderValue::from_str(&format!("bytes */{length}")).expect("numeric range"),
                    );
                    return response;
                }
            }
        }
        _ => (0, length, false),
    };

    let body = if method == Method::HEAD {
        Body::empty()
    } else {
        match opened {
            Opened::File(mut file) => {
                if start != 0 && file.seek(SeekFrom::Start(start)).await.is_err() {
                    return response(StatusCode::INTERNAL_SERVER_ERROR, Body::empty());
                }
                Body::from_stream(ReaderStream::new(file.take(size)))
            }
            Opened::Bytes(bytes) => {
                Body::from(bytes.slice(start as usize..(start + size) as usize))
            }
        }
    };
    let mut response = response(
        if partial {
            StatusCode::PARTIAL_CONTENT
        } else {
            StatusCode::OK
        },
        body,
    );
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, resource.content_type);
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(size));
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    if partial {
        let end = start + (size - 1);
        headers.insert(
            header::CONTENT_RANGE,
            HeaderValue::from_str(&format!("bytes {start}-{end}/{length}")).expect("numeric range"),
        );
    }
    response
}

fn response(status: StatusCode, body: Body) -> Response {
    let mut response = Response::new(body);
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    headers.insert(
        header::ACCESS_CONTROL_EXPOSE_HEADERS,
        HeaderValue::from_static("Accept-Ranges, Content-Range"),
    );
    response
}

fn parse_range(header: &HeaderValue, length: u64) -> Option<(u64, u64)> {
    let (unit, range) = header.to_str().ok()?.split_once('=')?;
    if !unit.eq_ignore_ascii_case("bytes") || length == 0 {
        return None;
    }
    let (start, end) = range.split_once('-')?;
    if start.is_empty() {
        let suffix = parse_offset(end)?;
        return (suffix != 0).then_some((length.saturating_sub(suffix), length - 1));
    }
    let start = parse_offset(start)?;
    let end = if end.is_empty() {
        length - 1
    } else {
        parse_offset(end)?.min(length - 1)
    };
    (start <= end).then_some((start, end))
}

fn parse_offset(value: &str) -> Option<u64> {
    if value.bytes().all(|byte| byte.is_ascii_digit()) {
        value.parse().ok()
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_playlists_start_at_their_beginning() {
        let event =
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-PLAYLIST-TYPE:EVENT\n#EXTINF:4,\nstream0.ts\n";
        assert_eq!(
            start_at_beginning(event.into()),
            "#EXTM3U\n#EXT-X-START:TIME-OFFSET=0\n#EXT-X-VERSION:3\n#EXT-X-PLAYLIST-TYPE:EVENT\n#EXTINF:4,\nstream0.ts\n"
        );
        // Finished, live, and already-marked playlists are left as they are.
        for playlist in [
            "#EXTM3U\n#EXT-X-PLAYLIST-TYPE:VOD\n",
            "#EXTM3U\n#EXTINF:4,\nstream0.ts\n",
            "#EXTM3U\n#EXT-X-START:TIME-OFFSET=-12\n#EXT-X-PLAYLIST-TYPE:EVENT\n",
            "",
        ] {
            assert_eq!(start_at_beginning(playlist.into()), playlist);
        }
    }

    #[test]
    fn selects_the_most_specific_subnet() {
        let local = [
            (
                "192.168.5.1".parse().unwrap(),
                "255.255.255.0".parse().unwrap(),
            ),
            (
                "192.168.5.65".parse().unwrap(),
                "255.255.255.192".parse().unwrap(),
            ),
            ("10.0.0.1".parse().unwrap(), "255.0.0.0".parse().unwrap()),
        ];
        assert_eq!(
            on_subnet("192.168.5.70".parse().unwrap(), local),
            Some("192.168.5.65".parse().unwrap())
        );
        assert_eq!(on_subnet("172.16.1.22".parse().unwrap(), local), None);
    }
}
