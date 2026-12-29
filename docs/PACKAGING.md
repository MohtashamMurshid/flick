# Packaging Flick for macOS

`scripts/package-macos.sh` builds `Flick.app` with libmpv, FFmpeg's `ffmpeg` and `ffprobe` programs, and every non-system library they need inside the bundle. It then signs the app with the hardened runtime, can notarize and staple it, and wraps it in a compressed DMG. The result should run on a Mac without `brew install mpv`, and download YouTube videos without `brew install ffmpeg`.

**Status: the ad-hoc path works on macOS; Developer ID signing and notarization are untested.** The script, entitlements, and CI job were written on Linux (see [validation](VALIDATION.md#macos-packaging-script-on-2026-10-24)). Since 2026-11-29 the `macos-package` job has built, verified, and smoke-tested an ad-hoc app and DMG on `macos-latest`, with Homebrew's libraries hidden, and `release.yml` did the same for the published 0.1.0. No Developer ID was available, so signing with one, notarization, and stapling have never run.

## Requirements

- macOS with full Xcode, as for any [native build](VALIDATION.md#macos), and the pinned Rust toolchain.
- libmpv for the build machine's architecture. Homebrew's is the default: `brew install mpv`, which brings FFmpeg, whose `ffmpeg` and `ffprobe` the script bundles too. The script copies from an existing installation and never downloads anything.
- A JDK, 8 to 21, for libbluray's Java classes, which BD-J (Java) Blu-ray menus need and neither Homebrew nor MSYS2 ships. `scripts/build-libbluray-jar.sh` builds them from libbluray's release source with Apache Ant: it downloads libbluray's source, and Ant unless `ant` is on the `PATH`, both pinned by SHA-512, and finds the JDK through `JAVA_HOME`, `/usr/libexec/java_home`, or the `PATH`. That is the only download. To skip it, pass `--bdj-classes` (or set `FLICK_BDJ_CLASSES`) to a folder that already holds `libbluray-j2se-VERSION.jar` and `libbluray-awt-j2se-VERSION.jar` for the bundled libbluray's version.
- For distribution: a Developer ID Application certificate and notarization credentials. Without them the app is signed ad hoc, which suits CI and local testing only.

## Usage

```sh
# Ad-hoc signed app and DMG in target/macos/
scripts/package-macos.sh

# Check settings and print the plan and Info.plist; works on any OS
scripts/package-macos.sh --dry-run

# Developer ID signing, notarization through a stored keychain profile
xcrun notarytool store-credentials flick-notary \
  --apple-id you@example.com --team-id TEAMID1234
FLICK_CODESIGN_IDENTITY="Developer ID Application: Your Name (TEAMID1234)" \
FLICK_NOTARY_KEYCHAIN_PROFILE=flick-notary \
  scripts/package-macos.sh

# Re-check an existing bundle
scripts/package-macos.sh --verify target/macos/Flick.app
```

Outputs go to `target/macos/Flick.app` and `target/macos/Flick-VERSION-ARCH.dmg`. The script refuses to replace either unless `--force` is given. It assembles everything in a hidden staging directory and moves the results into place only after every step succeeds.

| Option | Purpose |
| --- | --- |
| `--prefix DIR` | Prefix whose `lib/` holds libmpv. Default: `brew --prefix`, then `/opt/homebrew` or `/usr/local`. Env: `FLICK_MPV_PREFIX`. |
| `--libmpv FILE` | A specific libmpv dylib. Env: `FLICK_MPV_DYLIB`. |
| `--ffmpeg FILE` | The `ffmpeg` program to bundle, with the `ffprobe` beside it. Default: `PREFIX/bin/ffmpeg`. They must link the same FFmpeg libraries as libmpv, or two libraries would share a name and the script stops. Env: `FLICK_FFMPEG_BIN`. |
| `--output-dir DIR` | Output directory. Default: `target/macos`. |
| `--min-macos X.Y` | `LSMinimumSystemVersion`; cannot be lower than the bundled binaries require. |
| `--entitlements FILE` | Replace the entitlements plist. |
| `--skip-build` | Package the existing `target/release/flick`. |
| `--no-dmg` | Stop after the app. |
| `--force` | Replace existing outputs. |
| `--dry-run` | Print the plan and Info.plist without building or writing outputs. |
| `--verify APP` | Only check an existing bundle's dylib closure and signatures, and start its `ffmpeg` and `ffprobe`. |

| Environment | Purpose |
| --- | --- |
| `FLICK_CODESIGN_IDENTITY` | Signing identity. Unset means ad hoc (`-`). |
| `FLICK_CODESIGN_KEYCHAIN` | Keychain holding that identity, if not in the search list. |
| `FLICK_BUNDLE_ID` | `CFBundleIdentifier`. Default `app.Flick.Flick`, matching the settings directory that `directories::ProjectDirs::from("app", "Flick", "Flick")` uses. |
| `FLICK_BUILD_NUMBER` | `CFBundleVersion`. Default: the `Cargo.toml` version. |
| `FLICK_NOTARY_KEYCHAIN_PROFILE` | Notarize with a `notarytool store-credentials` profile. |
| `FLICK_NOTARY_APPLE_ID`, `FLICK_NOTARY_TEAM_ID`, `FLICK_NOTARY_PASSWORD` | Notarize with an Apple ID and app-specific password. The password is passed on `notarytool`'s command line, so prefer a keychain profile on shared machines. |
| `FLICK_NOTARY_KEY`, `FLICK_NOTARY_KEY_ID`, `FLICK_NOTARY_ISSUER` | Notarize with an App Store Connect API key (`.p8` path). The issuer is omitted for individual keys. |

Exactly one complete notarization set, or none, must be present. Partial or conflicting sets are errors, and so is notarization with an ad-hoc identity.

## What the script does

1. Runs `cargo build --locked --release --package flick` unless `--skip-build` is given.
2. Copies `target/release/flick` to `Contents/MacOS/flick`, and Homebrew's `ffmpeg` and `ffprobe` (432 KB and 248 KB for FFmpeg 9.1) beside it.
3. Starting from libmpv and the three executables, reads `LC_LOAD_DYLIB`, `LC_LOAD_WEAK_DYLIB`, `LC_REEXPORT_DYLIB`, and `LC_RPATH` with `otool -l`. It resolves absolute, `@rpath/`, and `@loader_path/` install names and copies every library outside `/usr/lib` and `/System` into `Contents/Frameworks`. Each file is named after its install name, such as `libavcodec.61.dylib` and `libmpv.2.dylib`. Framework binaries, such as Python's from VapourSynth, get a `.dylib` suffix. The copies are flat: two different libraries with the same name stop the script.
4. Rewrites install names with `install_name_tool`. Each library's id becomes `@rpath/NAME`, and each dependency on a bundled library becomes `@loader_path/NAME`, so no rpath is needed. Rpaths outside the OS are deleted. The executable links nothing outside the OS today; if it ever does, those references become `@executable_path/../Frameworks/NAME`. `ffmpeg` and `ffprobe` do link FFmpeg's libraries, which libmpv already brings, so theirs point at `@executable_path/../Frameworks/NAME` and they share libmpv's copies. `dylibbundler` is not used.
5. Checks that every binary includes the host architecture. It sets `LSMinimumSystemVersion` to the highest `LC_BUILD_VERSION` minimum found in the bundle.
6. Copies libbluray's Java classes into `Contents/Frameworks`, beside libbluray, where libbluray looks for them, under the name the bundled libbluray asks for (it names `libbluray-j2se-1.5.0.jar` in its binary). They are built by `scripts/build-libbluray-jar.sh` or taken from `--bdj-classes`. Java itself is not bundled: as in VLC, BD-J menus run with a Java runtime the user installs.
7. Fails unless every dependency resolves inside the bundle or the OS, no rpath points elsewhere, `otool -L` lists no `/opt/homebrew` or `/usr/local` path, `ffmpeg` and `ffprobe` are in `Contents/MacOS`, and the Java classes are present.
8. Writes `Info.plist`, `PkgInfo`, and `Flick.icns`, built with `sips` and `iconutil` from `packaging/macos/Flick-icon-1024.png`.
9. Copies license texts into `Contents/Resources/Licenses` (see [licenses](#licenses-and-what-the-bundle-ships)).
10. Clears extended attributes and signs each file in `Contents/Frameworks` with `codesign --options runtime`, the jars as data (their signatures are kept in extended attributes, which a DMG preserves), then `ffmpeg` and `ffprobe` (see [signing](#signing-and-entitlements)), then the app with the entitlements. It then runs `codesign --verify --deep --strict`, checks that every binary has the hardened runtime flag, and starts `ffmpeg` and `ffprobe` once with `-version`. Developer ID signatures get a secure timestamp, which contacts Apple's timestamp server.
11. With credentials, zips the app with `ditto`, submits it with `xcrun notarytool submit --wait`, staples the app, and checks it with `spctl`. If Apple rejects it, the script prints `notarytool log`.
12. Creates a UDZO DMG with `hdiutil`, containing `Flick.app` and an `/Applications` link. `hdiutil` sometimes reports "Resource busy" on CI, so it retries twice. With Developer ID it signs the DMG, and with credentials it notarizes and staples it too. The app is stapled as well, so it passes Gatekeeper offline after being copied out.
13. Prints a summary with sizes, minimum macOS, library count, signing, notarization, the license manifest, and warnings.

### How Flick finds the bundled libmpv

`library_candidates()` in `apps/desktop/src/playback.rs` tries, in order: the bare names `libmpv.2.dylib`, `libmpv.1.dylib`, and `libmpv.dylib`; the same names beside the executable; `../Frameworks/` from the executable; and finally `/opt/homebrew/lib` and `/usr/local/lib`. `FLICK_MPV_LIBRARY` replaces the whole list.

Apple documents that the hardened runtime makes dyld ignore `DYLD_*` variables. dyld is also expected to restrict a bare-name `dlopen` to the fallback directory `/usr/lib` in such a process. If so, the bundled copy is found before the Homebrew paths. That restriction comes from dyld's handling of restricted processes, not from Apple's documentation, and it has not been observed for Flick. On an Intel Mac with Homebrew mpv in `/usr/local/lib`, a process without the hardened runtime could load that copy first. With a Developer ID signature, library validation would reject Homebrew's ad-hoc-signed copy, and the loader would move on. `apps/desktop/src/playback.rs` was not changed. Listing `../Frameworks` first on macOS would remove the ambiguity; that is a small follow-up. CI proves the bundled copy loads by hiding Homebrew's libraries before running the smoke test.

### How Flick finds the bundled FFmpeg

yt-dlp joins the separate video and audio streams that YouTube offers for its best quality with `ffmpeg`, and its HLS fix-up asks `ffprobe` for a file's container (without `ffprobe` it warns and remuxes anyway). `ffmpeg::find` in `crates/flick-fetch/src/ffmpeg.rs` looks on `PATH`, then beside the running executable, which in the app is `Contents/MacOS`, then beside yt-dlp, then in the usual install folders, and last in Flick's `tools` folder, and passes the one it finds to yt-dlp with `--ffmpeg-location`; yt-dlp finds `ffprobe` beside it. An app opened from the Finder has a `PATH` of `/usr/bin:/bin:/usr/sbin:/sbin`, so it uses the bundled copy. Started from a shell with Homebrew's `ffmpeg` on `PATH`, it uses that one, as it would one the user installed. The bundled programs ignore `DYLD_*` variables, as hardened binaries do, so they load only the app's libraries.

Windows and Linux packages carry no FFmpeg: Flick installs yt-dlp's FFmpeg build into its `tools` folder when someone asks (see the [user guide](USER_GUIDE.md#downloading-from-web-links)), and the `.deb` recommends the distribution's `ffmpeg`.

### How Flick finds libavcodec

AVFoundation can't play some audio in MKV and WebM files (DTS, TrueHD, Vorbis, MPEG Layer II), so Flick decodes it with libavcodec, which ships in `Contents/Frameworks` because libmpv links it. `apps/desktop/src/ffmpeg_rt.rs` loads `libavcodec.63.dylib` at run time, trying the folder of `FLICK_MPV_LIBRARY`, then `../Frameworks/` and the folder beside the executable, then the bare name, and finally `/opt/homebrew/lib` and `/usr/local/lib`: the copy libmpv uses comes first. It reaches libavutil through libavcodec's own handle, so both always come from the same build. Nothing new is bundled.

The binding reads a few fields of FFmpeg's public structures directly, which are fixed only within a major version, so it refuses anything but libavcodec 63 and libavutil 61 (FFmpeg 9). Those files then play through libmpv, as before. A bundle built against another FFmpeg major needs the offsets in `ffmpeg_rt.rs` updated; `cargo test -p flick --features runtime-shaders -- --ignored real_offsets_match_the_headers` compares them with the headers in `FFMPEG_INCLUDE` (default `/opt/homebrew/include`).

### Minimum macOS and architecture

Homebrew bottles are built for one macOS release. Their `LC_BUILD_VERSION` minimum is usually that release, so a DMG built from Homebrew on macOS 15 requires macOS 15 or later. The script reports which library sets the minimum. Supporting older systems needs libmpv and its dependencies built with an older `MACOSX_DEPLOYMENT_TARGET`.

The bundle has one architecture, the build machine's, because Homebrew installs one. A universal app would need both architectures of every library merged with `lipo`; the script does not do this.

### Paths that still point outside the bundle

Some libraries embed their build prefix as data, not as a link: for example fontconfig's configuration directory, Vulkan driver manifests (MoltenVK), VapourSynth's plugin directory, Python's standard library, and libbluray's Java support. `otool` cannot see these. The script warns and lists every bundled library that contains the prefix string. On a Mac without Homebrew, those features find nothing. Flick renders with libmpv's software API and does not use Vulkan or VapourSynth. Whether subtitle fonts are unaffected depends on libass using CoreText. That has not been checked on a Mac without Homebrew.

## Signing and entitlements

Every binary is signed with the hardened runtime, which notarization requires. The entitlements live in `packaging/macos`:

| Entitlement | `Flick.entitlements` (Developer ID) | `Flick-adhoc.entitlements` (ad hoc) |
| --- | --- | --- |
| `com.apple.security.cs.allow-unsigned-executable-memory` | yes | yes |
| `com.apple.security.cs.allow-jit` | yes | yes |
| `com.apple.security.cs.disable-library-validation` | no | yes |

- **Executable memory.** Homebrew builds mpv with `-Dlua=luajit`. One developer shipping libmpv on the Mac App Store [reported](https://dev.to/yamayu-dev/shipping-a-libmpv-based-video-player-on-the-mac-app-store-1f2l) that LuaJIT allocates executable memory during `mpv_initialize()`, even with scripts disabled. With only `allow-jit`, AMFI killed the process. Their tested configuration that worked had both `allow-jit` and `allow-unsigned-executable-memory`; Flick uses the same pair. Whether `allow-jit` alone can be dropped is untested. A libmpv built with `-Dlua=disabled` should need neither.
- **Library validation stays on for Developer ID builds.** Every bundled dylib is re-signed with the app's identity and Team ID, so the hardened runtime accepts them without `disable-library-validation`. Validation also blocks foreign dylibs, including an ad-hoc-signed Homebrew libmpv.
- **Ad-hoc builds disable library validation.** Ad-hoc signatures carry no Team ID, and library validation rejects such libraries with "mapped file has no Team ID and is not a platform binary". Without the exception, the CI smoke test could not load the bundled libmpv. Ad-hoc apps cannot be notarized and are blocked by Gatekeeper when downloaded, so this exception never reaches users through a notarized release.
- **`ffmpeg` and `ffprobe` get only what they need.** They are signed with the hardened runtime before the app. Ad hoc, they take `packaging/macos/Helper-adhoc.entitlements`, which only turns library validation off: signed ad hoc without it, `ffmpeg` stopped at launch with "mapping process and mapped file (non-platform) have different Team IDs" for `libavdevice`. They don't need JIT, executable memory, the camera, or the microphone. With a Developer ID they take no entitlements, since every dylib then carries the same Team ID; that path is untested.
- No sandbox, network, or file entitlements are needed outside the App Sandbox.

`Info.plist` adds purpose strings for the Desktop, Documents, Downloads, removable and network volumes, and the local network. macOS shows them when Flick first reads those folders or contacts local peers and the router for UPnP.

## Document types

`Info.plist` declares Flick as an alternate viewer for every video type that `crates/flick-core/src/library.rs` accepts and for `.torrent` files. Types with system identifiers use `LSItemContentTypes`. MKV, WebM, FLV, OGV, VOB, and the MPEG transport streams also have an extension list, because some macOS versions lack identifiers for them. The rank is `Alternate`, so Flick appears under Open With without taking over existing defaults.

Flick does not yet handle macOS's open-documents event. GPUI 0.2.2 delivers it through `App::on_open_urls`, which `apps/desktop/src/main.rs` does not register. Choosing Flick in Open With therefore launches it without opening the file. Paths given on the command line work. Handling this requires a change in `apps/desktop/src/main.rs`.

## Licenses and what the bundle ships

This is a record of facts and open questions, not legal advice.

The bundle redistributes Homebrew's binaries unmodified, apart from install names and signatures. The formulae on 2026-10-24 declare:

- **mpv 0.41.0:** `GPL-2.0-or-later AND LGPL-2.1-or-later`. It is built with mpv's default GPL configuration and LuaJIT.
- **FFmpeg 9.0.2:** `GPL-3.0-or-later`. It is configured with `--enable-gpl --enable-version3` and links x264, x265, and OpenSSL, among others. Since 2026-11-30 the bundle also carries this formula's `ffmpeg` and `ffprobe` programs (FFmpeg 9.1 on the Mac mini that day), linked to the same libraries. They add no new license, but they are GPL programs shipped as separate executables, so item 2 below covers their source as well. The manifest lists them as `ffmpeg` and `ffprobe` with the FFmpeg keg's license files.
- The rest of the closure is a mix of licenses, including MIT LuaJIT, LGPL VapourSynth, and Python's PSF license. It varies with each Homebrew update. The script records what was actually bundled.

For each bundled library and program, the script records its Homebrew keg: the formula, version, the license that formula declares, and its source URL. That comes from the keg's `.brew/FORMULA.rb`, or from its `sbom.spdx.json` when the formula file is absent. The record goes in `Contents/Resources/Licenses/bundled-libraries/MANIFEST.tsv`. The keg's license files are copied into `bundled-libraries/FORMULA-VERSION/`, along with its SBOM. These are files named `COPYING*`, `COPYRIGHT*`, `LICENSE*`, `LICENCE*`, `NOTICE*`, `PATENTS*`, or `UNLICENSE*`, found at the keg root, `share/doc/*/`, or `share/licenses/*/`. It warns about kegs without license files and about libraries not from a keg, and it names the GPL formulae in its summary. `Contents/Resources/Licenses` also holds Flick's MIT `LICENSE`, its `THIRD_PARTY_NOTICES.md`, the Inter font's OFL, and the Hugeicons MIT license for the interface icons.

Declared licenses are not verified against each library's build configuration. A missing license file in a keg means the text must be found and added by hand.

### Open questions before public distribution

1. **Flick's own license.** Resolved: Flick's source is under the MIT License (`LICENSE`), and `Cargo.toml` declares it. Flick calls libmpv in-process through `dlopen`. With Homebrew's GPL libmpv and GPLv3 FFmpeg, the FSF's view is that the shipped combination must be distributable under GPLv3-compatible terms. MIT is compatible, so the source license does not block distribution, but a bundle with GPL libraries is distributed under the GPL's terms as a whole. Items 2 to 6 still apply; item 4 is the way to avoid the GPL altogether.
2. **Corresponding source.** GPL and LGPL require offering the exact source of the shipped binaries, including Homebrew's patches and build flags. That means a source archive beside each release or a written offer. The manifest records source URLs, but the script does not archive sources; it downloads only libbluray's source, to build its Java classes, and discards it. Nothing provides them yet.
3. **Rust dependencies.** The executable statically links hundreds of crates under MIT, Apache-2.0, and other licenses. Their notices are not collected yet. A tool such as `cargo-about` could generate them; it is not installed or run here.
4. **An LGPL-only build.** mpv with `-Dgpl=false -Dlua=disabled`, plus an FFmpeg built without `--enable-gpl`, x264, or x265, would avoid the GPL question. It would also drop both executable-memory entitlements. It means building those libraries instead of using Homebrew's. Pass the result with `--prefix` or `--libmpv`.
5. **Codec patents.** The bundled FFmpeg includes H.264 and HEVC encoders and decoders. Patent licensing for distribution in some countries is a separate question from copyright licensing.
6. **LGPL relinking.** LGPL lets users replace the library. A user who swaps a dylib in a signed bundle breaks its signature and library validation. Whether that matters for the LGPL parts has not been assessed.
7. **libdvdcss.** For DVD menus the bundle carries libdvdnav and libdvdread, and Homebrew builds libdvdread linked to libdvdcss, so the script copies libdvdcss too (GPL-2.0). It decrypts CSS-protected DVDs, as the copy VLC links into its DVD plugin does. Laws against circumventing copy protection, such as the DMCA in the United States, make distributing it a legal question in some countries. To leave it out, build libdvdread without libdvdcss and pass that prefix; Flick then plays only unencrypted DVDs.
8. **libbluray and libaacs.** Blu-ray menus load the libbluray (LGPL-2.1) that libmpv already links, so it is in the bundle, and `--verify` checks for it. Its Java classes, built from libbluray's own release source, are under the same license; `Licenses/README.txt` says where they come from, and their source is libbluray's release tarball. The script copies neither libaacs nor libbdplus: encrypted Blu-rays play only for someone who installs those and a keys file themselves.

## Distributing without a Developer ID

Flick's releases are signed ad hoc, because notarization needs a paid Apple Developer Program membership ($99 a year), and that needs an Apple Account. A free Apple Account isn't enough: Xcode's free Personal Team certificate signs apps only for the signer's own devices, and it can't be notarized. Apple's fee waivers cover nonprofits, accredited schools, and government bodies, not individuals.

An unsigned binary doesn't run at all on Apple silicon, but an ad-hoc signature is enough. What blocks Flick is Gatekeeper's first-launch check, which applies to apps carrying the `com.apple.quarantine` attribute. Browsers, Mail, and AirDrop add that attribute to downloads; `curl`, `git`, and builds from source don't. So a user who downloads the DMG in a browser sees "Apple could not verify 'Flick' is free of malware". Since macOS 15 Sequoia, Control-click → Open no longer gets past it. The ways in:

| Route | What the user does | Notes |
| --- | --- | --- |
| **Open Anyway** | Open Flick once and click Done. Then go to **System Settings → Privacy & Security**, click **Open Anyway** beside the Flick message, and confirm with an administrator password. | Once per install and per update. This is the route Apple documents. |
| **Installer script** | `curl -fsSL https://flick.mohtasham.dev/install.sh \| bash`. The address redirects to [`scripts/install-macos.sh`](../scripts/install-macos.sh) on `main`, also reachable directly at `https://raw.githubusercontent.com/MohtashamMurshid/flick/main/scripts/install-macos.sh`. | The script downloads with `curl`, checks the DMG against the release's `.sha256`, verifies the signature, and copies `Flick.app` to `/Applications`, or to `~/Applications` when `/Applications` isn't writable. The previous copy goes to the Trash. No quarantine attribute is set, so no prompt appears. Users trust the script and GitHub instead of Apple. |
| **Remove the attribute** | `xattr -dr com.apple.quarantine /Applications/Flick.app` | Same effect as Open Anyway, for people comfortable in Terminal. |
| **Build from source** | [Getting started](../README.md#getting-started), then `scripts/package-macos.sh` | Needs full Xcode for the Metal shaders. |

Not recommended:

- **A Homebrew cask.** Homebrew quarantines cask downloads. It deprecated `--no-quarantine` in Homebrew 5.0 and has since removed it. Since 2026-09-01, the official `homebrew/cask` repository has disabled casks that fail Gatekeeper. A personal tap could strip the attribute in a `postflight` block. Homebrew's maintainers have called that worse for security, and it would hide the trade-off that the table above states openly.
- **Turning Gatekeeper off** (`spctl --master-disable`) affects every app on the Mac, and recent macOS versions limit it anyway.

Ad-hoc signatures have two more effects:

- **Permission prompts can repeat after updates.** An ad-hoc signature has no stable identity, so macOS probably records Flick's folder and local network permissions against that exact build. Each update may ask again. This is expected but not yet observed.
- **Library validation is off** (see [signing](#signing-and-entitlements)), which ad-hoc bundles need to load their own libmpv.

With a Developer ID later, set the `MACOS_*` secrets below. CI and the release workflow then sign and notarize with no other change, and the first-launch steps and the installer's reason to exist go away.

## Continuous integration

`.github/workflows/release.yml` packages each release the same way, from the merged release pull request, and attaches the DMG to the GitHub release. [Releasing](RELEASING.md) describes it.

The `macos-package` job in `.github/workflows/package-macos.yml` runs on `macos-latest`. It takes about 11 minutes, most of it the release build, so it runs only for pull requests and merges that change the packaging (`scripts/package-macos.sh`, `scripts/build-libbluray-jar.sh`, `scripts/make-test-video.sh`, `packaging/macos/`, `apps/desktop/src/playback.rs`, `apps/desktop/src/smoke.rs`, or the workflow), and when started by hand from the Actions tab:

1. Installs mpv, FFmpeg, and ShellCheck with Homebrew. It lints the scripts, checks them with macOS's `/bin/bash` 3.2, and runs a dry run.
2. Installs Temurin 17 with `actions/setup-java` and builds libbluray's Java classes once with `scripts/build-libbluray-jar.sh`, for both packaging runs (`FLICK_BDJ_CLASSES`). `release.yml` does the same.
3. Packages ad hoc with `/bin/bash`. It runs `--verify`, `codesign --verify --deep --strict`, and an `otool -L` check for Homebrew paths, then prints the entitlements, Info.plist, Frameworks, and license manifest.
4. When the secrets below are set, imports the certificate into a temporary keychain and packages again with the Developer ID, notarizing when the notary secrets exist too.
5. Generates a fixture with `scripts/make-test-video.sh`. It then moves Homebrew's `Cellar` and `opt` directories aside, so any leftover Homebrew reference fails to load.
6. With an empty environment, so no `FLICK_MPV_LIBRARY` and no `DYLD_*`, and with `FLICK_AUDIO=null`, runs `flick --smoke-test` from the ad-hoc app and from the mounted DMG. With the bundled `ffmpeg` it then joins the test video's picture and sound into a new file, as yt-dlp joins YouTube's, and the bundled `ffprobe` must find one audio and one video stream in it. It also runs from the Developer ID app when one was built. `release.yml` starts the DMG's `ffmpeg` and `ffprobe` the same way.
7. Restores Homebrew and deletes the keychain, then uploads the DMG and license manifest as `flick-macos-adhoc`, and the signed DMG as `flick-macos-signed` when built.

| Secret | Contents |
| --- | --- |
| `MACOS_CERTIFICATE_P12` | Base64 of the exported Developer ID Application certificate and private key (`.p12`). |
| `MACOS_CERTIFICATE_PASSWORD` | Password of that `.p12`. |
| `MACOS_CODESIGN_IDENTITY` | For example `Developer ID Application: Your Name (TEAMID1234)`. |
| `MACOS_NOTARY_APPLE_ID`, `MACOS_NOTARY_TEAM_ID`, `MACOS_NOTARY_PASSWORD` | Apple ID, team, and app-specific password for notarization. |

Without secrets, including on pull requests from forks, only the ad-hoc path runs.

## Checking the script without a Mac

```sh
bash -n scripts/package-macos.sh
shellcheck scripts/package-macos.sh packaging/macos/test-package-script.sh
scripts/package-macos.sh --dry-run
bash packaging/macos/test-package-script.sh
```

`packaging/macos/test-package-script.sh` runs the real script against a fake Homebrew prefix whose "Mach-O" files are text, with stand-ins for `otool`, `install_name_tool`, `codesign`, `lipo`, `plutil`, `sips`, `iconutil`, `xattr`, `hdiutil`, `ditto`, and `brew`. Its fake `ffmpeg` and `ffprobe` start with shell lines that print a version, so the script can start them. It checks the script's own logic. It covers the closure walk, `@rpath` and `@loader_path` resolution, framework and weak dependencies, relinking, rpath removal, the bundled programs, the minimum macOS, license collection, signing order, the DMG step, `--verify`, `--force`, and failure handling. It says nothing about real Mach-O files, Apple's tools, signatures, or Gatekeeper.

## Files

- `scripts/package-macos.sh`: the packaging script.
- `packaging/macos/Flick.entitlements`, `packaging/macos/Flick-adhoc.entitlements`, `packaging/macos/Helper-adhoc.entitlements`: hardened-runtime entitlements, explained above.
- `packages/brand/flick-macos-icon.svg`: the app icon, a firefly whose body is a play button, drawn for Flick. `Flick-icon-1024.png` is rendered from it with `rsvg-convert -w 1024 -h 1024` (librsvg 2.62.1). Re-render after editing the SVG.
- `packaging/macos/test-package-script.sh`: the stand-in test described above.
- `scripts/install-macos.sh`: installs the latest release DMG without the quarantine prompt, described in [Distributing without a Developer ID](#distributing-without-a-developer-id).

## Intel Macs, Windows, and Linux

`package-macos.yml` and `release.yml` build the DMG on an Intel runner (`macos-15-intel`) as well, from Homebrew's `/usr/local`, with the same checks: no Homebrew paths left, and the DMG plays a generated video with Homebrew's libraries hidden. The release publishes `Flick-macOS-x86_64.dmg` beside `Flick-macOS-arm64.dmg`, and the install script picks by the Mac's hardware.

`scripts/package-windows.ps1` builds `flick.exe`, stages `libmpv-2.dll` from shinchiro's mpv-winbuild-cmake release `20261111` (pinned by SHA-256, one DLL with FFmpeg built in), the MSYS2 disc libraries (`scripts/fetch-windows-disc-libraries.ps1`), libbluray's Java classes (`scripts/build-libbluray-jar.ps1`, which builds them as the shell script does, with 7-Zip for the `.tar.xz`, beside `libbluray-4.dll`; `-BdjClasses` takes a folder of jars built elsewhere), and licenses and notices, then compiles `packaging/windows/flick.iss` with Inno Setup 6.3+ (`ISCC.exe`) into a per-user installer (`Flick-<version>-windows-x86_64-setup.exe`, published as `Flick-Windows-x86_64-setup.exe`). Flick finds the DLL beside itself. `packaging/windows/flick.ico` is installed alongside `flick.exe` for shortcuts, file icons, and Apps & Features because `flick.exe` has no embedded icon resource, and `packaging/windows/test-package-script.ps1` checks the packaging script, icon, Inno Setup compilation against a dummy staging tree, and workflows. The installer registers optional HKCU file and URL associations via `Capabilities` and intentionally does not overwrite `HKCU\Software\Classes\magnet` directly to avoid hijacking an existing BitTorrent client's handler, registering `magnet` via `Capabilities\URLAssociations` instead. Older portable Windows zip builds whose update notice looked for the legacy zip asset safely fall back to opening the GitHub release page. `.github/workflows/package-windows-linux.yml` (on pull requests and pushes to `main` that change the listed paths) installs Temurin 17 and silently installs the built installer before running `--probe-disc-libraries` (failing unless it reports `bdj_classes`), the desktop checks, silent uninstall, and HKCU association checks. The release Windows job in `.github/workflows/release.yml` installs Temurin 17, runs `scripts/package-windows.ps1` with `-SmokeVideo` (playing a generated test video headless with `--smoke-test` from the staged files before compiling the installer), and then runs only the silent install and `--probe-disc-libraries` check on the installed app (not installed-app playback, desktop, silent uninstall, or HKCU association checks) before publishing. `scripts/package-linux.sh` builds a tarball and a `.deb` that use the system's libmpv (`libmpv2`); the `.deb` depends on it and on the libraries the binary links, read with `ldd` and `dpkg -S`, and recommends `libbluray-bdj`, Debian's package of libbluray's Java classes. `package-windows-linux.yml` runs both on pull requests that change them, and each packed Flick plays a generated video headless with `--smoke-test`.

In `release.yml`, only the Apple-silicon DMG can hold back a release: the Intel, Windows, and Linux jobs may fail without stopping it, and the publish step attaches whichever were built.

