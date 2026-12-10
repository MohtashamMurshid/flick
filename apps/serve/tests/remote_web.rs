//! Browsers on loopback: HTTPS and plain HTTP on one port, CORS for the
//! allowed origins only, and watch tickets that read media and nothing
//! else. The certificate is a test one for `localhost`, signed by a test CA
//! in `fixtures/tls`. Nothing here reaches beyond 127.0.0.1.

use anyhow::{Context, Result, ensure};
use flick_remote::{
    auth,
    protocol::{self, Hello, Library, WatchTicket, paths},
    server::{Server, ServerConfig, Sources},
    tls::Certificate,
    web::WebAccess,
};
use reqwest::{Method, StatusCode, header};
use std::{path::PathBuf, time::Duration};
use tempfile::TempDir;

const ALLOWED: &str = "https://flick.mohtasham.dev";
const VIDEO_SIZE: usize = 300_000;

fn pattern(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8).collect()
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/tls")
        .join(name)
}

struct Web {
    server: Server,
    token: String,
    /// `http://127.0.0.1:<port>`.
    plain: String,
    /// `https://localhost:<port>`, the same port.
    secure: String,
    /// Trusts only the test CA, and sends `localhost` to the server.
    client: reqwest::Client,
    _root: TempDir,
}

impl Web {
    async fn start(https: Option<Certificate>) -> Result<Self> {
        let root = tempfile::tempdir()?;
        let media = root.path().join("media");
        std::fs::create_dir_all(&media)?;
        std::fs::write(media.join("Film.mp4"), pattern(VIDEO_SIZE))?;
        let state = root.path().join("state");
        let token = auth::load_or_create_token(&state, false)?;
        let server = Server::start(ServerConfig {
            bind: "127.0.0.1:0".parse().unwrap(),
            token: token.clone(),
            name: "Web Mini".into(),
            sources: Sources::Folders(vec![media]),
            poster_cache: None,
            state_dir: state.clone(),
            ffmpeg: Some(state.join("no-ffmpeg")),
            max_transcodes: 1,
            transfers: None,
            pairing: None,
            advertise_hardware: false,
            web: Some(WebAccess::with_origins([])?),
            https,
        })
        .await?;
        let addr = server.addr();
        let ca = reqwest::Certificate::from_pem(&std::fs::read(fixture("ca.pem"))?)?;
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(20))
            .tls_certs_only([ca])
            .resolve("localhost", addr)
            .build()?;
        Ok(Self {
            plain: format!("http://{addr}"),
            secure: format!("https://localhost:{}", addr.port()),
            server,
            token,
            client,
            _root: root,
        })
    }

    async fn start_https() -> Result<Self> {
        Self::start(Some(Certificate::Files {
            cert: fixture("localhost.pem"),
            key: fixture("localhost.key"),
            name: "localhost".into(),
        }))
        .await
    }

    fn request(&self, method: Method, url: String) -> reqwest::RequestBuilder {
        self.client
            .request(method, url)
            .header(header::AUTHORIZATION, protocol::bearer(&self.token))
    }

    async fn film(&self, base: &str) -> Result<String> {
        let library: Library = self
            .request(Method::GET, format!("{base}{}", paths::library()))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(library
            .videos
            .into_iter()
            .find(|video| video.file_name == "Film.mp4")
            .context("Film.mp4 is listed")?
            .id)
    }

    async fn ticket(&self) -> Result<WatchTicket> {
        Ok(self
            .request(Method::POST, format!("{}/v1/watch", self.secure))
            .header(header::ORIGIN, ALLOWED)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?)
    }
}

