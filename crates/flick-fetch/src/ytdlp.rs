//! yt-dlp run as a separate process with an argument list, never a shell.
//!
//! Intermediate files go to a private folder inside the destination, so a
//! cancelled or failed download removes them by removing that folder.

use super::{Cancelled, FetchProgress, FetchStage, FetchUpdate, ffmpeg::MissingFfmpeg};
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::VecDeque,
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, BufReader},
    process::{Child, Command},
    sync::mpsc,
};
use tokio_util::sync::CancellationToken;

const PROGRESS: &str = "download:flick-progress %(progress.status)s %(progress.downloaded_bytes)s %(progress.total_bytes)s %(progress.total_bytes_estimate)s %(progress.speed)s %(progress.eta)s";
const POSTPROCESS: &str = "postprocess:flick-postprocess %(progress.status)s";
const TITLE: &str = "before_dl:flick-title %(title)j";
const FILE: &str = "after_move:flick-file %(filepath)j";
const OUTPUT: &str = "%(title).150B [%(id)s].%(ext)s";
/// Best quality, merging separate video and audio streams with FFmpeg.
const MERGED_FORMAT: &str = "bv*+ba/b";
/// Without FFmpeg, the best single file that has both video and audio.
const SINGLE_FORMAT: &str = "b";
const INSTALL: &str = "https://github.com/yt-dlp/yt-dlp#installation";

/// The programs used for page downloads.
#[derive(Clone, Debug)]
pub struct Tools {
    pub ytdlp: PathBuf,
    /// When present, yt-dlp may merge separate video and audio streams.
    pub ffmpeg: Option<PathBuf>,
}

impl Tools {
    /// Finds yt-dlp from `FLICK_YTDLP`, then `PATH`, then common install
    /// folders that desktop launches may leave off `PATH`, then Flick's
    /// [`tools_dir`]. FFmpeg comes from [`crate::ffmpeg::find`].
    pub fn discover() -> Result<Self> {
        let ytdlp = find_program(
            std::env::var_os("FLICK_YTDLP"),
            "FLICK_YTDLP",
            std::env::var_os("PATH").as_deref(),
            &extra_dirs(),
            "yt-dlp",
        )?;
        let ffmpeg = crate::ffmpeg::find(Some(&ytdlp));
        Ok(Self { ytdlp, ffmpeg })
    }
}

/// An explicit override must name a file. Otherwise search `path`, then
/// `extra`, for an executable called `name` (plus `.exe` on Windows).
pub(crate) fn find_program(
    explicit: Option<OsString>,
    variable: &str,
    path: Option<&OsStr>,
    extra: &[PathBuf],
    name: &str,
) -> Result<PathBuf> {
    if let Some(explicit) = explicit.filter(|v| !v.is_empty()) {
        let explicit = PathBuf::from(explicit);
        ensure!(
            explicit.is_file(),
            "{variable} is set to {}, which is not a file.",
            explicit.display()
        );
        return Ok(explicit);
    }
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    path.into_iter()
        .flat_map(std::env::split_paths)
        .chain(extra.iter().cloned())
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(&file))
        .find(|candidate| executable(candidate))
        .ok_or_else(|| {
            if name == "yt-dlp" {
                anyhow::Error::new(MissingYtdlp)
            } else {
                anyhow::anyhow!("{name} was not found")
            }
        })
}

/// yt-dlp isn't installed anywhere Flick looks. Flick's own window offers to
/// install it ([`install`]); its message says how to install it by hand.
#[derive(Debug)]
pub struct MissingYtdlp;

impl std::fmt::Display for MissingYtdlp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Downloading from this site needs yt-dlp. Install it ({INSTALL}) and put it on PATH, or set FLICK_YTDLP to its full path."
        )
    }
}

impl std::error::Error for MissingYtdlp {}

impl MissingYtdlp {
    /// Whether `error`, or a failed download's message, is this one.
    pub fn is(error: &anyhow::Error) -> bool {
        error.downcast_ref::<Self>().is_some()
    }

    pub fn matches(message: &str) -> bool {
        message == Self.to_string()
    }
}

/// Where Flick installs its own yt-dlp and FFmpeg: `tools` in Flick's data folder
/// (`FLICK_DATA_DIR`, else the platform's local data folder).
pub fn tools_dir() -> Option<PathBuf> {
    std::env::var_os("FLICK_DATA_DIR")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            directories::ProjectDirs::from("app", "Flick", "Flick")
                .map(|dirs| dirs.data_local_dir().to_owned())
        })
        .map(|dir| dir.join("tools"))
}

/// yt-dlp's latest release, by its stable download links.
const RELEASES: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";

/// The name of yt-dlp's standalone build for this computer in its releases,
/// which needs no Python. None where there is none.
pub fn release_asset() -> Option<&'static str> {
    release_asset_for(std::env::consts::OS, std::env::consts::ARCH)
}

fn release_asset_for(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        // A universal build, for Apple silicon and Intel.
        ("macos", "aarch64" | "x86_64") => Some("yt-dlp_macos"),
        ("windows", "x86_64") => Some("yt-dlp.exe"),
        ("windows", "aarch64") => Some("yt-dlp_arm64.exe"),
        ("windows", "x86") => Some("yt-dlp_x86.exe"),
        ("linux", "x86_64") => Some("yt-dlp_linux"),
        ("linux", "aarch64") => Some("yt-dlp_linux_aarch64"),
        _ => None,
    }
}

/// Downloads yt-dlp's latest standalone build for this computer from its
/// GitHub releases into [`tools_dir`], checks it against the release's
/// SHA2-256SUMS, makes it executable, and returns its path once it starts.
/// `progress` gets the bytes so far and the size, when known.
pub async fn install(
    cancel: &CancellationToken,
    mut progress: impl FnMut(u64, Option<u64>) + Send,
) -> Result<PathBuf> {
    let asset = release_asset().with_context(|| {
        format!("yt-dlp has no ready-made build for this computer. Install it yourself: {INSTALL}")
    })?;
    let dir = tools_dir().context("Flick has no data folder to install yt-dlp into")?;
    let client = crate::http::client()?;
    install_from(
        &client,
        &format!("{RELEASES}/SHA2-256SUMS"),
        &format!("{RELEASES}/{asset}"),
        asset,
        &dir,
        cancel,
        &mut progress,
    )
    .await
}

