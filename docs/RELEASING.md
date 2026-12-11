# Releasing Flick

Flick's version is the `version` in `Cargo.toml`, and it follows [semantic versioning](https://semver.org). It changes only through **changesets**, small Markdown files that describe a change. [Knope](https://knope.tech) 0.24.0 reads them to choose the next version and write [CHANGELOG.md](../CHANGELOG.md), and GitHub Actions does the rest. Nobody edits the version or the changelog by hand.

```mermaid
flowchart LR
  A[Pull request with<br>.changeset/*.md] -->|merge| B[main]
  B -->|prepare-release.yml| C[Release PR<br>from branch release]
  C -->|merge| D[release.yml]
  D --> E[macOS DMG built<br>and smoke-tested]
  E --> F[Tag vX.Y.Z and<br>GitHub release]
```

## 1. Add a changeset to each pull request

Any change a user would notice gets a changeset in the same pull request. Refactors, tests, CI, and internal docs don't need one.

```sh
knope document-change   # asks for the type and a summary, then writes .changeset/<name>.md
```

Or write the file by hand. The name doesn't matter; the content does:

```markdown
---
default: minor
---

# Subtitles follow the playback speed

The heading is the one-line entry in the changelog. Anything below it becomes
the entry's body, so add detail only when users need it.
```

`default` is the package name Knope uses for a single-package repository. The type is one of:

| Type | Use for | Changelog section |
| --- | --- | --- |
| `major` | Something users must adapt to: settings that reset, removed features, changed file locations | Breaking Changes |
| `minor` | A new feature | Features |
| `patch` | A bug fix | Fixes |

While Flick is below 1.0.0, Knope applies semantic versioning's rule for 0.x versions: `major` raises the minor number (0.1.0 → 0.2.0), and `minor` and `patch` raise the patch number (0.1.0 → 0.1.1). From 1.0.0 on, each type raises its own number. The highest type among all pending changesets decides the bump.

