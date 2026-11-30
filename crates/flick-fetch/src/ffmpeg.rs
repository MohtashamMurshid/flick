//! FFmpeg for yt-dlp, which joins a site's separate video and audio streams
//! with it. YouTube offers its best video and audio only as separate
//! streams, and no single file with both, so without FFmpeg its videos fail.
//!
//! The macOS app carries Homebrew's `ffmpeg` and `ffprobe` beside its
//! executable (`scripts/package-macos.sh`). On Windows and Linux, Flick
//! installs yt-dlp's own FFmpeg builds into its tools folder when the person
//! asks, checked against the release's checksums like yt-dlp itself.

use crate::{
    Cancelled,
    ytdlp::{self, find_program},
};
use anyhow::{Context, Result, ensure};
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

const MANUAL: &str = "https://ffmpeg.org/download.html";
/// yt-dlp's FFmpeg builds, by their stable download links.
const RELEASES: &str = "https://github.com/yt-dlp/FFmpeg-Builds/releases/download/latest";
/// What yt-dlp runs: `ffmpeg` merges and fixes files, `ffprobe` inspects
/// them (its HLS fix-up asks ffprobe for the container).
const PROGRAMS: [&str; 2] = ["ffmpeg", "ffprobe"];

/// The FFmpeg for yt-dlp, if there is one: on `PATH`, then beside Flick
/// (where the macOS app carries its own), then beside yt-dlp, then common
/// install folders, and last Flick's tools folder.
pub fn find(ytdlp: Option<&Path>) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok();
    find_in(
        std::env::var_os("PATH").as_deref(),
        exe.as_deref().and_then(Path::parent),
        ytdlp,
        ytdlp::extra_dirs(),
    )
}

fn find_in(
    path: Option<&OsStr>,
    flick: Option<&Path>,
    ytdlp: Option<&Path>,
    extra: Vec<PathBuf>,
) -> Option<PathBuf> {
    let mut dirs = Vec::new();
    dirs.extend(flick.map(Path::to_owned));
    dirs.extend(ytdlp.and_then(Path::parent).map(Path::to_owned));
    dirs.extend(extra);
    find_program(None, "", path, &dirs, "ffmpeg").ok()
}

/// yt-dlp needed FFmpeg for a download, and Flick found none. Flick's window
/// offers to install it where yt-dlp's FFmpeg builds have one for this
/// computer ([`release_asset`]); the message says how to install it by hand.
#[derive(Debug)]
pub struct MissingFfmpeg;

impl std::fmt::Display for MissingFfmpeg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "yt-dlp needs FFmpeg to combine this video's separate video and audio. Install FFmpeg ({MANUAL}) and put it on PATH."
        )?;
        if release_asset().is_none() {
            write!(
                f,
                " yt-dlp's FFmpeg builds have none for this computer, so Flick can't install it."
            )?;
        }
        Ok(())
    }
}

impl std::error::Error for MissingFfmpeg {}

impl MissingFfmpeg {
    /// Whether `error`, or a failed download's message, is this one.
    pub fn is(error: &anyhow::Error) -> bool {
        error.downcast_ref::<Self>().is_some()
    }

    pub fn matches(message: &str) -> bool {
        message == Self.to_string()
    }
}

/// The name of yt-dlp's FFmpeg build for this computer in its releases.
/// None where there is none, including macOS, whose app carries FFmpeg.
pub fn release_asset() -> Option<&'static str> {
    release_asset_for(std::env::consts::OS, std::env::consts::ARCH)
}

fn release_asset_for(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("windows", "x86_64") => Some("ffmpeg-master-latest-win64-gpl.zip"),
        ("windows", "aarch64") => Some("ffmpeg-master-latest-winarm64-gpl.zip"),
        ("windows", "x86") => Some("ffmpeg-master-latest-win32-gpl.zip"),
        ("linux", "x86_64") => Some("ffmpeg-master-latest-linux64-gpl.tar.xz"),
        ("linux", "aarch64") => Some("ffmpeg-master-latest-linuxarm64-gpl.tar.xz"),
        _ => None,
    }
}