async fn install_from(
    client: &reqwest::Client,
    sums_url: &str,
    asset_url: &str,
    asset: &str,
    dir: &Path,
    cancel: &CancellationToken,
    progress: &mut (impl FnMut(u64, Option<u64>) + Send),
) -> Result<PathBuf> {
    let partial = dir.join(format!(".{asset}.download"));
    let target = dir.join(format!("yt-dlp{}", std::env::consts::EXE_SUFFIX));
    download_checked(
        client, sums_url, asset_url, asset, &partial, "yt-dlp", cancel, progress,
    )
    .await?;
    let installed = async {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            tokio::fs::set_permissions(&partial, std::fs::Permissions::from_mode(0o755)).await?;
        }
        tokio::fs::rename(&partial, &target)
            .await
            .with_context(|| format!("Could not install yt-dlp at {}", target.display()))
    }
    .await;
    if let Err(error) = installed {
        let _ = tokio::fs::remove_file(&partial).await;
        return Err(error);
    }
    // The first start unpacks the standalone build, which takes a moment.
    let version = version(&target, "--version", Duration::from_secs(90), "yt-dlp").await?;
    tracing::info!(path = %target.display(), %version, "Installed yt-dlp");
    Ok(target)
}

/// Downloads `asset_url` to `partial`, checking it against the SHA-256 that
/// the `sha256sum`-style list at `sums_url` gives for `asset`. `what` names
/// the program in messages. `partial` is removed unless it checks out.
/// `progress` gets the bytes so far and the size, when known, and once the
/// file checks out, the bytes and no size: what follows has none to show.
///
/// A download that breaks off asks for the rest, and starts over when the
/// server sends the whole file instead. It gives up after three attempts in
/// a row that get no further than before. The checksum covers the joined
/// file.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn download_checked(
    client: &reqwest::Client,
    sums_url: &str,
    asset_url: &str,
    asset: &str,
    partial: &Path,
    what: &str,
    cancel: &CancellationToken,
    progress: &mut (impl FnMut(u64, Option<u64>) + Send),
) -> Result<()> {
    use sha2::Digest as _;
    use tokio::io::{AsyncSeekExt as _, AsyncWriteExt as _};

    let sums = client
        .get(sums_url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .with_context(|| format!("Could not reach {what}'s releases"))?
        .text()
        .await
        .with_context(|| format!("Could not read {what}'s release checksums"))?;
    let expected = expected_sha256(&sums, asset)
        .with_context(|| format!("{what}'s release lists no checksum for {asset}"))?;
    if let Some(dir) = partial.parent() {
        tokio::fs::create_dir_all(dir)
            .await
            .with_context(|| format!("Could not create {}", dir.display()))?;
    }
    let downloaded = async {
        let mut file = tokio::fs::File::create(partial)
            .await
            .with_context(|| format!("Could not write {}", partial.display()))?;
        let mut hasher = sha2::Sha256::new();
        let mut done = 0_u64;
        let mut total = None;
        // The furthest any attempt got, and attempts in a row that got no further.
        let mut furthest = 0_u64;
        let mut fruitless = 0;
        progress(0, None);
        loop {
            let mut request = client.get(asset_url);
            if done > 0 {
                request = request.header(reqwest::header::RANGE, format!("bytes={done}-"));
            }
            let sent = tokio::select! {
                () = cancel.cancelled() => return Err(anyhow::Error::new(Cancelled)),
                sent = request.send() => sent.and_then(reqwest::Response::error_for_status),
            };
            let mut response = match sent {
                Ok(response) => response,
                Err(error) if done > 0 && fruitless < 2 => {
                    fruitless += 1;
                    tracing::info!(%error, done, "Asking again for the rest of {what}");
                    continue;
                }
                Err(error) => {
                    return Err(error).with_context(|| format!("Could not download {what}"));
                }
            };
            // Where this body starts: a partial answer says, a whole one is 0.
            let start = if response.status() == reqwest::StatusCode::PARTIAL_CONTENT {
                crate::http::content_range(response.headers()).map(|(start, _)| start)
            } else {
                Some(0)
            };
            if start != Some(done) {
                file.set_len(0).await?;
                file.seek(std::io::SeekFrom::Start(0)).await?;
                hasher = sha2::Sha256::new();
                done = 0;
                if start != Some(0) {
                    // Some other part: ask for the whole file.
                    fruitless += 1;
                    ensure!(
                        fruitless <= 2,
                        "Could not download {what}: the server sent the wrong part"
                    );
                    continue;
                }
            }
            total = total.or_else(|| response.content_length().map(|length| done + length));
            progress(done, total);
            let broke = loop {
                let chunk = tokio::select! {
                    () = cancel.cancelled() => return Err(anyhow::Error::new(Cancelled)),
                    chunk = response.chunk() => chunk,
                };
                match chunk {
                    Ok(Some(chunk)) => {
                        hasher.update(&chunk);
                        file.write_all(&chunk).await?;
                        done += chunk.len() as u64;
                        progress(done, total);
                    }
                    Ok(None) => break None,
                    Err(error) => break Some(error),
                }
            };
            // Broken off after the last byte: the checksum decides.
            let Some(error) = broke.filter(|_| total != Some(done)) else {
                break;
            };
            fruitless = if done > furthest { 0 } else { fruitless + 1 };
            furthest = furthest.max(done);
            if fruitless > 2 {
                return Err(error).with_context(|| format!("The {what} download was interrupted"));
            }
            tracing::info!(%error, done, "The {what} download broke off; asking for the rest");
        }
        file.sync_all().await?;
        drop(file);
        let actual: String = hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        ensure!(
            actual == expected,
            "The downloaded {what} doesn't match its release checksum, so it wasn't installed"
        );
        progress(done, None);
        anyhow::Ok(())
    }
    .await;
    if downloaded.is_err() {
        let _ = tokio::fs::remove_file(partial).await;
    }
    downloaded
}

/// Starts `program` with `flag` and returns the first line it prints, or
/// fails if it doesn't start or finish within `limit`.
pub(crate) async fn version(
    program: &Path,
    flag: &str,
    limit: Duration,
    what: &str,
) -> Result<String> {
    let mut command = Command::new(program);
    command.arg(flag).stdin(Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);
    let output = tokio::time::timeout(limit, command.output())
        .await
        .with_context(|| format!("The installed {what} took too long to start"))?
        .with_context(|| format!("Could not start the installed {what}"))?;
    ensure!(
        output.status.success(),
        "The installed {what} did not start: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .to_owned())
}

/// The SHA-256 in a `sha256sum`-style list for `asset`, in lower case.
pub(crate) fn expected_sha256(sums: &str, asset: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        (name == asset && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| hash.to_ascii_lowercase())
    })
}

