//! Telling the user when a newer Flick is out.
//!
//! While Settings → Updates → "Check for updates" is on, a worker thread asks
//! GitHub for the latest release once at launch and every 12 hours after.
//! That is one HTTPS request to `api.github.com`, which sees the
//! user's IP address and Flick's version in the User-Agent. Nothing is
//! downloaded or installed here: the library shows a notice whose Download
//! button opens this platform's release file in the browser.

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use std::{
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::Duration,
};

/// GitHub's latest published release; drafts and pre-releases never appear.
const LATEST_URL: &str = "https://api.github.com/repos/MohtashamMurshid/flick/releases/latest";
/// Replaces [`LATEST_URL`], for checking the notice against a local server.
const URL_VARIABLE: &str = "FLICK_UPDATE_URL";
/// How long one check may take.
const TIMEOUT: Duration = Duration::from_secs(15);
/// Between checks while Flick stays open.
const INTERVAL: Duration = Duration::from_secs(12 * 60 * 60);
/// A release listing is a few kilobytes; anything far larger is not one.
const MAX_BODY: usize = 1024 * 1024;
/// The release file built for this platform. Others build from source, so
/// their notice links to the release page instead. A release made before a
/// platform had builds has no file for it, and the notice links there too.
const ASSET: Option<&str> = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    Some("Flick-macOS-arm64.dmg")
} else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
    Some("Flick-macOS-x86_64.dmg")
} else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
    Some("Flick-Windows-x86_64-setup.exe")
} else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    Some("Flick-Linux-x86_64.tar.gz")
} else {
    None
};

/// A release newer than this build.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Update {
    /// Without the tag's `v`, such as `0.2.0`.
    pub version: String,
    /// The release page, with its notes.
    pub page: String,
    /// This platform's release file, when releases carry one.
    pub download: Option<String>,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

/// `major.minor.patch` from a version or tag such as `v1.2.3-beta.1`. A
/// pre-release suffix is dropped, which is enough here because the latest
/// release is never a pre-release.
fn numbers(version: &str) -> Option<(u64, u64, u64)> {
    let core = version
        .trim()
        .trim_start_matches('v')
        .split(['-', '+'])
        .next()?;
    let mut parts = core.split('.').map(|part| part.parse::<u64>().ok());
    let triple = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(triple)
}

/// Whether `candidate` is a later version than `current`. Unreadable
/// versions never count as newer.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    matches!((numbers(candidate), numbers(current)), (Some(new), Some(old)) if new > old)
}