/// Downloads yt-dlp's latest FFmpeg build for this computer into
/// [`ytdlp::tools_dir`]: checks the archive against the release's
/// `checksums.sha256`, unpacks `ffmpeg` and `ffprobe`, starts each once, and
/// returns the path of `ffmpeg`. `progress` gets the bytes so far and the
/// size, when known; unpacking has no size.
pub async fn install(
    cancel: &CancellationToken,
    mut progress: impl FnMut(u64, Option<u64>) + Send,
) -> Result<PathBuf> {
    let asset = release_asset().with_context(|| {
        format!(
            "yt-dlp's FFmpeg builds have none for this computer. Install FFmpeg yourself: {MANUAL}"
        )
    })?;
    let dir = ytdlp::tools_dir().context("Flick has no data folder to install FFmpeg into")?;
    let client = crate::http::client()?;
    install_from(
        &client,
        &format!("{RELEASES}/checksums.sha256"),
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
    tokio::fs::create_dir_all(dir)
        .await
        .with_context(|| format!("Could not create {}", dir.display()))?;
    // GNU tar reads `host:` at the start of a relative name as another computer.
    let dir = std::path::absolute(dir)?;
    // The archive and what it unpacks stay in a private folder until both
    // programs have started, so a failure leaves nothing behind.
    let staging = dir.join(".ffmpeg-install");
    remove_dir(&staging).await;
    tokio::fs::create_dir(&staging)
        .await
        .with_context(|| format!("Could not create {}", staging.display()))?;
    let result = async {
        let archive = staging.join(asset);
        ytdlp::download_checked(
            client, sums_url, asset_url, asset, &archive, "FFmpeg", cancel, progress,
        )
        .await?;
        let unpacked = unpack(&archive, asset, &staging, cancel).await?;
        for (program, name) in unpacked.iter().zip(PROGRAMS) {
            let metadata = tokio::fs::symlink_metadata(program)
                .await
                .with_context(|| format!("The FFmpeg download has no {name}"))?;
            ensure!(
                metadata.is_file(),
                "The FFmpeg download's {name} is not a file"
            );
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                tokio::fs::set_permissions(program, std::fs::Permissions::from_mode(0o755)).await?;
            }
            let version =
                ytdlp::version(program, "-version", Duration::from_secs(60), name).await?;
            tracing::info!(program = name, %version, "Unpacked FFmpeg");
        }
        place(&unpacked, &dir).await
    }
    .await;
    remove_dir(&staging).await;
    result
}

/// Moves the unpacked programs into `dir`: `ffprobe` first, since FFmpeg is
/// found by `ffmpeg`, which then always has its `ffprobe` beside it.
async fn place(unpacked: &[PathBuf], dir: &Path) -> Result<PathBuf> {
    let mut placed: Vec<PathBuf> = Vec::new();
    for (program, name) in unpacked.iter().zip(PROGRAMS).rev() {
        let target = dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        if let Err(error) = tokio::fs::rename(program, &target).await {
            for done in &placed {
                let _ = tokio::fs::remove_file(done).await;
            }
            return Err(error)
                .with_context(|| format!("Could not install {name} at {}", target.display()));
        }
        placed.push(target);
    }
    let ffmpeg = placed.pop().context("FFmpeg has no programs")?;
    tracing::info!(path = %ffmpeg.display(), "Installed FFmpeg");
    Ok(ffmpeg)
}