pub(crate) fn executable(path: &Path) -> bool {
    let Ok(metadata) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        metadata.is_file()
    }
}

/// Install folders that apps opened from a desktop may not have on `PATH`.
pub(crate) fn extra_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if cfg!(target_os = "macos") {
        dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"].map(PathBuf::from));
    } else if cfg!(unix) {
        dirs.extend(["/usr/local/bin", "/usr/bin", "/snap/bin"].map(PathBuf::from));
    }
    if let Some(base) = directories::BaseDirs::new() {
        if cfg!(windows) {
            dirs.push(
                base.data_local_dir()
                    .join("Microsoft")
                    .join("WinGet")
                    .join("Links"),
            );
        } else {
            dirs.push(base.home_dir().join(".local").join("bin"));
        }
    }
    // Last, the copy Flick installed when asked: one the user installed or
    // updates themselves comes first.
    dirs.extend(tools_dir());
    dirs
}

/// The yt-dlp argument list. Options end with `--`, so the URL can never be
/// read as an option.
pub(crate) fn arguments(
    url: &reqwest::Url,
    home: &Path,
    temp: &Path,
    ffmpeg: Option<&Path>,
) -> Vec<OsString> {
    let mut args = [
        "--ignore-config",
        "--no-playlist",
        "--newline",
        // `--print` implies `--quiet`, which would hide progress.
        "--progress",
        "--no-simulate",
        "--no-overwrites",
        "--no-mtime",
        "--progress-template",
        PROGRESS,
        "--progress-template",
        POSTPROCESS,
        "--print",
        TITLE,
        "--print",
        FILE,
        "--output",
        OUTPUT,
    ]
    .map(OsString::from)
    .to_vec();
    for (kind, path) in [("home:", home), ("temp:", temp)] {
        let mut value = OsString::from(kind);
        value.push(path);
        args.extend(["--paths".into(), value]);
    }
    match ffmpeg {
        Some(ffmpeg) => args.extend([
            "--ffmpeg-location".into(),
            ffmpeg.into(),
            "--format".into(),
            MERGED_FORMAT.into(),
        ]),
        None => args.extend(["--format".into(), SINGLE_FORMAT.into()]),
    }
    args.extend(["--".into(), url.as_str().into()]);
    args
}

#[derive(Debug, PartialEq)]
pub(crate) enum Line {
    Title(String),
    Progress(FetchProgress),
    Processing,
    File(PathBuf),
    Other,
}

/// Reads one line produced by the templates in [`arguments`].
pub(crate) fn parse_line(line: &str) -> Line {
    let line = line.trim_end_matches(['\r', '\n']);
    if let Some(rest) = line.strip_prefix("flick-progress ") {
        let fields = rest.split(' ').collect::<Vec<_>>();
        let [status, done, total, estimate, speed, eta] = fields.as_slice() else {
            return Line::Other;
        };
        let number = |value: &str| {
            value
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v >= 0.)
                .map(|v| v.round() as u64)
        };
        let Some(downloaded_bytes) = number(done) else {
            return Line::Other;
        };
        return Line::Progress(FetchProgress {
            stage: if *status == "finished" {
                FetchStage::Processing
            } else {
                FetchStage::Downloading
            },
            downloaded_bytes,
            total_bytes: number(total).or_else(|| number(estimate)),
            bytes_per_second: number(speed),
            eta_seconds: number(eta),
            ..FetchProgress::default()
        });
    }
    if line.starts_with("flick-postprocess ") {
        return Line::Processing;
    }
    if let Some(rest) = line.strip_prefix("flick-title ") {
        let title = serde_json::from_str::<String>(rest).unwrap_or_else(|_| rest.to_owned());
        let title = title.trim();
        return if title.is_empty() || title == "NA" {
            Line::Other
        } else {
            Line::Title(title.to_owned())
        };
    }
    if let Some(rest) = line.strip_prefix("flick-file ")
        && let Ok(path) = serde_json::from_str::<String>(rest)
        && !path.is_empty()
    {
        return Line::File(path.into());
    }
    Line::Other
}

/// Downloads the video at `url` into `folder`.
pub(crate) async fn download(
    tools: &Tools,
    url: &reqwest::Url,
    folder: &Path,
    cancel: &CancellationToken,
    report: &mut (impl FnMut(FetchUpdate) + Send),
) -> Result<Vec<PathBuf>> {
    tokio::fs::create_dir_all(folder)
        .await
        .with_context(|| format!("Could not create {}", folder.display()))?;
    let folder = folder
        .canonicalize()
        .with_context(|| format!("Could not open {}", folder.display()))?;
    let temp = private_dir(&folder).await?;
    let result = run(tools, url, &folder, &temp, cancel, report).await;
    remove_dir(&temp).await;
    result
}

async fn run(
    tools: &Tools,
    url: &reqwest::Url,
    folder: &Path,
    temp: &Path,
    cancel: &CancellationToken,
    report: &mut (impl FnMut(FetchUpdate) + Send),
) -> Result<Vec<PathBuf>> {
    let mut command = Command::new(&tools.ytdlp);
    command
        .args(arguments(url, folder, temp, tools.ffmpeg.as_deref()))
        .current_dir(folder)
        .env("PYTHONIOENCODING", "utf-8")
        .env("PYTHONUNBUFFERED", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // Own process group, so cancelling also stops FFmpeg children.
    #[cfg(unix)]
    command.process_group(0);
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);
    if cancel.is_cancelled() {
        return Err(Cancelled.into());
    }
    tracing::info!(
        ytdlp = %tools.ytdlp.display(),
        ffmpeg = %tools.ffmpeg.as_deref().map_or("none".into(), |p| p.display().to_string()),
        "Starting yt-dlp"
    );
    let mut child = command
        .spawn()
        .with_context(|| format!("Could not start {}", tools.ytdlp.display()))?;
    let result = pump(&mut child, folder, tools.ffmpeg.is_none(), cancel, report).await;
    if result.is_err() {
        stop(&mut child).await;
    }
    result
}