To install Knope, run `cargo install knope --version 0.24.0 --locked`, or download a binary from its [releases](https://github.com/knope-dev/knope/releases/tag/knope%2Fv0.24.0). Knope is optional for contributors; a hand-written file works the same way. `knope prepare-release --dry-run` previews the next version and changelog without changing anything.

## 2. The release pull request

On every push to `main` that has changesets, `.github/workflows/prepare-release.yml` runs `knope prepare-release` on a fresh `release` branch:

1. It bumps `Cargo.toml` and `Cargo.lock` to the next version.
2. It adds a section for that version to the top of `CHANGELOG.md`.
3. It deletes the changesets it used.
4. It force-pushes `release` and opens, or updates, the pull request **chore: prepare release X.Y.Z** against `main`.

The pull request collects changes as more pull requests merge, so there is one release pull request at a time. Its title shows the version it will publish, and its body shows the changelog. Pushes to `main` without changesets leave it alone.

**First release.** When `CHANGELOG.md` has no section for the version in `Cargo.toml`, that version was never prepared. This is true only before the first release. The workflow then releases that version (0.1.0) instead of bumping past it.

**Choosing the version yourself**, for example for 1.0.0: in GitHub, go to **Actions → Prepare release → Run workflow** and enter the version. The release pull request is rebuilt with that version. Changesets are still required, because they become the release notes.

**Repository setting.** The workflow opens the pull request with the built-in `GITHUB_TOKEN`. That needs **Settings → Actions → General → Workflow permissions → Allow GitHub Actions to create and approve pull requests** turned on. With it off, `knope prepare-release` fails when it opens the pull request, after pushing the branch.

**No CI on the release pull request.** GitHub does not start workflows for branches pushed with `GITHUB_TOKEN`, so the Native builds checks don't run on it. The pull request changes only the version and the changelog, and `release.yml` builds and tests the app before it publishes anything. If you want CI on it, push an empty commit to `release` yourself, or give the workflow a fine-grained personal access token as `GITHUB_TOKEN` instead.

## 3. Merging releases

Merging the release pull request runs `.github/workflows/release.yml`:

1. **macOS** (`macos-latest`, Apple silicon): installs mpv and FFmpeg with Homebrew and runs `scripts/package-macos.sh` on the merge commit, which bundles libmpv into `Flick.app` and makes the DMG. It then hides Homebrew's libraries and plays a generated test video from the mounted DMG with `flick --smoke-test`. If that fails, nothing is published.
2. **Publish** (`ubuntu-latest`): `knope release` creates the tag `vX.Y.Z` on the merge commit and a GitHub release named `X.Y.Z (date)`. The release body is that version's `CHANGELOG.md` section, and these files are attached:

| File | Contents |
| --- | --- |
| `Flick-macOS-arm64.dmg` | `Flick.app` for Apple silicon, signed ad hoc, with libmpv and its libraries inside |
| `Flick-macOS-arm64.dmg.sha256` | Its SHA-256, in `shasum -a 256 -c` format |
| `Flick-Linux-x86_64.rpm` | Fedora x86_64 package, installed and smoke-tested with Fedora's system libraries before upload |
| `Flick-Linux-x86_64.rpm.sha256` | The RPM's SHA-256, in `sha256sum -c` format |

The file names carry no version, so `https://github.com/MohtashamMurshid/flick/releases/latest/download/Flick-macOS-arm64.dmg` always points at the newest release. The website and `scripts/install-macos.sh` rely on that. So does the app: `apps/desktop/src/updates.rs` reads the latest release from GitHub's API, compares its tag with its own version, and links to the asset named `Flick-macOS-arm64.dmg`. Keep that name and the `vX.Y.Z` tags, or the update notice can't find a download.

The macOS job first checks that no tag exists for the version in `Cargo.toml` and that `CHANGELOG.md` has its section, so a release can never be published twice.

**A new workspace crate** must be added to `versioned_files` in `knope.toml`. Otherwise its `Cargo.lock` entry keeps the old version, and the release build stops at `cargo --locked`. `scripts/check-knope-crates.sh` checks this in CI.

**If a release stops before publication**, the version is already on `main`. Confirm that the tag is still absent before retrying. For a transient failure such as a Homebrew outage, use **Re-run failed jobs**. If the code needs a fix, merge it in a normal pull request and use **Actions → Release → Run workflow** on `main` to publish the version in `Cargo.toml`. A changeset in the fix goes into the next release. A failure in an optional packaging job can leave a published release without that package. See [Linux AppImage](#linux-appimage) for adding its files to an existing release.

## Linux AppImage

The AppImage job builds Flick and runs `scripts/package-appimage.sh` in a clean Ubuntu 24.04 x86_64 container. It packages libmpv, FFmpeg, and the DVD and Blu-ray libraries with Flick. It uses the host graphics and audio libraries. The job tests playback on fresh Ubuntu and Fedora containers and opens a window on virtual Wayland. If it passes, the release includes `Flick-x86_64.AppImage`, its `.sha256`, and its `.sources.tar`. The source archive carries the exact Ubuntu source packages for the bundled libraries and the AppImage runtime sources. GitHub also attaches the Flick source for the release tag. The AppImage is optional, so a failed AppImage job can leave the release without these three files.

To add a missing AppImage to an existing release, run the standalone **Linux AppImage** workflow on the release tag. After it succeeds, download the `flick-appimage` artifact into an empty directory, verify its checksum, and attach all three files to that tag. Set `tag` to the existing release tag and use the ID of the successful workflow run in place of `RUN_ID`.

```sh
gh workflow run package-appimage.yml --ref "$tag"
gh run download RUN_ID -n flick-appimage
sha256sum -c Flick-x86_64.AppImage.sha256
gh release upload "$tag" Flick-x86_64.AppImage Flick-x86_64.AppImage.sha256 Flick-x86_64.AppImage.sources.tar
```

For a local build, add `libmpv2 libdvdnav4 libbluray2 ffmpeg curl file desktop-file-utils squashfs-tools` to the [desktop build prerequisites](VALIDATION.md#native-build-prerequisites). Enable `deb-src` in the Ubuntu APT sources and refresh the package index. Run `scripts/package-appimage.sh` to put the AppImage, source archive, and checksum in `target/package-appimage/`.

## Signing and notarization

Releases are signed ad hoc, so macOS blocks their first launch. [Distributing without a Developer ID](PACKAGING.md#distributing-without-a-developer-id) explains what users see, the ways around it, and what changes with an Apple Developer account. When the `MACOS_*` secrets in [Packaging](PACKAGING.md#continuous-integration) are set, `release.yml` signs with the Developer ID and notarizes instead, with no other change.

## Android APK

The Android workflow (`.github/workflows/android.yml`) builds a debug APK for each change to `apps/android` and keeps it as a workflow artifact for testing. A throwaway debug key signs it, so it can't update an installed release build. The release workflow's Android job builds the release APK and attaches it as `Flick-Android.apk`, with its `.sha256`, once a signing key is set up; until then it warns and the release has no APK. To set up the key:

1. **Make the signing key once**, outside the repository: `keytool -genkeypair -v -keystore flick-release.jks -alias flick -keyalg RSA -keysize 4096 -validity 10000`. Android installs an update only when the same key signed it, so keep a backup. If the key is lost, people must uninstall Flick before installing a newer one.
2. **Store it as repository secrets**: `ANDROID_KEYSTORE_BASE64` (from `base64 -i flick-release.jks`), `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`, and `ANDROID_KEY_PASSWORD`.
3. **That's all.** The Android job decodes the keystore to a temporary file and runs `./gradlew :app:assembleRelease -PflickVersionName=X.Y.Z -PflickVersionCode=N` in `apps/android`, with the version from `Cargo.toml` and the code 10000 × major + 100 × minor + patch, so it grows with every release. Gradle's `signingConfigs.release` reads the key from `FLICK_ANDROID_KEYSTORE`, `FLICK_ANDROID_KEYSTORE_PASSWORD`, `FLICK_ANDROID_KEY_ALIAS`, and `FLICK_ANDROID_KEY_PASSWORD`, then aligns and signs the minified APK. The job checks it with `apksigner verify --print-certs` and stages it for Publish. A version-free name keeps `releases/latest/download/Flick-Android.apk` stable, as for the DMG.

People installing the APK directly must allow installs from that source on their device. A Play Store listing would need an app bundle (`:app:bundleRelease`) and Play App Signing, which this flow doesn't cover.

## What is not released yet

- **Intel Macs, reliably.** `macos-15-intel` builds `Flick-macOS-x86_64.dmg` beside the Apple-silicon one, but a failure there doesn't hold back the release. Since December 2026 Homebrew has no Intel bottles for some of mpv's dependencies (OpenSSL, Python, and Deno with LLVM through yt-dlp), so it compiles them; the install step's 30-minute limit then fails the Intel build, and the release goes out without the Intel DMG. Intel Macs still get the update notice for such a release, but with no Intel file it opens the release page instead of a download. Shipping Intel again needs libmpv from somewhere other than Homebrew's bottles.
- **Windows installer and Linux repositories.** Releases attach a Windows zip with libmpv inside and a Linux tarball, `.deb`, and `.rpm` using the system's libmpv. CI tests playback before publishing each package.
- **Android.** CI builds a debug APK and runs the unit tests. Releases attach a signed APK once the signing key's secrets are set, as in [Android APK](#android-apk); the job has not run with a key yet.
- **Installing updates from the app.** Flick says when a newer version is out and opens its download, but it doesn't replace itself. Users install the new DMG themselves.