/// Unpacks `ffmpeg` and `ffprobe` from a build's archive into `into` with
/// the system's tar. Windows 10 and later ship bsdtar, which reads zip
/// files; Linux has tar, which reads xz-compressed archives with `xz`. Both
/// tell the compression from the archive.
async fn unpack(
    archive: &Path,
    asset: &str,
    into: &Path,
    cancel: &CancellationToken,
) -> Result<Vec<PathBuf>> {
    let stem = asset
        .strip_suffix(".zip")
        .or_else(|| asset.strip_suffix(".tar.xz"))
        .with_context(|| format!("Flick can't unpack {asset}"))?;
    let members = PROGRAMS
        .map(|name| format!("{stem}/bin/{name}{}", std::env::consts::EXE_SUFFIX))
        .to_vec();
    let tar = tar_program();
    let mut command = Command::new(&tar);
    command
        .arg("-x")
        .arg("-f")
        .arg(archive)
        .arg("-C")
        .arg(into)
        .args(&members)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(ytdlp::CREATE_NO_WINDOW);
    let output = tokio::select! {
        () = cancel.cancelled() => return Err(Cancelled.into()),
        output = command.output() => output.with_context(|| {
            format!("Could not start {} to unpack FFmpeg", tar.display())
        })?,
    };
    ensure!(
        output.status.success(),
        "Could not unpack FFmpeg: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(members.iter().map(|member| into.join(member)).collect())
}

/// Windows' own tar, not whichever comes first on `PATH`: the GNU tar that
/// Git for Windows adds reads no zip files.
fn tar_program() -> PathBuf {
    #[cfg(windows)]
    if let Some(root) = std::env::var_os("SystemRoot") {
        return Path::new(&root).join("System32").join("tar.exe");
    }
    let usual = ["/usr/bin", "/bin"].map(PathBuf::from);
    find_program(None, "", std::env::var_os("PATH").as_deref(), &usual, "tar")
        .unwrap_or_else(|_| PathBuf::from("tar"))
}

/// Removes a folder and everything in it, if it exists.
async fn remove_dir(dir: &Path) {
    match tokio::fs::remove_dir_all(dir).await {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            tracing::warn!(%error, dir = %dir.display(), "Could not remove an unfinished FFmpeg install");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_assets_and_checksums_are_read_as_published() {
        assert_eq!(
            release_asset_for("windows", "x86_64"),
            Some("ffmpeg-master-latest-win64-gpl.zip")
        );
        assert_eq!(
            release_asset_for("windows", "aarch64"),
            Some("ffmpeg-master-latest-winarm64-gpl.zip")
        );
        assert_eq!(
            release_asset_for("windows", "x86"),
            Some("ffmpeg-master-latest-win32-gpl.zip")
        );
        assert_eq!(
            release_asset_for("linux", "x86_64"),
            Some("ffmpeg-master-latest-linux64-gpl.tar.xz")
        );
        assert_eq!(
            release_asset_for("linux", "aarch64"),
            Some("ffmpeg-master-latest-linuxarm64-gpl.tar.xz")
        );
        // The macOS app carries its own; FFmpeg-Builds has no macOS builds.
        assert_eq!(release_asset_for("macos", "aarch64"), None);
        assert_eq!(release_asset_for("macos", "x86_64"), None);
        assert_eq!(release_asset_for("linux", "arm"), None);
        assert_eq!(release_asset_for("freebsd", "x86_64"), None);

        // From the release's checksums.sha256 on 2026-11-30, where each
        // build sits beside a `-shared` one whose name contains it.
        let sums = "\
d8d843863f916d8568355c18d69f954ed1a2fb7a8b32d0f07fae6df3ceb87f8a  ffmpeg-master-latest-win64-gpl-shared.zip
e4fed06ebac7bd687b7cc92b5300c644c3e6439a29dd2352524e3bad92fc826a  ffmpeg-master-latest-win64-gpl.zip
8be367b12a25d4fce0a3d0cf7c583bf43e35dd0a6558e048baaa391d453a4c39  ffmpeg-master-latest-winarm64-gpl-shared.zip
a52d8a1ab4c29e70761e8bd9fd2e5502982820a87e04e11e92ac22ec39632e4c  ffmpeg-master-latest-winarm64-gpl.zip
bf7daa9c90d3f8e2e4547f55a7f82be764a8544d3b6106e55580b46021332166  ffmpeg-master-latest-linux64-gpl.tar.xz
6bf840e3475a478fab61082413e0314f182950495b921559df0dbb119ffcd517  ffmpeg-master-latest-linuxarm64-gpl.tar.xz
";
        let sum = |asset| ytdlp::expected_sha256(sums, asset);
        assert_eq!(
            sum("ffmpeg-master-latest-win64-gpl.zip").as_deref(),
            Some("e4fed06ebac7bd687b7cc92b5300c644c3e6439a29dd2352524e3bad92fc826a")
        );
        assert_eq!(
            sum("ffmpeg-master-latest-winarm64-gpl.zip").as_deref(),
            Some("a52d8a1ab4c29e70761e8bd9fd2e5502982820a87e04e11e92ac22ec39632e4c")
        );
        assert_eq!(
            sum("ffmpeg-master-latest-linux64-gpl.tar.xz").as_deref(),
            Some("bf7daa9c90d3f8e2e4547f55a7f82be764a8544d3b6106e55580b46021332166")
        );
        assert_eq!(
            sum("ffmpeg-master-latest-linuxarm64-gpl.tar.xz").as_deref(),
            Some("6bf840e3475a478fab61082413e0314f182950495b921559df0dbb119ffcd517")
        );
        assert_eq!(sum("ffmpeg-master-latest-win32-gpl.zip"), None);
    }

    #[test]
    fn missing_ffmpeg_is_recognized_by_type_and_message() {
        let error = anyhow::Error::new(MissingFfmpeg);
        assert!(MissingFfmpeg::is(&error));
        assert!(MissingFfmpeg::matches(&format!("{error:#}")));
        assert!(error.to_string().contains(MANUAL));
        // Only this computer's own message, so a check on one computer
        // can't take another's for it.
        assert_eq!(
            error.to_string().contains("can't install it"),
            release_asset().is_none()
        );
        let other = anyhow::anyhow!(
            "yt-dlp: [youtube] x: Requested format is not available. Install FFmpeg so yt-dlp can combine separate video and audio."
        );
        assert!(!MissingFfmpeg::is(&other));
        assert!(!MissingFfmpeg::matches(&other.to_string()));
        assert!(!MissingFfmpeg::matches(
            &crate::ytdlp::MissingYtdlp.to_string()
        ));
    }

    #[test]
    fn found_on_path_then_beside_flick_then_beside_ytdlp_then_elsewhere() {
        let root = tempfile::tempdir().unwrap();
        let folder = |name: &str| {
            let dir = root.path().join(name);
            std::fs::create_dir_all(&dir).unwrap();
            let program = dir.join(format!("ffmpeg{}", std::env::consts::EXE_SUFFIX));
            std::fs::write(&program, "").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            (dir, program)
        };
        let (path_dir, on_path) = folder("path");
        let (flick, beside_flick) = folder("flick");
        let (ytdlp_dir, beside_ytdlp) = folder("yt-dlp");
        let (tools, in_tools) = folder("tools");
        let ytdlp = ytdlp_dir.join("yt-dlp");
        let path = std::env::join_paths([&path_dir]).unwrap();
        let empty = Some(OsStr::new(""));
        let find = |path, flick, ytdlp| find_in(path, flick, ytdlp, vec![tools.clone()]);

        assert_eq!(
            find(Some(path.as_os_str()), Some(&flick), Some(&ytdlp)),
            Some(on_path)
        );
        assert_eq!(find(empty, Some(&flick), Some(&ytdlp)), Some(beside_flick));
        assert_eq!(find(empty, None, Some(&ytdlp)), Some(beside_ytdlp));
        assert_eq!(find(empty, None, None), Some(in_tools));
        assert_eq!(find_in(empty, None, None, Vec::new()), None);
    }

    /// Writes a build's archive as FFmpeg-Builds lays it out, with stand-in
    /// programs that print a version, and returns its bytes.
    #[cfg(unix)]
    fn stand_in_archive(root: &Path, asset: &str, programs: &[&str]) -> Vec<u8> {
        use std::os::unix::fs::PermissionsExt;
        let (stem, format) = match asset.strip_suffix(".zip") {
            Some(stem) => (stem, Some("zip")),
            None => (asset.strip_suffix(".tar.xz").unwrap(), None),
        };
        let build = root.join("build");
        let bin = build.join(stem).join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(build.join(stem).join("LICENSE.txt"), "GPL").unwrap();
        for name in programs.iter().chain(&["ffplay"]) {
            let program = bin.join(name);
            std::fs::write(
                &program,
                format!("#!/bin/sh\necho '{name} version stand-in'\n"),
            )
            .unwrap();
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let archive = root.join(asset);
        let mut tar = std::process::Command::new("tar");
        match format {
            Some(format) => tar.args(["--format", format, "-cf"]),
            None => tar.arg("-cJf"),
        };
        let status = tar
            .arg(&archive)
            .arg("-C")
            .arg(&build)
            .arg(stem)
            .status()
            .unwrap();
        assert!(status.success());
        std::fs::remove_dir_all(&build).unwrap();
        let bytes = std::fs::read(&archive).unwrap();
        std::fs::remove_file(&archive).unwrap();
        bytes
    }

    /// Installs stand-in builds from loopback servers: one checked, unpacked,
    /// and started; one whose checksum doesn't match; and one checked
    /// archive without ffprobe. The last two leave nothing behind.
    #[cfg(unix)]
    #[tokio::test]
    async fn install_checks_the_archive_and_unpacks_ffmpeg_and_ffprobe() -> Result<()> {
        use crate::http::tests::{Behavior, serve};
        use sha2::Digest as _;
        use std::sync::Arc;

        let hex = |bytes: &[u8]| -> String {
            sha2::Sha256::digest(bytes)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect()
        };
        let client = reqwest::Client::builder().no_proxy().build()?;
        let cancel = CancellationToken::new();
        let root = tempfile::tempdir()?;
        let names = |dir: &Path| -> Vec<String> {
            let mut names = std::fs::read_dir(dir)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect::<Vec<_>>();
            names.sort();
            names
        };

        // tar.xz as for Linux everywhere; zip, as for Windows, where the
        // system tar is bsdtar, as Windows' is.
        let mut assets = vec!["ffmpeg-master-latest-linux64-gpl.tar.xz"];
        if cfg!(target_os = "macos") {
            assets.push("ffmpeg-master-latest-win64-gpl.zip");
        }
        for asset in assets {
            let archive = stand_in_archive(root.path(), asset, &PROGRAMS);
            let sums = format!(
                "{}  {asset}-shared\n{}  {asset}\n",
                "0".repeat(64),
                hex(&archive)
            );
            let size = archive.len() as u64;
            let (archive_url, _, archive_server) =
                serve(Arc::new(archive), Behavior::default()).await;
            let (sums_url, _, sums_server) =
                serve(Arc::new(sums.into_bytes()), Behavior::default()).await;
            let tools = root.path().join(format!("tools-{asset}"));
            let mut seen = Vec::new();
            let installed = install_from(
                &client,
                &sums_url,
                &archive_url,
                asset,
                &tools,
                &cancel,
                &mut |done, total| seen.push((done, total)),
            )
            .await?;
            assert_eq!(installed, tools.join("ffmpeg"));
            assert_eq!(names(&tools), ["ffmpeg", "ffprobe"], "{asset}");
            for program in PROGRAMS {
                let program = tools.join(program);
                assert!(ytdlp::executable(&program));
                let version =
                    ytdlp::version(&program, "-version", Duration::from_secs(10), "test").await?;
                assert!(version.ends_with("version stand-in"), "{version}");
            }
            assert!(seen.contains(&(size, Some(size))));
            assert_eq!(seen.last(), Some(&(size, None)));
            sums_server.abort();
            archive_server.abort();
        }

        let asset = "ffmpeg-master-latest-linux64-gpl.tar.xz";
        let archive = stand_in_archive(root.path(), asset, &PROGRAMS);
        let (archive_url, _, archive_server) = serve(Arc::new(archive), Behavior::default()).await;
        let wrong = format!("{}  {asset}\n", "0".repeat(64));
        let (sums_url, _, sums_server) =
            serve(Arc::new(wrong.into_bytes()), Behavior::default()).await;
        let elsewhere = root.path().join("wrong-checksum");
        let error = install_from(
            &client,
            &sums_url,
            &archive_url,
            asset,
            &elsewhere,
            &cancel,
            &mut |_, _| {},
        )
        .await
        .unwrap_err();
        assert!(format!("{error:#}").contains("checksum"), "{error:#}");
        assert!(names(&elsewhere).is_empty());
        sums_server.abort();
        archive_server.abort();

        let incomplete = stand_in_archive(root.path(), asset, &["ffmpeg"]);
        let sums = format!("{}  {asset}\n", hex(&incomplete));
        let (archive_url, _, archive_server) =
            serve(Arc::new(incomplete), Behavior::default()).await;
        let (sums_url, _, sums_server) =
            serve(Arc::new(sums.into_bytes()), Behavior::default()).await;
        let elsewhere = root.path().join("without-ffprobe");
        let error = install_from(
            &client,
            &sums_url,
            &archive_url,
            asset,
            &elsewhere,
            &cancel,
            &mut |_, _| {},
        )
        .await
        .unwrap_err();
        assert!(
            format!("{error:#}").contains("Could not unpack FFmpeg"),
            "{error:#}"
        );
        assert!(names(&elsewhere).is_empty());
        sums_server.abort();
        archive_server.abort();
        Ok(())
    }
}