async fn pump(
    child: &mut Child,
    folder: &Path,
    without_ffmpeg: bool,
    cancel: &CancellationToken,
    report: &mut (impl FnMut(FetchUpdate) + Send),
) -> Result<Vec<PathBuf>> {
    let (lines, mut output) = mpsc::channel(64);
    if let Some(stdout) = child.stdout.take() {
        tokio::spawn(forward(stdout, false, lines.clone()));
    }
    if let Some(stderr) = child.stderr.take() {
        tokio::spawn(forward(stderr, true, lines));
    }
    let mut saved = Vec::new();
    let mut errors = VecDeque::new();
    let mut last = FetchProgress::default();
    let mut reported = Instant::now() - Duration::from_secs(1);
    report(FetchUpdate::Progress(last));
    loop {
        let (from_stderr, line) = tokio::select! {
            _ = cancel.cancelled() => return Err(Cancelled.into()),
            line = output.recv() => match line { Some(line) => line, None => break },
        };
        match parse_line(&line) {
            Line::Title(title) => report(FetchUpdate::Title(title)),
            Line::Progress(progress) => {
                let changed = progress.stage != last.stage;
                last = progress;
                if changed || reported.elapsed() >= Duration::from_millis(250) {
                    reported = Instant::now();
                    report(FetchUpdate::Progress(progress));
                }
            }
            Line::Processing => {
                if last.stage != FetchStage::Processing {
                    last.stage = FetchStage::Processing;
                    last.bytes_per_second = None;
                    last.eta_seconds = None;
                    report(FetchUpdate::Progress(last));
                }
            }
            Line::File(path) => {
                let path = confined(folder, &path)?;
                if !saved.contains(&path) {
                    report(FetchUpdate::Saved(path.clone()));
                    saved.push(path);
                }
            }
            Line::Other if from_stderr && !line.trim().is_empty() => {
                if errors.len() == 12 {
                    errors.pop_front();
                }
                errors.push_back(line.chars().take(600).collect::<String>());
            }
            Line::Other => {}
        }
    }
    let status = tokio::select! {
        _ = cancel.cancelled() => return Err(Cancelled.into()),
        status = child.wait() => status.context("yt-dlp stopped unexpectedly")?,
    };
    if !status.success() {
        return Err(failure(errors.make_contiguous(), status, without_ffmpeg));
    }
    ensure!(!saved.is_empty(), "yt-dlp finished without saving a video");
    Ok(saved)
}

async fn forward(
    stream: impl AsyncRead + Unpin,
    from_stderr: bool,
    lines: mpsc::Sender<(bool, String)>,
) {
    let mut reader = BufReader::new(stream);
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        match reader.read_until(b'\n', &mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let line = String::from_utf8_lossy(&buffer).trim_end().to_owned();
                if lines.send((from_stderr, line)).await.is_err() {
                    break;
                }
            }
        }
    }
}

/// The reported file must be inside the destination folder.
fn confined(folder: &Path, path: &Path) -> Result<PathBuf> {
    let resolved = path
        .canonicalize()
        .with_context(|| format!("yt-dlp reported a missing file: {}", path.display()))?;
    ensure!(
        resolved.starts_with(folder) && resolved.is_file(),
        "yt-dlp saved a file outside the download folder: {}",
        path.display()
    );
    Ok(resolved)
}

/// The last yt-dlp error, with a hint for common causes. Without FFmpeg, a
/// missing format or an FFmpeg error is [`MissingFfmpeg`]: sites such as
/// YouTube offer video and audio only as separate streams.
fn failure(errors: &[String], status: ExitStatus, without_ffmpeg: bool) -> anyhow::Error {
    let error = errors
        .iter()
        .rev()
        .find_map(|line| line.strip_prefix("ERROR: "))
        .or_else(|| errors.last().map(String::as_str))
        .map(str::trim);
    let Some(error) = error else {
        return anyhow::anyhow!("yt-dlp stopped ({status}) without an error message.");
    };
    if without_ffmpeg
        && (error.to_ascii_lowercase().contains("ffmpeg")
            || error.contains("Requested format is not available"))
    {
        tracing::info!(error, "yt-dlp needs FFmpeg for this link");
        return anyhow::Error::new(MissingFfmpeg);
    }
    let hint = if error.contains("Unsupported URL") {
        " This site is not supported by yt-dlp."
    } else {
        ""
    };
    anyhow::anyhow!("yt-dlp: {error}{hint}")
}

static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

/// A new hidden folder for yt-dlp's partial files.
async fn private_dir(folder: &Path) -> Result<PathBuf> {
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or_default();
    for _ in 0..64 {
        let n = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let dir = folder.join(format!(
            ".flick-yt-dlp-{}-{:x}",
            std::process::id(),
            seed ^ n.rotate_left(32)
        ));
        match tokio::fs::create_dir(&dir).await {
            Ok(()) => return Ok(dir),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("Could not write to {}", folder.display()));
            }
        }
    }
    bail!(
        "Could not create a temporary folder in {}",
        folder.display()
    )
}

/// Removes a private folder, retrying while stopped processes release files.
async fn remove_dir(dir: &Path) {
    for attempt in 0..10 {
        match tokio::fs::remove_dir_all(dir).await {
            Ok(()) => return,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            Err(error) if attempt == 9 => {
                tracing::warn!(%error, dir = %dir.display(), "Could not remove partial download");
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(200)).await,
        }
    }
}

#[cfg(windows)]
pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Stops yt-dlp and the processes it started, then waits for it to exit.
async fn stop(child: &mut Child) {
    let Some(pid) = child.id() else {
        return;
    };
    #[cfg(unix)]
    signal_group(pid, libc::SIGTERM);
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await;
    }
    if tokio::time::timeout(Duration::from_secs(3), child.wait())
        .await
        .is_err()
    {
        let _ = child.kill().await;
    }
    // Children that outlived yt-dlp still hold its process group.
    #[cfg(unix)]
    signal_group(pid, libc::SIGKILL);
}