#[tokio::test]
async fn one_port_speaks_http_to_flick_and_https_to_browsers() -> Result<()> {
    let web = Web::start_https().await?;
    let url = format!("https://localhost:{}", web.server.addr().port());
    ensure!(
        web.server.web() == Some(Ok(url.as_str())),
        "{:?}",
        web.server.web()
    );

    // Flick's own clients keep plain HTTP.
    let hello: Hello = web
        .client
        .get(format!("{}{}", web.plain, paths::hello()))
        .send()
        .await?
        .json()
        .await?;
    ensure!(hello.web.as_deref() == Some(url.as_str()), "{hello:?}");
    let film = web.film(&web.plain).await?;

    // The same port answers HTTPS with the certificate, for every route.
    let hello: Hello = web
        .client
        .get(format!("{}{}", web.secure, paths::hello()))
        .send()
        .await?
        .json()
        .await?;
    ensure!(hello.server_name == "Web Mini", "{hello:?}");
    ensure!(
        web.film(&web.secure).await? == film,
        "the same ids over HTTPS"
    );
    let response = web
        .request(
            Method::GET,
            format!("{}{}", web.secure, paths::media(&film)),
        )
        .header(header::RANGE, "bytes=100-199")
        .send()
        .await?;
    ensure!(
        response.status() == StatusCode::PARTIAL_CONTENT,
        "{}",
        response.status()
    );
    ensure!(response.bytes().await?[..] == pattern(VIDEO_SIZE)[100..200]);

    // A connection that never finishes its handshake holds up no one.
    let stalled = tokio::net::TcpStream::connect(web.server.addr()).await?;
    stalled.writable().await?;
    let quick = tokio::time::timeout(
        Duration::from_secs(5),
        web.client
            .get(format!("{}{}", web.secure, paths::hello()))
            .send(),
    )
    .await
    .context("a new connection is served while another waits")??;
    ensure!(quick.status() == StatusCode::OK);
    drop(stalled);

    web.server.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn only_allowed_origins_get_cors() -> Result<()> {
    let web = Web::start_https().await?;
    let preflight = |origin: &'static str| {
        web.client
            .request(
                Method::OPTIONS,
                format!("{}{}", web.secure, paths::library()),
            )
            .header(header::ORIGIN, origin)
            .header(header::ACCESS_CONTROL_REQUEST_METHOD, "GET")
            .header(header::ACCESS_CONTROL_REQUEST_HEADERS, "authorization")
            .header("access-control-request-private-network", "true")
            .send()
    };
    let allowed = preflight(ALLOWED).await?;
    ensure!(
        allowed.status() == StatusCode::NO_CONTENT,
        "{}",
        allowed.status()
    );
    let headers = allowed.headers();
    ensure!(headers[header::ACCESS_CONTROL_ALLOW_ORIGIN] == ALLOWED);
    ensure!(
        headers[header::ACCESS_CONTROL_ALLOW_HEADERS]
            .to_str()?
            .contains("authorization")
    );
    ensure!(headers["access-control-allow-private-network"] == "true");

    // Another site gets no permission, preflight or not.
    let other = preflight("https://evil.example").await?;
    ensure!(
        !other
            .headers()
            .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN),
        "{:?}",
        other.headers()
    );
    let response = web
        .request(Method::GET, format!("{}{}", web.secure, paths::library()))
        .header(header::ORIGIN, "https://evil.example")
        .send()
        .await?;
    ensure!(
        !response
            .headers()
            .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN)
    );

    // An allowed page reads answers, errors included.
    let response = web
        .request(Method::GET, format!("{}{}", web.secure, paths::library()))
        .header(header::ORIGIN, ALLOWED)
        .send()
        .await?;
    ensure!(response.status() == StatusCode::OK);
    ensure!(response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN] == ALLOWED);
    let unpaired = web
        .client
        .get(format!("{}{}", web.secure, paths::library()))
        .header(header::ORIGIN, ALLOWED)
        .send()
        .await?;
    ensure!(unpaired.status() == StatusCode::UNAUTHORIZED);
    ensure!(unpaired.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN] == ALLOWED);

    web.server.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_watch_ticket_reads_media_and_nothing_else() -> Result<()> {
    let web = Web::start_https().await?;
    let film = web.film(&web.secure).await?;
    let WatchTicket { ticket, expires_in } = web.ticket().await?;
    ensure!(expires_in == 12 * 60 * 60, "{expires_in}");
    let base = format!("{}/v1/w/{ticket}", web.secure);

    // A video element sends no token: the ticket in the path stands in.
    let response = web
        .client
        .get(format!("{base}/media/{film}"))
        .header(header::RANGE, "bytes=1000-1099")
        .send()
        .await?;
    ensure!(
        response.status() == StatusCode::PARTIAL_CONTENT,
        "{}",
        response.status()
    );
    ensure!(response.bytes().await?[..] == pattern(VIDEO_SIZE)[1000..1100]);
    let head = web
        .client
        .head(format!("{base}/media/{film}"))
        .send()
        .await?;
    ensure!(head.status() == StatusCode::OK);
    ensure!(head.headers()[header::CONTENT_LENGTH] == VIDEO_SIZE.to_string().as_str());

    // Routes a ticket may read answer as they do with the token.
    let poster = web
        .client
        .get(format!("{base}/poster/{film}"))
        .send()
        .await?;
    let message = poster.text().await?;
    ensure!(message.contains("no poster yet"), "{message}");
    let tier = web
        .client
        .get(format!("{base}/hls/{film}/720p/index.m3u8"))
        .send()
        .await?;
    ensure!(
        tier.status() != StatusCode::NOT_FOUND || !tier.text().await?.contains("expired"),
        "the HLS route is reached"
    );

    // Everything else is out of reach, whatever the method.
    for (method, path) in [
        (Method::GET, "library".to_owned()),
        (Method::GET, format!("progress/{film}")),
        (Method::PUT, format!("progress/{film}")),
        (Method::POST, "watch".to_owned()),
        (Method::GET, "transfers".to_owned()),
        (Method::GET, format!("hash/{film}")),
        (Method::DELETE, format!("media/{film}")),
    ] {
        let response = web
            .client
            .request(method.clone(), format!("{base}/{path}"))
            .send()
            .await?;
        ensure!(
            response.status() == StatusCode::NOT_FOUND,
            "{method} {path}: {}",
            response.status()
        );
    }

    // A changed ticket, or one under another token, reads nothing.
    let mut forged = ticket.clone().into_bytes();
    forged[40] = if forged[40] == b'0' { b'1' } else { b'0' };
    let forged = String::from_utf8(forged)?;
    for bad in [forged.as_str(), "0000", ""] {
        let response = web
            .client
            .get(format!("{}/v1/w/{bad}/media/{film}", web.secure))
            .send()
            .await?;
        ensure!(
            response.status() == StatusCode::NOT_FOUND,
            "{bad}: {}",
            response.status()
        );
    }

    // Tickets also work over plain HTTP, for players on the tailnet.
    let response = web
        .client
        .get(format!("{}/v1/w/{ticket}/media/{film}", web.plain))
        .header(header::RANGE, "bytes=0-9")
        .send()
        .await?;
    ensure!(response.status() == StatusCode::PARTIAL_CONTENT);

    // Asking for a ticket needs the token.
    let refused = web
        .client
        .post(format!("{}/v1/watch", web.secure))
        .send()
        .await?;
    ensure!(refused.status() == StatusCode::UNAUTHORIZED);

    web.server.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn without_a_certificate_the_server_still_serves_flick() -> Result<()> {
    let web = Web::start(Some(Certificate::Files {
        cert: fixture("missing.pem"),
        key: fixture("missing.key"),
        name: "localhost".into(),
    }))
    .await?;
    let problem = match web.server.web() {
        Some(Err(problem)) => problem.to_owned(),
        other => anyhow::bail!("{other:?}"),
    };
    ensure!(problem.contains("missing.pem"), "{problem}");
    let hello: Hello = web
        .client
        .get(format!("{}{}", web.plain, paths::hello()))
        .send()
        .await?
        .json()
        .await?;
    ensure!(hello.web.is_none(), "{hello:?}");
    web.film(&web.plain).await?;
    web.server.shutdown().await;
    Ok(())
}