/// Links from the listing are opened in the browser, so only web links count.
fn web_link(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

/// Reads a `releases/latest` listing. None when it is not newer than
/// `current`, is a draft or pre-release, or has no usable release page.
fn parse(body: &[u8], current: &str, asset: Option<&str>) -> Result<Option<Update>> {
    let release: Release =
        serde_json::from_slice(body).context("GitHub's answer is not a release listing")?;
    let version = release.tag_name.trim().trim_start_matches('v').to_owned();
    if release.draft
        || release.prerelease
        || !is_newer(&version, current)
        || !web_link(&release.html_url)
    {
        return Ok(None);
    }
    let download = asset
        .and_then(|name| release.assets.into_iter().find(|file| file.name == name))
        .map(|file| file.browser_download_url)
        .filter(|url| web_link(url));
    Ok(Some(Update {
        version,
        page: release.html_url,
        download,
    }))
}

/// One check against `url`. None when nothing newer is out, including when
/// the repository has no release yet.
async fn check(url: &str, current: &str) -> Result<Option<Update>> {
    let http = reqwest::Client::builder()
        .connect_timeout(TIMEOUT)
        .timeout(TIMEOUT)
        .user_agent(concat!("Flick/", env!("CARGO_PKG_VERSION")))
        .build()?;
    let mut response = http
        .get(url)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .context("Could not reach GitHub")?;
    let status = response.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !status.is_success() {
        bail!("GitHub answered {status}");
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if body.len() + chunk.len() > MAX_BODY {
            bail!("GitHub's answer is larger than {MAX_BODY} bytes");
        }
        body.extend_from_slice(&chunk);
    }
    parse(&body, current, ASSET)
}

/// The background checks. Starts stopped; [`UpdateCheck::start`] begins them.
#[derive(Default)]
pub struct UpdateCheck {
    worker: Option<Worker>,
}

struct Worker {
    /// Dropping this ends the worker after its current check.
    _stop: mpsc::Sender<()>,
    found: mpsc::Receiver<Update>,
}

impl UpdateCheck {
    /// Checks now and every 12 hours until [`UpdateCheck::stop`]. Does
    /// nothing while already running.
    pub fn start(&mut self) {
        if self.worker.is_some() {
            return;
        }
        let url = std::env::var(URL_VARIABLE).unwrap_or_else(|_| LATEST_URL.to_owned());
        let (stop, stopped) = mpsc::channel::<()>();
        let (report, found) = mpsc::channel();
        let spawned = thread::Builder::new()
            .name("flick-updates".into())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        tracing::warn!(%error, "Could not start the update check");
                        return;
                    }
                };
                loop {
                    match runtime.block_on(check(&url, env!("CARGO_PKG_VERSION"))) {
                        Ok(Some(update)) => {
                            tracing::info!(version = %update.version, "A newer Flick is available");
                            if report.send(update).is_err() {
                                return;
                            }
                        }
                        Ok(None) => tracing::debug!("Flick is up to date"),
                        Err(error) => {
                            tracing::info!(error = %format!("{error:#}"), "Could not check for a newer Flick")
                        }
                    }
                    match stopped.recv_timeout(INTERVAL) {
                        Err(RecvTimeoutError::Timeout) => {}
                        Ok(()) | Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
            });
        match spawned {
            Ok(_) => {
                self.worker = Some(Worker { _stop: stop, found });
            }
            Err(error) => tracing::warn!(%error, "Could not start the update check"),
        }
    }

    /// Stops checking. A check in flight finishes in the background and its
    /// answer is dropped.
    pub fn stop(&mut self) {
        self.worker = None;
    }

    /// The newest release found since the last call, if any.
    pub fn drain(&self) -> Option<Update> {
        self.worker.as_ref()?.found.try_iter().last()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
    };

    const DMG: &str = "Flick-macOS-arm64.dmg";

    fn listing(tag: &str) -> String {
        format!(
            r#"{{
              "tag_name": "{tag}",
              "name": "{tag} (2026-12-01)",
              "html_url": "https://github.com/MohtashamMurshid/flick/releases/tag/{tag}",
              "draft": false,
              "prerelease": false,
              "assets": [
                {{"name": "{DMG}.sha256", "browser_download_url": "https://github.com/MohtashamMurshid/flick/releases/download/{tag}/{DMG}.sha256"}},
                {{"name": "{DMG}", "browser_download_url": "https://github.com/MohtashamMurshid/flick/releases/download/{tag}/{DMG}"}},
                {{"name": "Flick-macOS-x86_64.dmg", "browser_download_url": "https://github.com/MohtashamMurshid/flick/releases/download/{tag}/Flick-macOS-x86_64.dmg"}},
                {{"name": "Flick-Windows-x86_64-setup.exe", "browser_download_url": "https://github.com/MohtashamMurshid/flick/releases/download/{tag}/Flick-Windows-x86_64-setup.exe"}},
                {{"name": "Flick-Linux-x86_64.tar.gz", "browser_download_url": "https://github.com/MohtashamMurshid/flick/releases/download/{tag}/Flick-Linux-x86_64.tar.gz"}}
              ]
            }}"#
        )
    }

    #[test]
    fn compares_versions_by_number() {
        assert!(is_newer("0.1.1", "0.1.0"));
        assert!(is_newer("v0.2.0", "0.1.9"));
        assert!(is_newer("0.10.0", "0.9.0"));
        assert!(is_newer("1.0.0", "0.99.99"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.0.9", "0.1.0"));
        assert!(!is_newer("1.0", "0.1.0"));
        assert!(!is_newer("0.2.0.1", "0.1.0"));
        assert!(!is_newer("latest", "0.1.0"));
        assert!(is_newer("0.2.0-beta.1", "0.1.0"));
    }

    #[test]
    fn reads_a_newer_release_and_this_platforms_file() {
        let update = parse(listing("v0.2.0").as_bytes(), "0.1.0", Some(DMG))
            .unwrap()
            .unwrap();
        assert_eq!(update.version, "0.2.0");
        assert_eq!(
            update.page,
            "https://github.com/MohtashamMurshid/flick/releases/tag/v0.2.0"
        );
        assert_eq!(
            update.download.as_deref(),
            Some(
                "https://github.com/MohtashamMurshid/flick/releases/download/v0.2.0/Flick-macOS-arm64.dmg"
            )
        );
        let elsewhere = parse(listing("v0.2.0").as_bytes(), "0.1.0", None)
            .unwrap()
            .unwrap();
        assert_eq!(elsewhere.download, None);
    }

    #[test]
    fn ignores_the_same_or_an_older_release() {
        assert_eq!(
            parse(listing("v0.1.0").as_bytes(), "0.1.0", Some(DMG)).unwrap(),
            None
        );
        assert_eq!(
            parse(listing("v0.0.9").as_bytes(), "0.1.0", Some(DMG)).unwrap(),
            None
        );
    }

    #[test]
    fn ignores_drafts_pre_releases_and_odd_links() {
        let draft = listing("v0.2.0").replace(r#""draft": false"#, r#""draft": true"#);
        assert_eq!(parse(draft.as_bytes(), "0.1.0", Some(DMG)).unwrap(), None);
        let pre = listing("v0.2.0").replace(r#""prerelease": false"#, r#""prerelease": true"#);
        assert_eq!(parse(pre.as_bytes(), "0.1.0", Some(DMG)).unwrap(), None);
        let odd_page = listing("v0.2.0").replace(
            "https://github.com/MohtashamMurshid/flick/releases/tag/",
            "file:///Applications/",
        );
        assert_eq!(
            parse(odd_page.as_bytes(), "0.1.0", Some(DMG)).unwrap(),
            None
        );
        let odd_file = listing("v0.2.0").replace(
            "https://github.com/MohtashamMurshid/flick/releases/download/v0.2.0/Flick-macOS-arm64.dmg\"",
            "javascript:alert(1)\"",
        );
        let update = parse(odd_file.as_bytes(), "0.1.0", Some(DMG))
            .unwrap()
            .unwrap();
        assert_eq!(update.download, None);
        assert!(parse(b"<html>rate limited</html>", "0.1.0", Some(DMG)).is_err());
    }

    /// Serves one canned answer per connection on loopback.
    fn serve(answers: Vec<(&'static str, String)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/releases/latest", listener.local_addr().unwrap());
        thread::spawn(move || {
            for (status, body) in answers {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap() > 0 && line != "\r\n" {
                    line.clear();
                }
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        url
    }

    #[tokio::test]
    async fn checks_a_loopback_server() {
        let url = serve(vec![
            ("200 OK", listing("v0.2.0")),
            ("200 OK", listing("v0.1.0")),
            ("404 Not Found", r#"{"message":"Not Found"}"#.into()),
            (
                "403 Forbidden",
                r#"{"message":"API rate limit exceeded"}"#.into(),
            ),
        ]);
        let update = check(&url, "0.1.0").await.unwrap().unwrap();
        assert_eq!(update.version, "0.2.0");
        assert_eq!(update.download.is_some(), ASSET.is_some());
        assert_eq!(check(&url, "0.1.0").await.unwrap(), None);
        assert_eq!(check(&url, "0.1.0").await.unwrap(), None);
        let error = check(&url, "0.1.0").await.unwrap_err();
        assert!(format!("{error:#}").contains("403"), "{error:#}");
    }
}