#[cfg(unix)]
fn signal_group(pid: u32, signal: libc::c_int) {
    if let Ok(group) = libc::pid_t::try_from(pid) {
        // SAFETY: kill has no memory-safety preconditions. A negative PID
        // addresses the process group created for this child.
        unsafe {
            libc::kill(-group, signal);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn release_checksums_and_assets_are_read_as_published() {
        let hash = "a".repeat(64);
        let sums = format!(
            "{}  yt-dlp\n{hash}  yt-dlp_macos\n{} *yt-dlp.exe\n",
            "b".repeat(64),
            "C".repeat(64)
        );
        assert_eq!(expected_sha256(&sums, "yt-dlp_macos"), Some(hash));
        // Binary-mode marks and upper-case digits, as other lists write them.
        assert_eq!(expected_sha256(&sums, "yt-dlp.exe"), Some("c".repeat(64)));
        assert_eq!(expected_sha256(&sums, "yt-dlp_linux"), None);
        assert_eq!(expected_sha256("short yt-dlp_macos", "yt-dlp_macos"), None);

        assert_eq!(release_asset_for("macos", "aarch64"), Some("yt-dlp_macos"));
        assert_eq!(release_asset_for("macos", "x86_64"), Some("yt-dlp_macos"));
        assert_eq!(release_asset_for("windows", "x86_64"), Some("yt-dlp.exe"));
        assert_eq!(
            release_asset_for("windows", "aarch64"),
            Some("yt-dlp_arm64.exe")
        );
        assert_eq!(release_asset_for("linux", "x86_64"), Some("yt-dlp_linux"));
        assert_eq!(
            release_asset_for("linux", "aarch64"),
            Some("yt-dlp_linux_aarch64")
        );
        assert_eq!(release_asset_for("freebsd", "x86_64"), None);
    }

    #[test]
    fn missing_ytdlp_is_recognized_by_type_and_message() {
        let error = find_program(None, "", Some(OsStr::new("")), &[], "yt-dlp").unwrap_err();
        assert!(MissingYtdlp::is(&error));
        assert!(MissingYtdlp::matches(&format!("{error:#}")));
        let other = find_program(None, "", Some(OsStr::new("")), &[], "ffmpeg").unwrap_err();
        assert!(!MissingYtdlp::is(&other));
        assert!(!MissingYtdlp::matches(
            "yt-dlp could not download this link."
        ));
    }

    /// Installs a stand-in yt-dlp from loopback servers: one checked and
    /// started, and one whose checksum doesn't match, which leaves nothing.
    #[cfg(unix)]
    #[tokio::test]
    async fn install_checks_the_release_checksum_before_installing() -> Result<()> {
        use crate::http::tests::{Behavior, serve};
        use sha2::Digest as _;
        use std::sync::Arc;

        let script = b"#!/bin/sh\necho 2026.11.23\n".to_vec();
        let hash: String = sha2::Sha256::digest(&script)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let client = reqwest::Client::builder().no_proxy().build()?;
        let (binary, _, binary_server) = serve(Arc::new(script), Behavior::default()).await;
        let root = tempfile::tempdir()?;
        let cancel = CancellationToken::new();

        let good = format!("{hash}  yt-dlp_linux\n");
        let (sums, _, sums_server) = serve(Arc::new(good.into_bytes()), Behavior::default()).await;
        let mut seen = Vec::new();
        let installed = install_from(
            &client,
            &sums,
            &binary,
            "yt-dlp_linux",
            &root.path().join("tools"),
            &cancel,
            &mut |done, total| seen.push((done, total)),
        )
        .await?;
        assert_eq!(installed, root.path().join("tools").join("yt-dlp"));
        assert!(executable(&installed));
        assert!(seen.contains(&(26, Some(26))));
        // Checked; starting it once has no size to show.
        assert_eq!(seen.last(), Some(&(26, None)));
        sums_server.abort();

        let bad = format!("{}  yt-dlp_linux\n", "0".repeat(64));
        let (sums, _, sums_server) = serve(Arc::new(bad.into_bytes()), Behavior::default()).await;
        let elsewhere = root.path().join("other");
        let error = install_from(
            &client,
            &sums,
            &binary,
            "yt-dlp_linux",
            &elsewhere,
            &cancel,
            &mut |_, _| {},
        )
        .await
        .unwrap_err();
        assert!(format!("{error:#}").contains("checksum"), "{error:#}");
        assert_eq!(std::fs::read_dir(&elsewhere)?.count(), 0);
        sums_server.abort();
        binary_server.abort();
        Ok(())
    }

    /// A download that breaks off goes on from where it stopped, or starts
    /// over when the server sends the whole file again; one that keeps
    /// breaking off at the same place gives up and leaves nothing.
    #[tokio::test]
    async fn checked_downloads_resume_or_start_over_and_give_up_when_stuck() -> Result<()> {
        use crate::http::tests::{Behavior, content, serve};
        use sha2::Digest as _;
        use std::sync::Arc;

        let body = content(200 * 1024);
        let size = body.len() as u64;
        let cut = 70 * 1024;
        let hash: String = sha2::Sha256::digest(body.as_slice())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let sums = format!("{hash}  asset\n").into_bytes();
        let (sums_url, _, sums_server) = serve(Arc::new(sums), Behavior::default()).await;
        let client = reqwest::Client::builder().no_proxy().build()?;
        let cancel = CancellationToken::new();
        let root = tempfile::tempdir()?;
        let range = |head: &String| {
            head.lines().find_map(|line| {
                line.to_ascii_lowercase()
                    .strip_prefix("range: ")
                    .map(str::to_owned)
            })
        };

        for ranges in [true, false] {
            let behavior = Behavior {
                ranges,
                cut_after: Some(cut),
                ..Behavior::default()
            };
            let (url, requests, server) = serve(body.clone(), behavior).await;
            let partial = root.path().join(format!("ranges-{ranges}"));
            let mut seen = Vec::new();
            download_checked(
                &client,
                &sums_url,
                &url,
                "asset",
                &partial,
                "test",
                &cancel,
                &mut |done, total| seen.push((done, total)),
            )
            .await?;
            assert_eq!(std::fs::read(&partial)?, *body, "ranges {ranges}");
            let requests = requests.lock().unwrap().clone();
            assert_eq!(requests.len(), 2, "ranges {ranges}");
            assert_eq!(range(&requests[0]), None);
            assert_eq!(range(&requests[1]), Some(format!("bytes={cut}-")));
            let after = seen
                .iter()
                .position(|step| *step == (cut as u64, Some(size)));
            let restart = seen[after.unwrap()..].contains(&(0, Some(size)));
            assert_eq!(restart, !ranges, "ranges {ranges}: {seen:?}");
            assert_eq!(seen.last(), Some(&(size, None)));
            server.abort();
        }

        let stuck = Behavior {
            cut_after: Some(cut),
            cut_always: true,
            ..Behavior::default()
        };
        let (url, requests, server) = serve(body.clone(), stuck).await;
        let partial = root.path().join("stuck");
        let error = download_checked(
            &client,
            &sums_url,
            &url,
            "asset",
            &partial,
            "test",
            &cancel,
            &mut |_, _| {},
        )
        .await
        .unwrap_err();
        assert!(format!("{error:#}").contains("interrupted"), "{error:#}");
        assert!(!partial.exists());
        // The first try, then three that get no further.
        assert_eq!(requests.lock().unwrap().len(), 4);
        server.abort();
        sums_server.abort();
        Ok(())
    }

    #[test]
    fn progress_title_and_file_lines_parse() {
        assert_eq!(
            parse_line("flick-progress downloading 3072 4747984 NA 1799316.0016757436 2"),
            Line::Progress(FetchProgress {
                stage: FetchStage::Downloading,
                downloaded_bytes: 3072,
                total_bytes: Some(4_747_984),
                bytes_per_second: Some(1_799_316),
                eta_seconds: Some(2),
                ..Default::default()
            })
        );
        let Line::Progress(estimated) =
            parse_line("flick-progress downloading 1024 NA 2048.5 NA NA\r")
        else {
            panic!("expected progress");
        };
        assert_eq!(estimated.total_bytes, Some(2049));
        assert_eq!(estimated.bytes_per_second, None);
        let Line::Progress(finished) =
            parse_line("flick-progress finished 4747984 4747984 NA 41406136.2 NA")
        else {
            panic!("expected progress");
        };
        assert_eq!(finished.stage, FetchStage::Processing);
        assert_eq!(
            parse_line("flick-postprocess started Merger"),
            Line::Processing
        );
        assert_eq!(
            parse_line(r#"flick-title "Café \"live\" 🎬""#),
            Line::Title("Café \"live\" 🎬".into())
        );
        assert_eq!(parse_line("flick-title NA"), Line::Other);
        assert_eq!(
            parse_line(r#"flick-file "/tmp/out/clip [abc].mp4""#),
            Line::File("/tmp/out/clip [abc].mp4".into())
        );
        for other in [
            "flick-progress downloading 1 2",
            "flick-progress downloading NA NA NA NA NA",
            "flick-progress downloading -5 10 NA NA NA",
            "flick-file not-json",
            "[download] 10% of 1MiB",
            "",
        ] {
            assert_eq!(parse_line(other), Line::Other, "{other}");
        }
    }

    #[test]
    fn arguments_end_options_before_the_url() {
        let url = reqwest::Url::parse("https://example.com/watch?v=-rf").unwrap();
        let home = Path::new("/downloads/Flick");
        let temp = Path::new("/downloads/Flick/.flick-yt-dlp-1");
        let args = arguments(&url, home, temp, None);
        let text = args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert_eq!(text.last().unwrap(), url.as_str());
        assert_eq!(text[text.len() - 2], "--");
        assert_eq!(text.iter().filter(|a| *a == "--").count(), 1);
        for flag in [
            "--ignore-config",
            "--no-playlist",
            "--newline",
            "--progress",
            "--no-overwrites",
        ] {
            assert!(text.iter().any(|a| a == flag), "{flag}");
        }
        assert!(text.contains(&"home:/downloads/Flick".to_owned()));
        assert!(text.contains(&"temp:/downloads/Flick/.flick-yt-dlp-1".to_owned()));
        let format = text.iter().position(|a| a == "--format").unwrap();
        assert_eq!(text[format + 1], SINGLE_FORMAT);
        assert!(!text.iter().any(|a| a == "--ffmpeg-location"));

        let merged = arguments(&url, home, temp, Some(Path::new("/opt/ffmpeg")))
            .into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        let location = merged
            .iter()
            .position(|a| a == "--ffmpeg-location")
            .unwrap();
        assert_eq!(merged[location + 1], "/opt/ffmpeg");
        let format = merged.iter().position(|a| a == "--format").unwrap();
        assert_eq!(merged[format + 1], MERGED_FORMAT);
        assert!(location < merged.len() - 2 && format < merged.len() - 2);
    }

    #[test]
    fn failures_keep_the_yt_dlp_error_and_add_hints() {
        #[cfg(unix)]
        let status = {
            use std::os::unix::process::ExitStatusExt;
            ExitStatus::from_raw(1 << 8)
        };
        #[cfg(windows)]
        let status = {
            use std::os::windows::process::ExitStatusExt;
            ExitStatus::from_raw(1)
        };
        let lines = [
            "WARNING: falling back".to_owned(),
            "ERROR: Unsupported URL: https://a.example/".to_owned(),
        ];
        let message = failure(&lines, status, false).to_string();
        assert!(message.starts_with("yt-dlp: Unsupported URL"));
        assert!(message.ends_with("not supported by yt-dlp."));
        assert!(!MissingFfmpeg::is(&failure(&lines, status, true)));
        // Without FFmpeg, YouTube has no format with both video and audio,
        // and other sites ask for FFmpeg to merge or fix files.
        for line in [
            "ERROR: [youtube] pm3fH88zpMQ: Requested format is not available. Use --list-formats for a list of available formats",
            "ERROR: You have requested merging of multiple formats but ffmpeg is not installed. Aborting due to --abort-on-error",
            "ERROR: Postprocessing: ffprobe and ffmpeg not found. Please install or provide the path using --ffmpeg-location",
        ] {
            let lines = ["WARNING: something first".to_owned(), line.to_owned()];
            let error = failure(&lines, status, true);
            assert!(MissingFfmpeg::is(&error), "{line}");
            assert!(MissingFfmpeg::matches(&format!("{error:#}")), "{line}");
            // With FFmpeg present, the same error is yt-dlp's to explain.
            let error = failure(&lines, status, false);
            assert!(!MissingFfmpeg::is(&error), "{line}");
            assert!(error.to_string().starts_with("yt-dlp: "), "{line}");
        }
        assert!(
            failure(&[], status, false)
                .to_string()
                .contains("without an error message")
        );
    }

    #[test]
    fn discovery_uses_the_override_then_path_then_extra_folders() {
        let root = tempfile::tempdir().unwrap();
        let (first, second) = (root.path().join("first"), root.path().join("second"));
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        let name = format!("yt-dlp{}", std::env::consts::EXE_SUFFIX);
        let program = second.join(&name);
        std::fs::write(&program, "").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
            // Not executable, so skipped.
            std::fs::write(first.join(&name), "").unwrap();
        }
        let path = std::env::join_paths([&first, &second]).unwrap();
        let find = |explicit: Option<&Path>, path: Option<&OsStr>, extra: &[PathBuf]| {
            find_program(
                explicit.map(Into::into),
                "FLICK_YTDLP",
                path,
                extra,
                "yt-dlp",
            )
        };
        assert_eq!(find(None, Some(&path), &[]).unwrap(), program);
        assert_eq!(
            find(None, None, std::slice::from_ref(&second)).unwrap(),
            program
        );
        assert_eq!(
            find(Some(&program), Some(OsStr::new("")), &[]).unwrap(),
            program
        );
        let missing = find(Some(&root.path().join("nope")), Some(&path), &[]).unwrap_err();
        assert!(missing.to_string().contains("FLICK_YTDLP"));
        let absent = find(None, Some(OsStr::new("")), &[]).unwrap_err();
        assert!(absent.to_string().contains("needs yt-dlp"));
        // Relative PATH entries are ignored.
        assert!(find(None, Some(OsStr::new("relative/bin")), &[]).is_err());
    }

    /// The installed yt-dlp against a loopback server only: cancel a slow
    /// download, then complete one. Run with `-- --ignored`.
    #[tokio::test]
    #[ignore = "requires an installed yt-dlp; uses a loopback server, not the Internet"]
    async fn installed_ytdlp_cancels_and_completes_on_loopback() -> Result<()> {
        use crate::http::tests::{Behavior, content, serve};
        let tools = Tools::discover()?;
        let body = content(4 * 1024 * 1024);
        let video = Behavior {
            content_type: Some("video/mp4"),
            ..Default::default()
        };
        let root = tempfile::tempdir()?;
        let folder = root.path().join("downloads");

        let (origin, _, slow) = serve(
            body.clone(),
            Behavior {
                delay: Some(Duration::from_millis(50)),
                ..video.clone()
            },
        )
        .await;
        let url = reqwest::Url::parse(&format!("{origin}/media/clip.mp4"))?;
        let cancel = CancellationToken::new();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let job = {
            let (tools, cancel, folder, url) =
                (tools.clone(), cancel.clone(), folder.clone(), url.clone());
            tokio::spawn(async move {
                download(&tools, &url, &folder, &cancel, &mut |u| {
                    if let FetchUpdate::Progress(p) = u
                        && p.downloaded_bytes > 0
                    {
                        let _ = tx.send(p);
                    }
                })
                .await
            })
        };
        let progress = tokio::time::timeout(Duration::from_secs(30), rx.recv())
            .await?
            .context("yt-dlp reported no progress")?;
        assert_eq!(progress.total_bytes, Some(body.len() as u64));
        cancel.cancel();
        let error = tokio::time::timeout(Duration::from_secs(10), job)
            .await??
            .unwrap_err();
        slow.abort();
        assert!(error.is::<Cancelled>(), "{error:#}");
        assert_eq!(std::fs::read_dir(&folder)?.count(), 0);

        let (origin, _, fast) = serve(body.clone(), video).await;
        let url = reqwest::Url::parse(&format!("{origin}/media/clip.mp4"))?;
        let mut titles = Vec::new();
        let saved = download(&tools, &url, &folder, &CancellationToken::new(), &mut |u| {
            if let FetchUpdate::Title(title) = u {
                titles.push(title);
            }
        })
        .await?;
        fast.abort();
        assert_eq!(titles, ["clip"]);
        assert_eq!(saved.len(), 1);
        assert!(saved[0].starts_with(folder.canonicalize()?));
        assert_eq!(std::fs::read(&saved[0])?, *body);
        assert_eq!(std::fs::read_dir(&folder)?.count(), 1);
        Ok(())
    }

    #[cfg(unix)]
    pub(crate) mod process {
        use super::*;
        use std::os::unix::fs::PermissionsExt;

        /// Writes a stand-in for yt-dlp that records its arguments, reads the
        /// `--paths` values, and runs `body` with `$home`, `$temp`, and `$url`.
        pub(crate) fn stand_in(dir: &Path, body: &str) -> PathBuf {
            let script = dir.join("yt-dlp");
            let args = dir.join("args.txt");
            let text = format!(
                r#"#!/bin/sh
: > '{args}'
home=''; temp=''; url=''; after=''
for arg in "$@"; do
  printf '%s\n' "$arg" >> '{args}'
  if [ -n "$after" ]; then url="$arg"; fi
  case "$arg" in
    --) after=1 ;;
    home:*) home="${{arg#home:}}" ;;
    temp:*) temp="${{arg#temp:}}" ;;
  esac
done
{body}
"#,
                args = args.display()
            );
            std::fs::write(&script, text).unwrap();
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
            script
        }

        fn tools(program: PathBuf) -> Tools {
            Tools {
                ytdlp: program,
                ffmpeg: None,
            }
        }

        fn leftovers(folder: &Path) -> Vec<String> {
            std::fs::read_dir(folder)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|n| n.starts_with(".flick-yt-dlp"))
                .collect()
        }

        #[tokio::test]
        async fn stand_in_download_reports_progress_and_the_saved_file() -> Result<()> {
            let root = tempfile::tempdir()?;
            let folder = root.path().join("downloads");
            let program = stand_in(
                root.path(),
                r#"echo 'flick-title "Stand-in clip"'
printf 'partial' > "$temp/clip [x1].mp4.part"
echo 'flick-progress downloading 512 1024 NA 2048.0 1'
echo 'flick-progress downloading 1024 1024 NA 2048.0 0'
echo 'flick-progress finished 1024 1024 NA NA NA'
echo 'flick-postprocess started MoveFiles' >&2
mv "$temp/clip [x1].mp4.part" "$home/clip [x1].mp4"
printf 'flick-file "%s"\n' "$home/clip [x1].mp4"
echo 'WARNING: this is only a stand-in' >&2"#,
            );
            let url = reqwest::Url::parse("https://example.com/watch?v=x1")?;
            let mut updates = Vec::new();
            let saved = download(
                &tools(program),
                &url,
                &folder,
                &CancellationToken::new(),
                &mut |u| updates.push(u),
            )
            .await?;
            let expected = folder.canonicalize()?.join("clip [x1].mp4");
            assert_eq!(saved, vec![expected.clone()]);
            assert_eq!(std::fs::read(&expected)?, b"partial");
            assert!(updates.contains(&FetchUpdate::Title("Stand-in clip".into())));
            assert!(updates.contains(&FetchUpdate::Saved(expected)));
            assert!(updates.iter().any(|u| matches!(
                u,
                FetchUpdate::Progress(FetchProgress {
                    stage: FetchStage::Downloading,
                    total_bytes: Some(1024),
                    ..
                })
            )));
            assert!(updates.iter().any(|u| matches!(
                u,
                FetchUpdate::Progress(FetchProgress {
                    stage: FetchStage::Processing,
                    ..
                })
            )));
            assert!(leftovers(&folder).is_empty());
            let args = std::fs::read_to_string(root.path().join("args.txt"))?;
            let args = args.lines().collect::<Vec<_>>();
            assert_eq!(args[args.len() - 2..], ["--", url.as_str()]);
            assert!(args.contains(&"--ignore-config"));
            Ok(())
        }

        #[tokio::test]
        async fn failures_report_the_error_and_remove_partial_files() -> Result<()> {
            let root = tempfile::tempdir()?;
            let folder = root.path().join("downloads");
            let program = stand_in(
                root.path(),
                r#"printf 'partial' > "$temp/clip.mp4.part"
echo 'ERROR: [generic] Unsupported URL: '"$url" >&2
exit 1"#,
            );
            let url = reqwest::Url::parse("https://example.com/page")?;
            let error = download(
                &tools(program),
                &url,
                &folder,
                &CancellationToken::new(),
                &mut |_| {},
            )
            .await
            .unwrap_err()
            .to_string();
            assert!(
                error.contains("Unsupported URL: https://example.com/page"),
                "{error}"
            );
            assert!(error.contains("not supported by yt-dlp"));
            assert!(leftovers(&folder).is_empty());
            assert_eq!(std::fs::read_dir(&folder)?.count(), 0);

            let silent = stand_in(root.path(), "exit 0");
            let error = download(
                &tools(silent),
                &url,
                &folder,
                &CancellationToken::new(),
                &mut |_| {},
            )
            .await
            .unwrap_err();
            assert!(error.to_string().contains("without saving"));

            let outside = root.path().join("outside.mp4");
            std::fs::write(&outside, b"x")?;
            let escaping = stand_in(
                root.path(),
                &format!("echo 'flick-file \"{}\"'", outside.display()),
            );
            let error = download(
                &tools(escaping),
                &url,
                &folder,
                &CancellationToken::new(),
                &mut |_| {},
            )
            .await
            .unwrap_err();
            assert!(error.to_string().contains("outside the download folder"));
            Ok(())
        }

        #[tokio::test]
        async fn a_missing_program_fails_to_start() {
            let root = tempfile::tempdir().unwrap();
            let url = reqwest::Url::parse("https://example.com/page").unwrap();
            let error = download(
                &tools(root.path().join("missing-yt-dlp")),
                &url,
                root.path(),
                &CancellationToken::new(),
                &mut |_| {},
            )
            .await
            .unwrap_err();
            assert!(error.to_string().contains("Could not start"));
            assert!(leftovers(root.path()).is_empty());
        }

        #[tokio::test]
        async fn cancelling_stops_the_process_group_and_removes_partial_files() -> Result<()> {
            let root = tempfile::tempdir()?;
            let folder = root.path().join("downloads");
            let survived = root.path().join("survived");
            let program = stand_in(
                root.path(),
                &format!(
                    r#"printf 'partial' > "$temp/clip.mp4.part"
(sleep 2; touch '{survived}') &
echo 'flick-progress downloading 7 100 NA NA NA'
sleep 30
touch '{survived}'"#,
                    survived = survived.display()
                ),
            );
            let url = reqwest::Url::parse("https://example.com/page")?;
            let cancel = CancellationToken::new();
            let (progress, mut started) = tokio::sync::mpsc::unbounded_channel();
            let job = {
                let cancel = cancel.clone();
                let folder = folder.clone();
                tokio::spawn(async move {
                    download(&tools(program), &url, &folder, &cancel, &mut |u| {
                        if let FetchUpdate::Progress(p) = u
                            && p.downloaded_bytes == 7
                        {
                            let _ = progress.send(());
                        }
                    })
                    .await
                })
            };
            tokio::time::timeout(Duration::from_secs(10), started.recv())
                .await?
                .context("stand-in did not report progress")?;
            assert_eq!(leftovers(&folder).len(), 1);
            let stopped = Instant::now();
            cancel.cancel();
            let error = tokio::time::timeout(Duration::from_secs(10), job)
                .await??
                .unwrap_err();
            assert!(error.is::<Cancelled>());
            assert!(stopped.elapsed() < Duration::from_secs(5));
            assert!(leftovers(&folder).is_empty());
            assert_eq!(std::fs::read_dir(&folder)?.count(), 0);
            tokio::time::sleep(Duration::from_millis(2500)).await;
            assert!(
                !survived.exists(),
                "a stand-in process outlived cancellation"
            );
            Ok(())
        }
    }
}
