# Validation and platform support

Flick targets Windows, macOS, and Linux, with separate apps for iPhone, iPad, and Apple TV, and for Android. A CI configuration is not evidence of a passing native build, and a successful build is not evidence of working playback. Record actual results below as checks run.

The audit and implementation artifacts from 2026-10-25 (screenshots, measurements, harnesses, and review notes) were removed from the tree before the open-source release. Links below point to them on GitHub at commit `907e5ee`. Commands that use files under `docs/performance-audit-2026-10-25/` or `docs/performance-implementation-2026-10-25/` need a checkout of that commit.

## Evidence by revision

### PR #64 Windows installer review fixes (round 3), on 2026-12-29

Addressed all four CodeRabbit round-3 review findings on PR #64:
- Removed unconditional `Flags: uninsdeletekey` from `HKCU\Software\Classes\flick` in `[Registry]` of `packaging/windows/flick.iss` and added ownership-guarded `CurUninstallStepChanged(usUninstall)` cleanup via `FlickProtocolOwnedByThisInstall`, matching `RemoveFlickAssociations`; extended `packaging/windows/test-package-script.ps1` to verify `[Registry]` has no `uninsdeletekey`/`uninsdeletevalue` on `Software\Classes\flick*`, both `RemoveFlickAssociations` and `CurUninstallStepChanged` guard deletion with `FlickProtocolOwnedByThisInstall`, and `[Code]` contains exactly 2 guarded deletions.
- Preserved deferred `pending_queue` batches across both `open_playlist -> open_queue_item(0)` (applying immediately on synchronous stream opens and re-keying on async local opens, while dropping on parse/open errors) and transfer-delayed `open_prepared -> pending_open -> open_local` (including when `view == View::Player` triggers `Control::Library`) via `take_pending_queue_for_generation`, `rekey_pending_queue`, and `continue_pending_queue` in `apps/desktop/src/ui.rs` and `apps/desktop/src/playlist_ui.rs`.
- Added `Queue::queue_batch` in `apps/desktop/src/queue.rs` and updated `queue_open_requests` (`apps/desktop/src/ui.rs`) and `queue_launch_media` (`apps/desktop/src/player_extras.rs`) so explicit launch/Open With batch items insert immediately after `current` in argument order ahead of inferred show episodes or folder neighbors (and append unique entries on continuous playlists), deduplicating and keeping shuffle restoration order intact.
- Added `QUEUEABLE_SCHEMES`, `is_queueable_scheme`, and `is_queueable_url` in `apps/desktop/src/streams.rs` and unified `open_queue_item` (`apps/desktop/src/playlist_ui.rs`), `queueable_stream_url` and `queue_open_requests` (`apps/desktop/src/ui.rs`), and `queue_launch_media` (`apps/desktop/src/player_extras.rs`) on the shared policy (allowing remote stream schemes including `srt://` and `tcp://`, while rejecting local/capture/archive schemes such as `file://`, `dvd://`, `bd://`, `av://`, and `archive://`).

**Checks** (Windows 10.0.26100, local):
- Packaging checks (Windows PowerShell 5.1 & PowerShell 7):
  - `powershell -NoProfile -ExecutionPolicy Bypass -File packaging/windows/test-package-script.ps1` passed (exit 0): PowerShell AST syntax, ICO validation (7 images, 36,964 bytes), Inno Setup 6 dummy-staging compile (`Flick-0.0.0-windows-x86_64-setup.exe`, 2,147,479 bytes), workflow stale-zip check, `[Setup]`/`[InstallDelete]` manifest check (20 disc DLLs + `libmpv-2.dll`, 19 license dirs), and `[Registry]`/`[Code]` `flick:` protocol ownership guard check.
  - `pwsh -NoProfile -ExecutionPolicy Bypass -File packaging/windows/test-package-script.ps1` passed (exit 0; same checks under PowerShell 7).
- Rust lint & formatting checks:
  - `cargo fmt --all -- --check` passed (exit 0).
  - `cargo clippy --locked -p flick --all-targets -- -D warnings` passed (exit 0).
- Targeted Rust desktop unit tests (`cargo test --locked -p flick --bin flick ...`):
  - `cli::tests`: 3 passed, 0 failed, 0 ignored.
  - `flick_links`: 7 passed, 0 failed, 0 ignored.
  - `queue::tests`: 10 passed, 0 failed, 0 ignored.
  - `player_extras::tests`: 5 passed, 0 failed, 0 ignored.
  - `up_next`: 2 passed, 0 failed, 0 ignored.
  - `streams::tests`: 3 passed, 0 failed, 0 ignored.
  - `pending_queue`: 4 passed, 0 failed, 0 ignored.

**Not done locally:** full release desktop build (`cargo build --release`), live Windows install/upgrade/uninstall execution, and interactive GUI playback.
### PR #64 Windows installer review fixes (round 2), on 2026-12-29

Addressed all six CodeRabbit round-2 review findings on PR #64:
- Guarded `HKCU\Software\Classes\flick` deletion in `RemoveFlickAssociations` (`packaging/windows/flick.iss`) with `FlickProtocolOwnedByThisInstall`, verifying `HKCU\Software\Classes\flick\shell\open\command` resolves to `{app}\flick.exe` before deleting the key, and added static verification in `packaging/windows/test-package-script.ps1`.
- Kept initial playable stream URLs selected in a regular non-continuous queue (`Queue::select_url`/`Queue::replace_url`, `follow_stream_queue`, and `queue_launch_media` in `apps/desktop/src/queue.rs`, `apps/desktop/src/ui.rs`, and `apps/desktop/src/player_extras.rs`) so later launch items are reachable by `Queue::next()` and `--play-and-exit` does not quit early.
- Extended `up_next` (`UpNext::Queued` / `UpNext::File` in `apps/desktop/src/ui.rs`, `apps/desktop/src/player_ui.rs`, and `apps/desktop/src/library_files_ui.rs`) and EOF progression so queued `Location::Url` entries open via `open_queue_item` while preserving local episode fallback.
- Unified incoming open requests (`OPEN_REQUESTS` + `open_incoming_requests` in `apps/desktop/src/ui.rs`) to preserve argument order across `flick:` links, direct URLs, and local paths while dropping refused `flick:` links.
- Rendered both Windows card states in `apps/website/src/components/Download.astro` and toggled them live in `setWindowsRelease()` / `showRelease()` (`apps/website/src/scripts/github.ts`), keeping `flick-github-v4` `readCache()` validation and global `[hidden] { display: none !important; }`.
- Updated `docs/PACKAGING.md` to note that `.github/workflows/release.yml` runs `scripts/package-windows.ps1 -SmokeVideo` on staged files before compiling the installer, followed by only silent install and `--probe-disc-libraries` on the installed app.

**Checks** (Windows 10.0.26100, local):
- `powershell -NoProfile -ExecutionPolicy Bypass -File packaging/windows/test-package-script.ps1` passed: PowerShell AST syntax, ICO validation (7 images, 36,964 bytes), Inno Setup 6 dummy-staging compile (`Flick-0.0.0-windows-x86_64-setup.exe`, 2,147,439 bytes), workflow stale-zip check, `[Setup]`/`[InstallDelete]` manifest check, and `[Code]` `flick:` protocol ownership guard check.
- `pwsh -NoProfile -ExecutionPolicy Bypass -File packaging/windows/test-package-script.ps1` passed (same checks under PowerShell 7).
- `cargo fmt --all -- --check` passed.
- `cargo clippy --locked -p flick --all-targets -- -D warnings` passed.
- Targeted Rust unit tests passed: `cargo test --locked -p flick --bin flick cli::tests` (3 passed), `flick_links` (6 passed), `queue::tests` (7 passed), `player_extras::tests` (4 passed), `up_next` (2 passed).
- Node v26.15.0 verification script against `apps/website/src/components/Download.astro` and `apps/website/src/scripts/github.ts`: 6/6 cases passed (build-time missing -> live available with size and with `size: null`, build-time available -> live missing `others.windows` and `release: null`, `readCache()` rejection of stale `.zip` and lookalike URLs triggering live fetch, and acceptance of valid `Flick-Windows-x86_64-setup.exe` cached URL without fetching).

**Not done locally:** release desktop build (`cargo build --release`), live Windows install/upgrade/uninstall execution, full Astro website build (`apps/website/node_modules` is not installed locally), and interactive GUI playback.

### PR #64 Windows installer review fixes, on 2026-12-29

Addressed all five CodeRabbit review findings on PR #64:
- Limited `[InstallDelete]` in `packaging/windows/flick.iss` to explicit Flick-owned files (`libmpv-2.dll`, the 20 MSYS2 disc-library DLLs from `scripts/fetch-windows-disc-libraries.ps1`, `libbluray-j2se-*.jar`, `libbluray-awt-*.jar`, and the 19 per-package `licenses\<pkg>` subdirectories plus `dirifempty` on `{app}\licenses`), and added manifest enforcement to `packaging/windows/test-package-script.ps1`.
- Changed `ChangesAssociations` in `packaging/windows/flick.iss` to `yes` so Explorer refreshes when associations are removed on upgrade with `associatefiles` unchecked.
- Decoded `flick:` links through `stream_url` on both Windows CLI launch paths (`apps/desktop/src/ui.rs`, `apps/desktop/src/cli.rs`, `apps/desktop/src/player_extras.rs`, `apps/desktop/src/queue.rs`), dropping refused `flick:` links instead of falling through to local file open.
- Bumped the browser release cache key in `apps/website/src/scripts/github.ts` to `flick-github-v4` and rejected cached Windows download URLs that do not end with `/${OTHER_DOWNLOADS.windows}`.
- Clarified in `docs/PACKAGING.md` which Windows CI checks run in `.github/workflows/package-windows-linux.yml` versus `.github/workflows/release.yml`.

**Checks** (Windows 10.0.26100, local):
- `powershell -NoProfile -ExecutionPolicy Bypass -File packaging/windows/test-package-script.ps1` passed: PowerShell AST syntax, ICO validation (7 images, 36,964 bytes), Inno Setup 6 dummy-staging compile (`Flick-0.0.0-windows-x86_64-setup.exe`, 2,147,072 bytes), workflow stale-zip check, and `[Setup]`/`[InstallDelete]` manifest check (20 disc DLLs + `libmpv-2.dll`, 19 license dirs).
- `cargo fmt --all -- --check` passed.
- `cargo clippy --locked -p flick --all-targets -- -D warnings` passed.
- `cargo test --locked -p flick --bin flick`: 674 passed, 0 failed, 53 ignored (including new `cli::tests` and `ui::tests` / `queue::tests` / `player_extras::tests` cases for `flick:` launch decoding).
- Node v26.15.0 probe mocking `sessionStorage` against `readCache` in `apps/website/src/scripts/github.ts`: 9/9 cases passed (legacy `v3`, stale `.zip` in `v4`, non-string URL, lookalike filename, expired entry rejected; valid installer URL, release without Windows download, and null release accepted).

**Not done locally:** release desktop build (`cargo build --release`), live Windows install/upgrade/uninstall execution, and interactive GUI playback.

### Windows Inno Setup installer replacing portable zip, on 2026-12-29

Replaced the portable Windows `.zip` package with a per-user Inno Setup 6 GUI installer (`Flick-Windows-x86_64-setup.exe`) across `packaging/windows/`, `scripts/package-windows.ps1`, GitHub Actions workflows, in-app update metadata (`apps/desktop/src/updates.rs`), `apps/website`, `.changeset/windows-installer.md`, `README.md`, and `docs/PACKAGING.md`.

**Checks** (Windows 10.0.26100, local):
- `powershell -NoProfile -ExecutionPolicy Bypass -File packaging/windows/test-package-script.ps1` passed:
  - PowerShell AST syntax parsing of `scripts/package-windows.ps1` and `packaging/windows/test-package-script.ps1` passed with 0 errors.
  - ICO header and directory-table structural validation on `packaging/windows/flick.ico` passed (7 images, 36,964 bytes).
  - Local Inno Setup 6 (`ISCC.exe`) compiled `packaging/windows/flick.iss` against a temporary dummy staging directory, producing `Flick-0.0.0-windows-x86_64-setup.exe` (2,146,761 bytes).
  - Workflow stale-zip check on `.github/workflows/package-windows-linux.yml` and `.github/workflows/release.yml` passed.
- Direct PowerShell AST parse of `scripts/package-windows.ps1` passed (0 errors).
- `git grep -n 'Flick-Windows-x86_64\.zip' -- ':!docs/VALIDATION.md' ':!CHANGELOG.md'` returned no matches.

**Not done locally:** full Rust release build (`cargo build`), `cargo test`, interactive GUI playback, and live Windows install/uninstall/HKCU file-association execution (exercised by CI in `.github/workflows/package-windows-linux.yml`).

**Website rollout ordering:** `apps/website` matches GitHub release assets by exact name (`Flick-Windows-x86_64-setup.exe`), so deploy the website after the first GitHub release that publishes `Flick-Windows-x86_64-setup.exe`.

### High-contrast text fields in the macOS dark style, on 2026-12-22

A CodeRabbit review on PR #62 found a regression in the change below. In macOS dark mode with High contrast on, a text field's new fill was white at 5% over a card. On that fill, placeholders in the muted color had only 6.15:1 contrast, against the 7:1 they were raised to.

The fix: a new `field_look` gives each style's field height and fill. In macOS dark mode with High contrast on, it uses the earlier opaque `#181818`, which is darker than every page background. The translucent fill is unchanged elsewhere.

**Checks** (Mac mini, macOS 27.2):
- A new test, `mac_field_placeholders_keep_their_contrast`, checks every scheme, accent, and contrast setting of the macOS style. It failed without the fix (6.15:1 for each dark high-contrast case) and passes with it.
- `cargo fmt --all -- --check` passed.
- `cargo clippy --locked -p flick --features runtime-shaders --all-targets -- -D warnings` passed.
- `cargo test --locked -p flick --features runtime-shaders`: 679 passed, 67 ignored.

Not done: no running app or screenshots for this change.

Found but not fixed here, because these styles are unchanged in this PR and fail the same way on `main`. When the test checks every style, placeholders fall short in:
- GNOME: 3.90:1 light and 3.93:1 dark (target 4.5:1), and 5.98:1 and 5.19:1 with High contrast (target 7:1).
- Windows dark with High contrast: 6.19:1.
- Linear dark with High contrast: 6.27:1.

### Raycast's type, shapes, and details in the macOS style, on 2026-12-21

The user then asked for the rest of Raycast's stylistic choices that would improve the macOS style. The source was the same Raycast 2.18.1 bundle, mounted read-only and never run. These parts of it were read:
- the main window's stylesheet tokens: type sizes, weights, radii, spacing, panel shadow, and focus ring
- its components: list, grid, buttons, dropdowns, inputs, switch, checkbox, keyboard keys, tooltip, navigation bar, and badges
- the JavaScript that maps its type variants to sizes and its radius levels to pixels

What changed. These apply to the macOS style in both modes; the dark colors are from the entry below.
- **Type:** Inter (Raycast's `InterVariable`) replaces the system font. The toolbar title is 16 px at 600. Section headings are 11 px at 500 in the muted color. Grid titles are regular weight, and grid details are 13 px.
- **Shapes:**
  - Controls have 8 px corners and cards 12 px (Raycast's macOS radius levels 2 and 3).
  - Buttons are 32 px, sidebar rows 28 px, and form rows 44 px tall with 16 px insets.
  - Checkboxes are 14 px.
  - Menus have 12 px corners with 32 px rows inset 4 px. List rows have 10 px corners.
  - Resolution badges and kept-copy badges are pills.
- **Panels:** menus, dialogs, and tooltips get Raycast's `--shadow-panel`: a ring at 20% of the text color (`Theme::panel_edge`) and its five-layer shadow (`chrome_ui::panel_shadow`).
- **Shortcut hints:** `kbd` draws one 20 px box per key, with 6 px corners, a ring at 20% of the text color, and 11 px medium text. `shortcut_keys` splits `⌘K` and `Ctrl+Shift+K` into keys.
- **States:**
  - Rows hover at 5% of the text color, half the current row's 10% (`Theme::row_hover`).
  - The focus ring is 30% of the text color, raised to 3:1.
  - Hovering a grid tile draws Raycast's 2 px ring at 40% of the text color, with a 1 px ring of the page color inside it, in place of the dimmed overlay and play circle.
- **Chrome:** a hairline under the toolbar, and the sidebar's hairline now in light mode too.
- **High contrast:** keeps the raised border for panels and rows (`panel_edge` and `row_hover` fall back to `border` and `selection`).

Not taken:
- Raycast's neutral checkbox: its 20% ring falls short of WCAG's 3:1 for control boundaries.
- Its 32 px search field: macOS 27's 38 pt toolbar capsules sit beside the field.
- JetBrains Mono: not bundled.

**Checks** (Mac mini, macOS 27.2), on the final tree without the driver:
- `cargo fmt --all -- --check` passed.
- `cargo clippy --locked -p flick --features runtime-shaders --all-targets -- -D warnings` passed.
- `cargo test --locked -p flick --features runtime-shaders`: 678 passed, 67 ignored. New tests: `mac_style_follows_raycast` (Inter, a neutral focus ring at 3:1 on every background, row hover, panel edge, high-contrast fallbacks) and `shortcut_hints_split_into_keys`. `platform_specs_are_unchanged` now pins Raycast's sizes and corners.

**The running app:** a `runtime-shaders` debug build with the temporary screenshot driver in `ui.rs` (removed; `ui.rs` matches its copy from before the driver, and `git diff` has none of it). Throwaway profiles, Homebrew libmpv, and four generated 4-second videos. The screen was locked, so the window was inactive.
- **Captures:** 1100×720, macOS style, dark and light: Home, All Videos, a card's menu, Settings → General, and Downloads.
- **Light "before":** the original commit `50c2f0e`, built in a temporary worktree with the same driver (now removed). The dark "before" is the previous entry's "after".
- **The grid ring:** seen only in a throwaway build that forced it visible. That build was reverted, and `git diff` has no `TEMPORARY` line. Hover can't be driven on a locked screen.
- **Driver stand-ins:** `show_page` for sidebar clicks, and `open_card_menu` for a right-click.
- **Sampled pixels:** the toolbar hairline is `#2f2f2f` in dark mode and `#e5e5e5` in light mode. The sidebar's edge is `#393939` and `#dadada`.

Not done: no real clicks, hovers, or keyboard focus, so the focus ring and row hover weren't seen. No playback, and the active-window glass sidebar wasn't seen.

### A darker macOS dark mode, like Raycast, on 2026-12-21

The user asked for the macOS style to be darker and more like Raycast.

**Source:** the stylesheets and theme list bundled in Raycast 2.18.1 (`Raycast_2.18.1.0_cb8091f1e1_arm64.dmg`, mounted read-only and never run). Its built-in "Raycast Dark" theme is a `#000000` background with a `#FFFFFF` foreground. The CSS derives the rest from those two:
- the window: 40% of the background over the window material (`--color-window-bg`), on a `#262626` opaque base
- the sidebar: 30% black over system glass, a hairline at its edge, and white 5% while the window is inactive
- white at fixed opacities: cards 5%, buttons 10%, list selection 10%, separators 10%, switches when off 20%, input fields 5%, secondary text 60%

What changed (dark mode of the macOS style only; light mode and other styles are unchanged):
- **`theme.rs`:** page and toolbar `#171717`, opaque sidebar `#232323`, menus `#1e1e1e`. Surface, control, selection, and border are white 5%, 10%, 10%, and 10%. Control hover is 15%, inset is 20%, text is `#ffffff`, and muted is `#a2a2a2`. The accent stays `#0a84ff`, because Raycast's accent also follows the system's. `SidebarMaterial` has a new `dim` field: 0.3 black over the measured AppKit material in dark mode, 0 in light mode.
- **`chrome_ui.rs`:** in dark mode, toolbar glass and menu edges are a `#232323` fill with a white 10% edge. Text fields are white 5%.
- **`library_ui.rs`:** in dark mode, a 1 px `border` hairline ends the macOS sidebar.

**Checks** (Mac mini, macOS 27.2):
- `cargo fmt --all -- --check` passed.
- `cargo clippy --locked -p flick --features runtime-shaders --all-targets -- -D warnings` passed, on the final tree without the driver.
- `cargo test --locked -p flick --features runtime-shaders`: 676 passed, 67 ignored, on the final tree. That includes `palettes_meet_wcag_aa`, which covers every accent and high contrast, and the glass sidebar contrast sweep over 256 desktop grays. Two tests had pinned the old values (`0x282828` and the undimmed material), and they were updated.

**The running app:** a `runtime-shaders` debug build with the temporary screenshot driver in `ui.rs` (removed; `git diff` has none of it). Throwaway profile, Homebrew libmpv, four generated 4-second test videos, and the screen was locked, so the window was inactive and the sidebar drew its opaque fill. Captures are 1100×720 in macOS dark, before and after: Home, All Videos, a card's menu, Settings → General, and Downloads. `show_page` stood in for sidebar clicks, and `open_card_menu` stood in for a right-click. Pixels sampled from the captures:

| | Before | After |
|---|---|---|
| Page | `#232323` | `#171717` |
| Toolbar | `#2b2b2b` | `#171717` |
| Sidebar (inactive) | `#282828` | `#232323` |
| Settings card | `#2b2b2b` | `#232323` |
| Search field | `#313131` | `#232323` |
| Menu | `#2c2c2c` | `#1e1e1e` |
| Sidebar edge | none | `#393939` hairline |

Not done: no real clicks or hovers, the active-window glass sidebar wasn't captured (the screen was locked), light mode wasn't recaptured (it didn't change), and there was no playback.

### Settings in categories, with search and dropdowns, on 2026-12-20

The user asked for the design council's mockup to be built: Settings split into categories in the sidebar, settings search in the toolbar, a searchable language dropdown instead of 87 buttons, dropdowns for long choices, folded-away options, a subtitle preview, and subtitle search languages as chips.

What changed:
- **Settings mode** (`settings_nav.rs`): on Settings, Keyboard Shortcuts, and Messages, the sidebar lists **Library** (back to the last library page) and nine categories. The library sidebar no longer has Keyboard Shortcuts at its foot. In Settings the toolbar's field searches every setting by name or description, plus the player's shortcuts. Its results are grouped by category, and choosing one opens that category and unfolds its part. The heading reads Search while results show.
- **Dropdowns** (`select_ui.rs`): one dropdown at a time, under its button, inside the window. The language lists search by the language's own name, its English name (a new column in `i18n.rs`), or its tag. Arrow keys, Return, and Escape work, focus goes back to the button, and a press outside only closes the list. Output channels, Player controls, Outline, and the overlay corners use dropdowns.
- **Categories** (`settings_ui.rs`): the company styles are under **More styles**. Exact seeking, the macOS engine, scaling, and keys from any app are under **More playback options**. Restyle and text encoding are under **Older and styled subtitle files**. The Equalizer row and the repeated paired-downloads heading are gone. The keep-awake and pairing rows and Text position show only while their feature is on or has text. The paired-download folders did too, until that was reverted later the same day (below). Subtitles has a live preview. The player's shortcuts are grouped under five headings.
- **Strings:** 8 new ones in all 85 catalogs. 6 strings no longer used were removed.
- **Pages open at their top:** `set_page` resets `page_scroll` when the page changes.

**Why rows were cut off:** I put the 87-button language wall back in a temporary build, with the window 520 px tall. The page's scroll range came out about 95 px short, so the end of the page was cut off and couldn't be reached. The wall's wrapped height was measured short. With the wall gone, every category scrolls to its end at 1200×860, and so does Appearance at 760×500, whose style tiles wrap.

**Checks** (Mac mini, macOS 27.2):
- `cargo fmt --all -- --check` passed.
- `cargo clippy --locked -p flick --features runtime-shaders --all-targets -- -D warnings` passed.
- The same clippy run passed for `x86_64-unknown-linux-gnu` and `x86_64-pc-windows-msvc`, with stand-in C tools, so it type-checks only.
- `cargo test --locked -p flick --features runtime-shaders`: 672 passed, 67 ignored. That includes 7 new tests: language search, the language list's order, subtitle language codes, and the settings search's matches, order, and folds. The catalog check passed with the new strings.

**The running app:** a `runtime-shaders` debug build with a temporary, uncommitted driver in `ui.rs` and `library_ui.rs` (removed; `git diff` has none of it). Throwaway profile, Homebrew libmpv 0.42.0, screen locked.
- **Windows and styles:** 1200×860 and 760×500, in macOS dark and light, Windows light and dark, GNOME, Cloudflare, Vercel, Linear, and PostHog.
- **Real input, synthesized as AppKit events and handled by Flick's own code:**
  - Keys: Return, Escape, the arrow keys, Space, and typed text, into the language list, the subtitle language list, Output channels, Player controls, and the settings search.
  - Mouse: clicks on the Language button, on a row of its list (Aragonés, saved as `an`), outside the list (on Light, which stayed off), on Output channels and its Mono row (saved as `mono`), and on **Library**.
- **Stand-ins:**
  - `show_settings_section`, which the sidebar rows call, chose categories.
  - Inserting into `settings_folds` opened folds; clicking the fold's heading does the same.
  - Focusing a control's handle stood in for pressing Tab to reach it.
  - `focus_search`, which ⌘F calls, focused the search field.
  - Setting the page's scroll offset scrolled.
- **Seen:**
  - Every category.
  - The language list filtered by "ja", "port", "deu", and "日本", with the current choice checked and scrolled into view. The restart note appears only after a change.
  - Return in the search field chooses and doesn't reopen the list (an earlier build reopened it on the key-up).
  - The list sits under its button at 760×500.
  - Search results for "sub", "exact", and "limit". Return opened Playback with More playback options unfolded.
  - Chips after adding Português (Brasil).
  - The paired-download folders appear once that switch is on. (Reverted later the same day, so the scope can be set before the switch is on; see below.)
  - No company style shows the old Settings description.
- **Not done:**
  - No person clicked. Motion is seen only as stills.
  - Linux and Windows were linted, not run.
  - No screen reader was used.

**After the council's first code review** (GPT Sol, 6/10), on the same day:
- **Subtitle languages come from OpenSubtitles' own list.** The picker had saved codes OpenSubtitles doesn't search by, such as `ast` for Asturian, `nb` for Norwegian, and `az` for Azerbaijani, for 14 of Flick's languages. It also had no way to add languages Flick isn't translated into, such as Cantonese (`zh-ca`). It now lists the 105 languages from OpenSubtitles' `/infos/languages`, fetched on 2026-12-20, as `flick_fetch::subtitles::LANGUAGES`. Each is shown in its own name when Flick is translated into it, otherwise in English. Codes saved earlier stay as they are, and one OpenSubtitles doesn't list shows as the code.
- **Tab in an open dropdown** moves through its rows like Down, and Shift-Tab like Up, so focus stays in the list on a row scrolled into view.
- **Search on the Messages page** shows its results. Before, the field searched but Messages stayed on screen, and Return opened a setting.
- **A shortcut waiting for its new keys** stops waiting when its page changes or the search replaces it.
- **The settings search** finds **Share my library on Tailscale** by its name. It skips **Keep this Mac awake while sharing** while sharing is off and the row is hidden.
- **The field's hint in Settings** is ⌘F (Ctrl+F elsewhere), its own shortcut, not the command center's ⌘K. Clicking it focuses the field.
- **Library** at the top of the sidebar is a button to assistive technology, not an unselected tab.
- **The Sharing category is "Sharing & Remote"**, a new string in all 85 catalogs. "Sharing" stays the transfer status it was, which German, French, Italian, Japanese, and others translate as "sharing in progress".
- **Found while capturing:** the first time a dropdown opened, its list was sized before its button had been measured, and it covered the button. Its current choice wasn't scrolled into view either, because GPUI scrolls by where the list was last drawn. Each dropdown's button now records where it was drawn, and the list scrolls to the current choice again once it has been laid out.

Checks:
- `cargo fmt --all -- --check` passed.
- `cargo clippy --locked -p flick -p flick-fetch --features flick/runtime-shaders --all-targets -- -D warnings` passed.
- `cargo test --locked -p flick -p flick-fetch --features flick/runtime-shaders`: flick 675 passed, 67 ignored; flick-fetch 60 passed, 1 ignored. That includes 5 new tests: language codes are ones OpenSubtitles lists, saved codes' names, the subtitle list's search, settings search that skips hidden rows, and that every listed code is valid and listed once.
- The running app, with the same temporary driver and throwaway profile as above, macOS dark, 1200×860:
  - The first opening of Add showed the list under its button. Typing "canton" found Chinese (Cantonese). Typing "ast" and pressing Return added Asturianu, and the profile saved `en, at`.
  - With Vietnamese as the interface language, the Language list opened on Tiếng Việt, checked, one frame after it was drawn. Tab three times from the search field focused the third row, Shqip, and the list stayed open.
  - Change on Seek back showed "Press a key…". Clicking Audio, then pressing Q, saved no shortcut (`"shortcuts": {}`), and Seek back still showed ←.
  - Search on Messages for "exact" showed one result under the heading Search, and Return opened Playback with More playback options unfolded.
  - The hint read ⌘F. Clicking it focused the field. "tailscale" found Share my library on Tailscale. "awake" found nothing, with sharing off.
- Not done: Linux and Windows weren't linted or run for this round; CI covers both. No screen reader was used to hear the button role.

**After CodeRabbit's review of the PR**, on the same day. Its findings on Messages search, subtitle codes, the subtitle list, and the keep-awake result were already fixed above. The rest:
- **A search result scrolls to its row.** Settings rows record where they're laid out when they're the one a result opened, and the page scrolls so that row is a quarter of the way down, or as far as the page goes. Shortcuts' rows are found the same way. Before, a result opened its category at the top.
- **The Return that chose from a dropdown's list** is ignored on key-up however long it's held. Before, the guard lasted one second, so a longer press reopened the list.
- **A new query** starts its results at the top.
- **The search finds** the paired-download **Downloads folder** and **Folders others may seed from** while that switch is on.
- **Bengali:** "No matching languages" and "No matching settings" were reworded as suggested.

Checks:
- fmt, clippy, and tests as above passed again: flick 675 passed, 67 ignored; flick-fetch 60 passed, 1 ignored. The hidden-row test now also checks the downloads folder.
- The running app, same setup:
  - "pitch", then Return, opened Keyboard Shortcuts with Pitch down a semitone near the top. "scaling", then Return, opened Playback with More playback options unfolded and scrolled to its end, where High-quality scaling is. Both scrolled one frame after the page was drawn.
  - Return on Language, "deu", then Return chose Deutsch and left the list closed, with the restart note. Return again opened the list on Deutsch, checked. The driver releases a key at once, so holding Return wasn't tried.
  - "s" listed many results; scrolled down 500 px, then typing "e" showed "se"'s results from the top.

**After the rest of the council's first round** (Claude Opus 7/10, Gemini 7/10), on the same day. Most of their findings were fixed above. The rest:
- **The player's Open Settings**, shown when there's no OpenSubtitles key, opens Subtitles, where the key is. Before, it opened the last category.
- **A settings search ends when Settings is left** by any route. Before, returning with ⌘, showed the old results.
- **⌘F closes an open dropdown**, and no dropdown draws over search results.
- **The search finds** More styles, by that name or a company's, plus the screenshots Folder and Keys like. "Company Design Systems" is no longer a heading, so its string was removed from all 85 catalogs.
- **Each dropdown's list and search field** are named after the dropdown, such as "Subtitle languages". Before, the list had no name and the field was always "Language".
- **In a right-to-left window**, a dropdown hangs from its button's left edge. The player's title-bar panels use the same placement.
- **The language lists are 380 px wide**, enough for Español (Latinoamérica) beside Spanish (Latin America). At 300 px, Português (Portugal) was cut off. GPUI's ellipsis didn't apply in either place it was tried.
- **Docs:** REMOTE.md and USER_GUIDE.md give the path Settings → Sharing & Remote → Remote Libraries. The server's messages still say "Settings → Remote Libraries", because other Flicks and the tests match them word for word. The pairing hints in the app say the same, because they describe the other machine's Flick, which may be an older version. On this one, search finds Remote Libraries.

Checks:
- fmt, clippy, and tests as above passed again: flick 675 passed, 67 ignored; flick-fetch 60 passed, 1 ignored. The fold test also checks "more styles" and "vercel".
- The running app, same setup:
  - "espa" in the Language list showed Español (Latinoamérica) and Spanish (Latin America) side by side.
  - In Arabic, the Language list opened under its button, from the button's left edge.
  - With Add open on Subtitles, `focus_search`, which ⌘F calls, closed it. Typing "outline" showed the result with no list over it. Opening Home, then Settings, showed Subtitles with an empty search field.
- Not done: the player's Open Settings button wasn't pressed, because that needs a subtitle search without a key in the player. No screen reader heard the new names.

**After the council's second round** (Claude Opus 8/10, GPT Sol 7/10, Gemini 8/10) and CodeRabbit's review of `90034df`, on the same day:
- **A Settings dropdown left open on the way to the player** is closed and counts as closed, and focus goes back to the window. Before, after Media Info was chosen from the menu bar, the first Escape closed the hidden list instead of Media Info. Escape never reached Flick, because the focused row was no longer drawn and GPUI sends such keys to the window's root, above Flick's handler. A shortcut capture also ends on the way to the player.
- **Search results:**
  - **Rows sharing a title:** when two rows share a title, the first one laid out is scrolled to.
  - **Results that aren't rows:** a result that isn't a row, such as a style tile, is forgotten after one layout. Before, it stayed set until the page changed.
  - **Headings and folds:** section headings and fold headers can be scrolled to as well, such as Remote Libraries and More styles.
  - **Search text:** the search is also cleared on returning to Settings, however Settings was left.
  - **Rows that appear later:** the search finds Allow browsers while sharing, Text position once there's overlay text, and Logo position and Logo opacity once there's a logo.
  - **The player's Open Settings button** opens Subtitles scrolled to the OpenSubtitles API key.
- **Dropdowns:**
  - **Scrolling:** a list scrolls to its current choice only after its first layout. Before, an earlier scroll worked from an empty or stale position and could put a choice near the top, such as Afrikaans, at the top edge, with System scrolled out of view. A new filter cancels a pending scroll.
  - **The Return guard** is tied to the dropdown it chose from and to Enter. It clears when the window loses focus, so a release that went to another app can't swallow a later Return or Space.
  - **⌘Tab and Ctrl-Tab** pass through an open list.
  - **The subtitle list** also finds a language by Flick's English name, so "brazil" finds Português (Brasil). OpenSubtitles calls it "Portuguese (BR)".
- **"Sharing & Remote"** was shortened in 56 catalogs. The first translations said "remote access" and were clipped in the sidebar in most languages. The new ones say "Sharing & remote", for example "Partage et à distance", "Compartir y remoto", and "Chia sẻ & từ xa". Round 3 changed several again, below. 23 catalogs are still over 22 characters, kept for accuracy where no shorter wording was certain, such as Greek, Russian, and Ukrainian.
- **Download limit and Upload limit** were translated identically in Arabic, Azerbaijani, and French, so the two rows couldn't be told apart. They now differ. These strings predate this PR.

Checks:
- fmt, clippy, and tests as above passed again: flick 675 passed, 67 ignored; flick-fetch 60 passed, 1 ignored. The existing tests now also check Allow browsers, Text position, and Logo position against settings, and "brazil" and "latin america" in the subtitle list.
- The running app, same setup, with the driver also opening a video and choosing Media Info as the menu bar does:
  - **Media Info after a dropdown:** with Output channels open, Media Info opened, and one Escape closed it. Back in Settings, no list was open. Before this fix, the same steps left Media Info open after Escape. Without a dropdown first, Escape closed Media Info both before and after.
  - **First opening of the Language list:** with Afrikaans as the language, it showed System and the checked Afrikaans at the top. With Vietnamese, it scrolled to Tiếng Việt, checked.
  - **Short window:** at 760×500, "vercel", then Return, opened Appearance at More styles, unfolded. "opensubtitles", then Return, opened Subtitles at the API key.
  - **Subtitle list:** "brazil" found Português (Brasil).
  - **Sidebar:** in Vietnamese it reads "Chia sẻ & từ xa", and in Afrikaans "Deel & afstandtoegang", both whole.
- Not done: the window losing focus while Return is held wasn't tried.

**After the council's third round** (GPT Sol 8/10), on the same day. Any route from the library to the player now moves focus to the window, not only when a dropdown was open. With focus in Search settings, Media Info from the menu bar had left focus on the field, which was no longer drawn, so Escape was lost again. These routes are playback, the menu panels, Find Subtitles, the palette's Player action, and the picture-in-picture restore. They also clear a settings search, so the player's Back button doesn't bring back old results.
- Checks: fmt, clippy, and tests as above passed again: flick 675 passed, 67 ignored; flick-fetch 60 passed, 1 ignored.
- The running app, same setup, with a video loaded: "exact" in Search settings, then Media Info, then one Escape closed Media Info. Back then showed Audio with an empty search field.

Claude Opus's third round (8.5/10) found the same focus problem, plus four smaller ones:
- **Translations:** 35 catalogs' "Sharing & Remote" read as "Sharing and remotely", so they now say "remote sharing". Examples: "Partage à distance", "Uso compartido remoto", "Condivisione remota", "Chia sẻ từ xa".
- **`show_page`** moves focus to the window when it closes an open dropdown.
- **The player's Open Settings** looks up the API key row in the search index (`setting_titled`), so the two can't drift apart.
- **A new test** checks that the index has that row in Subtitles.
- Checks: fmt and clippy passed; tests: flick 676 passed, 67 ignored; flick-fetch 60 passed, 1 ignored.
- Not done: the player's Open Settings button itself was never pressed, in any round. It needs a subtitle search in the player with no OpenSubtitles key. The API key row was reached only through the settings search, which uses the same `open_setting`. The new sidebar labels were not captured.

GPT Sol's fourth round (9/10, no blockers) measured four of the new labels against the sidebar's 144 pt with macOS's system font. "Compartilhamento remoto" (pt-BR) was too wide. "Uso compartido remoto" (es and es-419) and "Perkongsian Jarak Jauh" (ms) were too wide in the selected row's semibold.
- **The new labels:**
  - pt-BR "Compartilhamento" and es "Compartir", the names macOS gives its Sharing settings.
  - ms "Perkongsian Jauh".
  - Each still differs from that catalog's "Sharing" transfer status.
- **Clearing a search** also scrolls the page back to its top. Before, Back from the player could land partway down the category the results had scrolled.
- Checks: fmt and clippy passed; tests: flick 676 passed, 67 ignored; flick-fetch 60 passed, 1 ignored.
- The running app, same setup:
  - Brazilian Portuguese and Spanish showed "Compartilhamento" and "Compartir" whole, selected and in semibold.
  - With a video loaded, I searched "s" and scrolled the results 500 px, then opened Media Info and pressed Escape. Back showed Audio from its top with an empty search field.

CodeRabbit then found two more places where focus could be left on something no longer drawn:
- **A search result chosen from the keyboard** had focus when the results went away. `open_setting` now moves focus to the window, unless focus is in the search field, which stays.
- **Picture-in-picture restored from the main window's own menu.** In that case `close_pip` runs while GPUI is updating the main window, so focusing and activating it there failed silently. Both now happen in its deferred cleanup.

Checks:
- fmt and clippy passed; tests: flick 676 passed, 67 ignored; flick-fetch 60 passed, 1 ignored.
- The running app: "exact" in Search settings, Tab twice to the Exact seeking result, Return. Playback opened at Exact seeking, and the next Tab reached Flick's handler, which focused Library.
- Not done: restoring picture-in-picture from the main window's menu wasn't tried.

**Paired downloads' folders show again while the switch is off,** after CodeRabbit's architecture review. Earlier in this PR, Downloads folder and Folders others may seed from were hidden until "Let paired Flicks download" was turned on. That meant an owner couldn't set what paired Flicks may reach before letting them in. With sharing running, the switch handed the saved scope to the server at once. As at `df80a34`, the folders and their footnote show either way, and the search finds them either way.
- Checks: fmt and clippy passed; tests: flick 676 passed, 67 ignored; flick-fetch 60 passed, 1 ignored.
- The running app: Sharing & Remote on a fresh profile, with the switch off, showed both folder rows and the footnote.

### Settings and app captures for a design review on 2026-12-20

The user asked for a design council on the app's UX, especially how much Settings shows at once. No code changed. These captures were the council's input.

- **Build:** `cargo build --locked --features runtime-shaders --bin flick` (debug) of `df80a34`, with a temporary, uncommitted screenshot driver in `ui.rs` and `library_ui.rs`. The driver was removed afterwards (`git diff` is empty).
- **Run:** Mac mini, macOS 27.2, screen locked. Throwaway profile in `/tmp`, macOS style, dark scheme, two library videos from `~/Movies/flick-test`, Homebrew's libmpv 0.42.0, `FLICK_AUDIO=null`. Windows of 1200×860 and 760×500.
- **Driver stand-ins for clicks:** `show_page` for the sidebar items, `page_scroll.set_offset` for scrolling, `open` with `Origin::Pointer` for opening a video, and `property("pause", "yes")` for pausing.
- **Seen:**
  - Settings is one page about 4,800 px tall (scroll range 3,936 px at 1200×860). The language picker's 87 buttons (System plus 86 languages) fill the first screen at 760×500.
  - The last row of the Playback group ("Player controls") and of the Subtitles group ("Subtitle languages") is clipped: the description is hidden and the control is cut in half.
  - After Settings was scrolled, `show_page` opened Keyboard Shortcuts at the bottom, because nothing resets `page_scroll` on a page change.
- **Not done:** no real clicks or typing. The captures show stills only, not motion or how the pages feel in use. Only the macOS style was captured.

### Watching the library at flick.mohtasham.dev/watch on 2026-12-10

Requested by the user after the entry below: a good-looking player, and "I should be able to just open a page at the domain like flick.mohtasham.dev/watch and see my library, maybe the same UI as the app". They left the sign-in method open, so the page pairs with the six-digit code another Flick uses.

What changed:
- **The library server** (`crates/flick-remote`): with `--web` (or **Allow browsers** in the app) it also speaks HTTPS on its one port, sorted by each connection's first byte (`tls.rs`), with the machine's certificate from `tailscale cert`, renewed daily. It answers CORS for `https://flick.mohtasham.dev` and each `--web-origin` only (`web.rs`). `POST /v1/watch` issues a 12-hour ticket that stands in for the token as a path prefix (`/v1/w/<ticket>/media/<id>`, and `poster/`, `hls/`, `subtitles/`), read-only, an HMAC-SHA256 of its expiry keyed with the token. The listing now names `video_codec` and each audio track's `codec`; `hello` says where browsers reach it (`web`). `flick-serve` prints `web` and `watch` (or `web_problem`) at startup and in `status`.
- **The desktop app**: **Allow browsers** under **Share my library on Tailscale**, off by default, restarts the in-app server with HTTPS and CORS and shows **Copy Link** once HTTPS is up. Three new strings, in all 85 catalogs.
- **The page** (`apps/website/src/pages/watch.astro`, `src/scripts/watch/`): pairs with a code, lists Continue Watching, Shows, and Films like the app (its macOS theme colors from `theme.rs`), searches, opens shows by season, plays the original when `canPlayType` allows and a transcode tier otherwise (or when the original fails), resumes, saves progress, offers qualities, audio tracks in a transcode, and SubRip/WebVTT and text subtitles. Its own Content-Security-Policy in `vercel.json` allows fetching, images, and media from `https://*.ts.net` and still nothing inline. hls.js 1.7.4 comes from npm (same integrity hash as the vendored copy).
- **One player for both pages** (`packages/player`): the desktop player's look (centered title, one floating bar, timeline with buffered range and hover time), keyboard shortcuts, double taps on phones, menus, picture in picture, AirPlay in Safari, full screen, the lock screen's controls. The stream page from the entry below now uses it too, with `style-src 'self'`; the website keeps a copy that `npm run check-player` and `cargo test -p flick-cast` compare.

**Backend and unit checks** (Mac mini, macOS 27.2):
- `cargo fmt --all -- --check` passed. `cargo clippy --locked -p flick-remote -p flick-serve -p flick-cast --all-targets -- -D warnings` and `cargo clippy --locked -p flick --features runtime-shaders --all-targets -- -D warnings` passed after touching each crate.
- `cargo test --locked -p flick-remote`: 67 unit tests (new: HMAC-SHA256 against RFC 4231 cases 2 and 6, tickets that expire and die with a new token, a forged expiry, tickets reading only media, posters, HLS, and subtitles, origin checks, and the Tailscale status parsing) and 18 integration tests passed.
- `cargo test --locked -p flick-serve`: 8, 23, 7, and the new 4 in `remote_web.rs` passed. They use a test CA and a `localhost` certificate in `tests/fixtures/tls` and check that one port answers plain HTTP to Flick and HTTPS to browsers with the same ids and byte ranges; that a connection stalled before its handshake doesn't hold up the next one; that only the allowed origin gets CORS, errors included, and the Private Network Access preflight; that a ticket plays ranges and HEAD without the token but reaches no listing, progress, transfers, hash, or write; that a changed ticket is refused; and that a server whose certificate can't load still serves Flick and says why.
- `cargo test --locked -p flick-cast`: 17 unit tests (new: the website's copy of the player matches) and 10 integration tests (new: the page's player script and styles are served) passed.
- `cargo test --locked -p flick --features runtime-shaders`: 665 passed, 67 ignored, including the catalog check with the three new strings.
- Website: `npm run build` passed; `tsc --noEmit` (TypeScript 5.9.3, run through `npx`, not added to the project) passed; `npm run check-player` and `check-brand` passed.

**Real Tailscale HTTPS:** `tailscale cert` issued `mohtashams-mac-mini.taildcfc7a.ts.net` (Let's Encrypt YE2, until 2027-02-02; the tailnet already had HTTPS on for `tailscale serve`). A separate test `flick-serve --web --port 47120 --state-dir /tmp/…` on the Tailscale address, serving generated copies of *Tears of Steel* (Blender Foundation, CC BY 3.0: 12:14 H.264/AAC MP4, the same film as MKV with DTS sound, and three 4-minute clips named as S01E01–03), printed `web` and `watch`. From the MacBook Pro over Tailscale, `curl` fetched `hello` over HTTPS with the certificate verified, got a 204 preflight with `access-control-allow-origin: https://flick.mohtasham.dev`, and plain HTTP still answered on the same port. The Mac mini's own `flick-serve` agent on 47117 was left alone.

**Browser checks** (headless engines via Playwright 1.65.2: Chromium 159.0.8154.6, Firefox 159.0, WebKit 27.2; 1280×800, and WebKit as an iPhone 15 at 390×844). The built site was served on the tailnet at `https://mohtashams-mac-mini.taildcfc7a.ts.net:8790` with the Tailscale certificate and `vercel.json`'s headers applied, so the real Content-Security-Policy was enforced; earlier runs used `astro preview` on `localhost:4321`. In every engine:
- Opening `/watch#server=…:47120` filled in the computer, a fresh code paired, and the library showed Continue Watching, Shows, and Films.
- The MP4 played the original file over HTTPS through a ticket, resuming at 3:22 from an earlier run. A seek to 200 s played on in 0.8–1.3 s. Back in the library after a reload, Continue Watching showed "8:51 left".
- The DTS MKV went straight to the 720p tier (the listing said `dts`), through hls.js in Chromium and Firefox and Safari's own HLS in WebKit. A seek to 500 s played on in 0.8–1.3 s. The quality menu offered 1080p High, 1080p, 720p (checked), and 480p, and no Original.
- The show opened with episodes 1–3. The phone layout put the sections in a segmented control and the server name beside the logo.
- WebKit's console showed "Refused to apply a stylesheet" lines, one per screenshot: Playwright's screenshot injects a style to hide the caret, which the page's policy blocks. A page with the player's kinds of elements added by hand (a range input, SVG text, CSS variables set from script, a search field, a `<track>`, a playing `<video>`) showed none.

**Stream on this network on the new player, through the real app** (the temporary `ui.rs` driver from the entry below again, Homebrew libmpv, removed afterwards): the MP4 and the DTS MKV links played in all three engines, the MKV as "Converted for this browser" (hls.js, or native in WebKit), and seeks to 300 s played on. WebKit refused autoplay with sound and showed the big play button, which played it. Stopping the stream under an open Chromium page, then seeking ahead, showed "Flick stopped streaming this video…"; the whole check (open, play, stop, seek, message) took 34 s while Chromium gave up on its own, and 13 s with the player's new 10-second stall check.

**Found and fixed while testing:** the player's keyboard shortcuts never ran on `/watch`, because it checked `offsetParent`, which is null for a fixed overlay; and Escape in an open menu also closed the player. Episode cards repeated the file name ("S1 E1 · Tears of Steel S01E01"); they now show the episode's own name, or "Episode 1". Posterless cards repeated the title in the placeholder; the phone header wrapped the server name onto its own row.

**A person watching:** the user opened the test page in a Chromium-based browser on their MacBook Pro over Tailscale. Two codes expired (10 minutes) before they were typed, and the page showed the server's "No pairing code is open" message. With a fresh code it paired (the server logged the MacBook Pro's Tailscale address), and the DTS MKV played as a conversion (the server started HLS runs at 0 s and 125 s, then stopped the idle job when the player closed). The user's verdict was "very good".

**On the live site, 2026-12-11:** after 0.1.4 was published, the site was built with `vercel build --prod` and deployed with `vercel deploy --prebuilt --prod`. `curl` showed Vercel serving `/watch` with the watch CSP (`connect-src`, `img-src`, and `media-src` allowing `https://*.ts.net:*`) and `Referrer-Policy: no-referrer`, while `/` kept the site CSP. The same Playwright flow then ran from `https://flick.mohtasham.dev/watch` against the test server on the tailnet. **Chromium** refused the first request: "Permission was denied for this request to access the `local` address space" (Local Network Access; headless Chromium showed no prompt), and the page showed its "Couldn't reach…" message, which says to allow that prompt. In a fresh run with `local-network-access` granted to the origin through Playwright before the page loaded, it paired, listed the library, played and resumed the MP4, played the DTS MKV through hls.js at 720p, seeked in both, and showed Continue Watching and the episodes, with no console errors. **Firefox** left the request pending, with no error and no prompt to see in headless mode; in a fresh run with the same grant, the flow passed. **WebKit** needed no permission and passed, with native HLS for the DTS MKV; its only console messages were the "Refused to apply a stylesheet" lines from Playwright's screenshot caret style, described above.

**Not done:** the real Local Network Access prompts in Chrome and Firefox weren't seen or answered. Whether a pending request goes on after a person clicks Allow, or they must press **Connect** again (the page doesn't retry by itself, and its message doesn't say to), is untested. No Safari.app or iPhone. Sound wasn't checked by us. The **Allow browsers** row wasn't opened in the running app: the in-app server needs port 47117, which the Mac mini's own `flick-serve` agent holds; the row compiles, its strings pass the catalog check, and the server underneath is the one tested above. Posters: the test library is folders without the desktop's poster cache, so every card showed a placeholder. Windows and Linux, `tailscale cert` there, and Tailscale Funnel weren't tried.

### Watching a streamed video in a browser on 2026-12-10

Requested by the user ("I want to be able to stream to browser"). Before this, a **Stream on this network** link opened in a browser only worked when the browser could play the raw file (MP4 or WebM with common codecs), and a **Stream Converted** link (HLS) played only in Safari. Neither had been opened in a browser before; the earlier checks used VLC.

What changed:
- **One link, two answers** (`crates/flick-cast/src/browser.rs`, `media_server.rs`): a page load of a served file's URL or an HLS playlist in a served folder gets a player page instead of the bytes. A page load means `Sec-Fetch-Dest: document`, or, without Fetch Metadata, an `Accept` header that names `text/html`. The page's `<video>`, hls.js, VLC, TVs, and Cast receivers still get the media. Those responses say `Vary: Sec-Fetch-Dest, Accept`; the page is `no-store`, `no-referrer`, and allows scripts only from the server.
- **The page** (`web/player.html`, `web/player.js`): it asks `canPlayType` about the container and RFC 6381 codecs, which `browser::format` derives from libmpv's codec names. It plays the file when the browser says yes, and otherwise the conversion. If the original fails before a picture, or plays as sound alone (`videoWidth` 0), it switches to the conversion at the same position. HLS plays natively in Safari (`navigator.vendor` Apple) and through hls.js 1.7.4 (light build, vendored, Apache-2.0, npm integrity checked) elsewhere. It says when Flick stopped streaming, when the connection broke, and when nothing can play the file.
- **The conversion** (`apps/desktop/src/stream_out.rs`): **Start Streaming** registers `/v1/hls/{token}/1080p/…` on the same server. The first request finds FFmpeg (`FLICK_FFMPEG`, else `PATH`, else beside Flick, where the macOS app bundles it), reads the file with ffprobe, and hands requests to the remote library's HLS job manager (`flick_remote::hls`, 1080p H.264 at 6 Mbit/s and AAC, fMP4, a VOD playlist for the whole length, seeking anywhere). It has its own temporary folder, and stopping the stream stops FFmpeg and removes the folder. Nothing runs until a browser asks.
- **Stream Converted** pages get the video's title, and its event playlist gets `#EXT-X-START:TIME-OFFSET=0`, so players start where streaming started, not near the far end the encoder has already reached.
- `start_stream` in `convert_ui.rs` is the Start Streaming button's old closure, moved into a method. No new interface strings.

**Backend and unit checks** (Mac mini, macOS 27.2):
- `cargo fmt --all -- --check` passed.
- `cargo clippy --locked -p flick-cast -p flick-remote --all-targets -- -D warnings` and `cargo clippy --locked -p flick --features runtime-shaders --all-targets -- -D warnings` passed.
- `cargo test --locked -p flick-cast` passed: 16 unit tests and 10 integration tests. The new ones cover codec strings, page-load detection, a title that can't end the configuration block, the page and media from one URL, a Stream Converted playlist's page, subtitles never being pages, the scripts and extra routes, and event playlists starting at their beginning.
- `cargo test --locked -p flick --features runtime-shaders` passed: 665 desktop unit tests, 67 ignored.
- The three `stream_out` tests passed with `--include-ignored`, using Homebrew's FFmpeg 9.1 and libmpv from mpv 0.42.0. `real_browsers_get_a_page_and_a_conversion_they_can_play` (new) makes an MPEG-4 Part 2/MP2 AVI and checks the page's configuration. It also checks that another token gets 404, that the VOD playlist, the `ftyp` init segment, and a mid-file `moof` segment arrive (0.39–0.62 s), and that no `flick-browser-*` segments are left after stopping. `real_converted_stream_serves_hls_segments` got its first segment after 0.52 s.
- A first run found that axum handed the outer route's path parameters to the HLS routes ("Expected 3 but got 5", HTTP 500); the request is now forwarded without them.

**Desktop build:** `cargo build -p flick --features runtime-shaders --bin flick` (debug, runtime shaders, not a shipping build). The packaged app and its bundled FFmpeg were not built.

**Browser playback** (real decoding in headless browser engines, Playwright 1.65.2: Chromium 159.0.8154.6 headless shell, Firefox 159.0 and WebKit 27.2 from Playwright, 1280×800 and 390×844 viewports, against the LAN address `192.168.0.15`):
- Fixtures: generated 60 s 1280×720 clips (`testsrc2` plus a sine tone): H.264/AAC MP4, MPEG-4 Part 2/MP2 AVI, H.264/AAC MKV, and HEVC (`hvc1`)/AAC MP4. Also 10-minute H.264/AAC MP4 and MPEG-4/MP2 AVI clips. libmpv reports their codecs as `h264`, `mpeg4`, `hevc`, `aac`, and `mp2`, the names the mapping expects.
- **Through a temporary, uncommitted harness test** that kept `StreamOut::start` and `start_converted` streams open, run again on the final code: all 18 combinations played from the start in every engine. A seek to 40 s (45 s on the Stream Converted link) played on within 1.8–2.8 s with no dropped frames. The path each took:

  | Link | Chromium 159 | Firefox 159 | WebKit 27.2 |
  | --- | --- | --- | --- |
  | H.264/AAC MP4 | original | original | original |
  | MPEG-4/MP2 AVI | conversion (hls.js) | conversion (hls.js) | conversion (native) |
  | H.264/AAC MKV | original | original | conversion (`canPlayType` says no) |
  | HEVC MP4 | conversion (`canPlayType` says no) | original | original |
  | HEVC MP4 with codecs unknown | tried the original, couldn't decode it, switched to the conversion: playing 2.0 s after opening | original | original |
  | Stream Converted (libmpv) | hls.js, seekable 0–55 s | hls.js, seekable 0–55 s | native, seekable 0–55 s |

- **Through the real app** (Homebrew libmpv, `FLICK_AUDIO=null`, a throwaway profile in `/tmp/flick-ui.*`, the clip opened from the command line, screen locked). A temporary, uncommitted driver in `ui.rs` called `handle(Control::Convert)` for the bar's Convert / Save button, `start_stream` for **Start Streaming**, `start_converted_stream` for **Stream Converted**, and `stream_out = None` for **Stop**. It also wrote the links and `browser_page()` to a file and forced frames. It was removed afterwards; `git diff` has no `SHOT` lines.
  - The 60 s MP4 on AVFoundation: the page details were `h264`/`aac`, and the panel showed the link. Chromium and Firefox played the original and seeked to 40 s. Its Stream Converted link stopped when the clip ended and Flick moved to the next file in the folder, as designed, so the 10-minute clips in folders of their own were used next.
  - The 10-minute MP4's Stream Converted link: all three engines started at 1.7 s, showed a seekable range from 0 to what was converted (320–454 s), and seeked to 120 s.
  - The 10-minute AVI on libmpv: the page details were `mpeg4`/`mp2`, and Start Streaming's link played converted in all three engines (Chromium and Firefox through hls.js, WebKit natively), with a 600 s timeline. On a 390×844 Chromium page, seeks to 500 s, 250 s, and 580 s played on after 1.5–1.7 s each. The same link at the Tailscale address answered with the page and with byte ranges. Stop removed the conversion's folder.
- **Found and fixed while testing:** WebKit's native player started a Stream Converted link near its end (408 s into a stream started at 0:15). Chromium's native HLS showed it as live with an infinite duration and no timeline. Fixed by the `EXT-X-START` line and by preferring hls.js outside Safari, then checked again in all three. The stopped message told viewers to reload, which can't work because a new stream has a new link; it now says to open the new link.
- **Failures shown honestly:** stopping the streams under open pages (Chromium on the original MP4, Chromium and Firefox on a conversion) showed "Flick stopped streaming this video…" in every case. With `FLICK_FFMPEG=/nonexistent/ffmpeg`, the AVI page tried the conversion (503) and the original, then said the browser can't play it, 1.3 s after opening; the MP4 still played.
- WebKit refused autoplay with sound, as Safari does. The page then showed the first frame and the play button, not "Loading…", and the checks played it muted. Chromium and Firefox were launched with autoplay allowed.
- **Not done:** no Safari.app, iPhone, iPad, Android Chrome, Edge, or smart TV browser, and no person watching or clicking. Sound wasn't heard or measured. The packaged macOS app wasn't built, so the bundled FFmpeg wasn't the one used. Windows and Linux weren't built or run. Two browsers watching one conversion at different points (the job manager's 409), HDR tone mapping, and subtitles weren't tried; the page offers no subtitles. A real Cast device wasn't used, so Cast receivers are covered only by the media responses' unchanged tests.

### Desktop hold for 2×, volume on every step, and seeks that add up on 2026-12-02

Requested by the user, as three items from a YouTube-style player checklist. Desktop only (`apps/desktop`); Android and iOS were done separately.

What changed:
- **Hold for 2×:** holding the key bound to Play / pause (Space by default) or the primary button on the video plays at 2× after 350 ms (`player_input::HOLD_DELAY`), and letting go puts the exact earlier speed back. While playing, a tap pauses on release; while paused, at 2× or faster, while casting, and for ⌘ or Super combinations it acts on the key press, as before. Key repeats of Play / pause are swallowed, so holding never flickers. A pointer that moves more than 4 px first is a drag, not a hold. Presses on a disc menu, the puzzle, an open panel, or the title bar and control bar while they show never start one, and a double-click's second press doesn't either. Letting go of a pointer hold isn't a click. The hold ends and the speed comes back when the window loses focus, another file opens, playback stops, the library is shown, or casting takes over. Choosing a speed during a hold keeps that speed. Settings never save 2× (`persist` stores the speed from before the hold). A "2× ▷▷" pill shows where the toast goes, at once, and fades out over 120 ms (`NOTICE_OUT`), or at once with reduced motion; the toast moves below it while it shows.
- **Volume:** ↑, ↓, and scroll-wheel volume show "Volume N%" every time, and "Volume N% · Muted" while muted. Mute shows "Muted", and unmute shows the level. Mute now sets `mute` instead of cycling it, so quick presses see their own result. A TV that keeps its own volume still says "Change the volume on the TV". These toasts are marked quiet, so screen readers hear only the settled level, once, from `announce` (scroll volume used to be spoken twice).
- **Seeks:** ←, →, the bar's back and forward buttons, the timeline's screen-reader increment and decrement, and the jump keys build on the pending target for 1 s after the last press, and show the run's total and target, such as "+30 s · 0:49". Screen readers hear that toast, except after moving the timeline slider, whose new value they already hear. Any other seek (scrubbing, a percent key, scroll seeking, chapters, frame steps) or a new file starts a new run. The default step (10 s) and every default shortcut are unchanged.
- No new interface strings: the messages reuse "Volume {0}%", "Muted", and "{0} s", so every catalog still covers the source.

**Backend and unit checks** (Mac mini, macOS 27.2, on the final code, after the timeline slider change):
- `cargo fmt -p flick -- --check` passed.
- `cargo clippy -p flick --features runtime-shaders --all-targets -- -D warnings` passed.
- `cargo test -p flick --features runtime-shaders` passed: 664 desktop unit tests, 66 ignored (real-playback tests that need `--ignored`). 14 are new:
  - `player_input::tests`: a tap toggles pause and never changes speed; a hold restores the exact speed and saves the earlier one; a stale timer can't engage a newer press; a second press leaves a running hold alone; losing focus ends a hold and the late release does nothing; a drag is not a hold; a quick click stays a click and a held one is swallowed; choosing a speed during a hold keeps it; quick seeks build on the pending target; a pause between seeks starts a new run; a run counts only what it moved at either end; totals read as signed seconds; every volume step and mute has a message.
  - `announce::tests::a_volume_message_on_screen_is_spoken_once_not_twice`.
- Other workspace crates were not run; nothing outside `apps/desktop` changed.

**Desktop build:** `cargo build -p flick --features runtime-shaders --bin flick` (debug, runtime shaders, not a shipping build).

**Interactive playback** (real libmpv and AVFoundation, driven by a temporary driver on the locked screen, on the first commit, `3a3c4f1`; the later code change only keeps the timeline slider's seek toast from being spoken):
- Throwaway profiles in `/private/tmp/flick-hold-acfead`, macOS style, dark scheme, saved speed 1.25× and volume 60, `FLICK_AUDIO=null`, an 1100×740 window at 1×. The clip was `Flick Test 1080p.mp4` (90 s), opened from the command line. libmpv was Homebrew's mpv 0.42.0_1 (`FLICK_ENGINE=mpv`); without it the clip played through AVFoundation, as the log said for each run.
- A temporary, uncommitted driver in `ui.rs` sent synthesized `keyDown:`/`keyUp:` NSEvents (Space, arrows, M, and `isARepeat` Space repeats) and `mouseDown:`/`mouseDragged:`/`mouseUp:` NSEvents to GPUI's view, so the real key, key-up, mouse, and click handlers ran. It logged the player snapshot and the saved settings after `persist`, and forced frames. It was removed afterwards (`git diff HEAD` has no `SHOT` lines).
- Seen on both engines:
  - Space held 600–750 ms, with repeats: speed 2, the pill at the top center, the bar's speed button at "2×", playback not paused, saved speed 1.25. Released: speed 1.25 (on AVFoundation still playing; on libmpv the 2× hold had reached the clip's end, which pauses it).
  - Space tapped (90 ms) while playing: paused on release, not on press. Tapped while paused: playing already at the press.
  - Mouse held 650 ms on the video: speed 2 and the pill (on AVFoundation with an earlier "Volume 50%" toast drawn below the pill, not under it). Released: speed 1.25. On AVFoundation, a press dragged 12 px and held 600 ms stayed at 1.25.
  - On AVFoundation, ↓ twice: "Volume 50%" (from 60). M: "Muted"; M again: "Volume 50%". ← three times 40 ms apart: "−30 s · 0:39", from 69.95 s to 39.95 s.
  - On libmpv, → three times 30 ms apart: "+30 s · 0:49", from 19.13 s, landing at 50.67 s 1.2 s later while playing at 1.25×, so no press was lost. ↑ during a hold: "Volume 65%" below the pill, and the hold went on. M then ↑: "Volume 65% · Muted".
  - `settings.json` kept `"speed": 1.25` after every hold.
- **Not done:** no real keyboard, mouse, or person; the screen was locked, so the window was never active and focus loss could not be triggered (it is covered only by the unit test and code reading). Casting, DVD and Blu-ray menus, the puzzle, an open panel with a held click, double-click fullscreen, a hold at 2× or faster, reduced motion, and VoiceOver were not exercised. The pill's fade-out was not seen, only its shown state in stills. The old build was not run side by side to show presses being lost before the change. Windows and Linux were not built or run.

### Double-tap seeking, hold for 2×, and a delayed opening indicator on iPhone and iPad on 2026-12-02

Requested by the user: YouTube-style touch behaviors in the iPhone and iPad app. Branch `worktree-agent-a09695e8135cf6591`, from `main` at `7bd4667`. tvOS is unchanged.

What changed, in `apps/ios/Flick` only, apart from making `PlaybackSession.duration` readable:
- **Double-tap a side.** The outer 35% of the player on each side seeks −10 or +10 seconds with an exact seek, clamped to 0 and the duration. Further taps on that side within 1 second of the last one each add 10 seconds. A tap on the other side starts a run that way. The indicator is a soft arc over that side of the video with a ripple from the tap, three chevrons, and "10 seconds", "20 seconds", and so on. It sits under AVKit's controls, with the label below the middle, clear of AVKit's skip buttons. Reduce Motion drops the ripple, the chevron sweep, and the number animation, and keeps the fades.
- **Hold for 2×.** A long press (0.5 s) on a playing video sets `player.rate` to 2 without touching `defaultRate`, which the system's speed menu owns. A "2×" pill shows at the top center of the video. Release or cancel restores the exact earlier rate, unless something else, such as a pause or the end of the video, changed the rate meanwhile. A paused video ignores the press, which leaves AVKit's Live Text on the paused frame alone.
- **How it coexists with AVPlayerViewController.** Three recognizers (double tap, a single tap that is active only during a run, and the long press) are added to the view that carries AVKit's own controls tap: the nearest ancestor of `contentOverlayView` with a tap recognizer whose delegate is the controller. They're attached again whenever the overlay moves to a window. Their delegate:
  - refuses touches on any `UIControl`, so AVKit's buttons and timeline never reach them;
  - gives the tap recognizers only touches in the side regions;
  - through `shouldBeRequiredToFailBy`, makes every other non-control tap recognizer in that view wait for them to fail.
  So a lone tap on a side toggles the controls once the double tap fails, a lone tap in the middle toggles them at once, and the middle's double tap stays with the system.
- **Picture in Picture.** The delegate's PiP callbacks switch everything off and end any hold or run.
- **VoiceOver.** The player has **Skip Back 10 Seconds** and **Skip Forward 10 Seconds** accessibility actions that use the same seek.
- **Opening indicator.** "Opening video…" shows once loading has lasted 300 ms and then stays at least 400 ms, like the desktop's `OPEN_DELAY` and `LOADING_MIN`. `OpeningDelay` follows `motion::Delayed`.
- **Test hook.** `FLICK_SEEK_RUN_MS` in the launch environment lengthens the run window. Only the gesture UI test sets it, to 3000.

All checks ran on the Mac mini: macOS 27.2, Xcode 27.2 (27B52), and the iOS 27.2 Simulator runtime (24B8117). They used a disposable iPhone 18 Pro simulator and a disposable iPad Pro 11-inch (M5) simulator, both created for this work and deleted afterward.

**Unit tests**
- `xcodebuild test -scheme Flick` on the iPhone simulator passed 15 tests: the 7 existing tests and 8 new ones in `PlayerGestureTests`. They were run again after the last code change.
- The new tests cover the 35% side regions, adding up taps from the run's target rather than the player's position, the other side starting a new count, clamping at 0 and at the duration, the hold's exact restore, ignoring a paused video, leaving a rate that changed meanwhile, and the opening indicator's 300 ms delay, 400 ms minimum, and reopening while shown.
- The test file is `#if os(iOS)`, so `FlickTVTests` compiles without it.

**Builds**
- From clean DerivedData, `Flick` built for `generic/platform=iOS Simulator` and `FlickTV` built for `generic/platform=tvOS Simulator`, both after the last code change. `FlickTV` `build-for-testing` also compiled `FlickTVTests`.
- There were no compiler warnings. The only notice was appintentsmetadataprocessor's "no AppIntents.framework dependency".
- Nothing ran on tvOS, because this Mac has no tvOS Simulator runtime.

**UI tests (XCUITest, synthesized touches on simulators)**
- `FlickPlayback` passed all 4 tests on a fresh iPhone install after the last code change: the 2 existing tests and 2 new ones.
- Setup: the generated 24-second testsrc2 film from the README was copied into `Documents/Videos`. flick-serve listened on `127.0.0.1` over the same generated media, without `--allow-downloads`, and FFmpeg chose `h264_videotoolbox`. flick-serve was an APFS clone of a 2026-11-30 debug build from a sibling worktree. That build was made from the split `crates/flick-remote`, and its `crates/flick-remote/src` and `apps/serve/src` match this branch file for file.
- `testSideTapsSeekAndHoldingPlaysFaster` does the following:
  - double-taps the left side while playing with the controls hidden;
  - pauses, then sends a double tap and two more taps on the left ("30 seconds", position 0:00);
  - double-taps the right ("10 seconds", 0:10, controls still shown);
  - double-taps the middle (no seek);
  - single-taps a side twice (the controls hide and show, no seek);
  - uses AVKit's Skip Forward and Skip Backward, which sit inside the side regions (0:20, then 0:10);
  - sends a double tap and one more tap on the left ("20 seconds", 0:00);
  - holds the middle for 6 s while playing (13 s of video), then plays 4 s more (18 s).
  Positions come from AVKit's elapsed time, read from an accessibility snapshot.
- `testVoiceOverOffersSeekActionsOnTheVideo` turns VoiceOver on with Xcode 27's `XCUIVoiceOverService` and moves to the video. VoiceOver said "Video Double tap to toggle controls Actions available". A temporary probe, since removed, found SwiftUI had put both actions on `AVPlayerView`, and VoiceOver offers them on the Video element inside it.
- CI's iPhone job uses Xcode 26.6, whose SDK has no `XCUIDevice.voiceOverService`, so the first CI run of this branch failed to build the UI tests. The test is now guarded by `#if compiler(>=6.4)`, and an older Xcode compiles it as a skip. `xcodebuild build-for-testing` of the `FlickPlayback` scheme still passed with Xcode 27.2 on the Mac mini.
- An earlier version of the gesture test sent the same kinds of taps with the real 1-second window. It passed 6 runs on the iPhone. On the iPad, XCUITest sometimes waited for SpringBoard to go idle before each call, which left about a second between separate tap calls. The third tap of a run then fell outside the window, and that run failed with "20 seconds".
- With `FLICK_SEEK_RUN_MS=3000`, both new tests passed twice in a row on the iPad and once more in the final iPhone suite.

**Playback in the simulator, measured from captures**
- During the final iPhone run, `xcrun simctl io screenshot` captured the display about every 0.4 s. Vision read testsrc2's burned-in timestamp from each frame.
- **Hold:** playback ran at 2.003× from 1.0 s to 5.6 s into the 6-second press (2.733 to 11.933 s of video in 4.59 s). After release it ran at 1.003× (13.000 to 17.533 s in 4.52 s). An earlier run measured 2.011× and 1.008×.
- **Seeks while paused**, as frame times:
  - 12.100 to 0.000 after a double tap and two taps on the left;
  - 10.000 after a double tap on the right;
  - still 10.000 after the double tap in the middle and the two single side taps;
  - 20.000 after Skip Forward, and 10.000 after Skip Backward;
  - 0.000 after a double tap and one tap on the left.
  In another run, a paused frame at 2.967 became 12.967 after a right double tap, exactly 300 frames later.
- **Seek while playing:** 17.2 became 7.3 after a left double tap.
- **Tap timing:** a temporary log on AVKit's controls tap, since removed, showed it firing 0.43 s after touch-down for a single tap on a side and 0.07 to 0.09 s for one in the middle. This shows the middle isn't delayed.
- **Hold release:** the controls didn't come back when the hold ended.
- **Inspected captures:**
  - the indicator over the paused video with AVKit's controls up, on iPhone and iPad, with its label below the skip buttons;
  - the indicator while playing with the controls hidden ("30 seconds" with the arc, ripple, and chevrons);
  - the "2×" pill at the top center during the hold, fading out on release;
  - the SRT sidecar caption, still drawn over the video at Original and 480p;
  - local resume at 0:11.
- **Opening indicator:** "Opening video…" appeared in 2 consecutive captures, 0.53 s and 0.91 s after switching to 480p. It wasn't in the capture at 0.16 s and was gone by 1.34 s. It never appeared while the local film opened. The captures are 0.4 s apart, so this agrees with the 300 ms delay and 400 ms minimum but doesn't measure them; the unit test does.
- **Landscape:** an exploratory run on an earlier build with the same recognizers turned the iPhone to landscape. A left double tap in the inline player went from 0:21 to 0:11.

**Full screen no longer goes black (bug from `main`, fixed in a follow-up commit)**

The bug: AVKit's full-screen button left a black screen. Full screen covers `PlayerScreen`, SwiftUI called its `onDisappear`, and that closed the session, which a temporary log confirmed. The same black screen appeared with `main`'s code before any of this work.

What changed:
- The session now closes in `NativePlayer.dismantleUIViewController`, which SwiftUI calls only when the player leaves for good, as on Done. Being covered by full screen doesn't call it.
- SwiftUI also starts the screen's tasks again when full screen closes, which logs showed. So the player opens a quality only if it isn't already open, instead of reloading the video.
- AVKit pauses as full screen closes, by Close or by a swipe. The stack showed `-[AVPlayerViewController transitionController:willBeginDismissingViewController:]` calling `pauseForAllCoordinatedPlaybackParticipants`. The coordinator now puts back the rate from when closing began, if the video was playing and isn't at its end.
- In full screen, captions were drawn below the picture, because `videoBounds` was converted from the controller's view, which AVKit leaves behind. They're now converted from the overlay's superview, which moves with the video.
- The gesture recognizers were already on the view that AVKit moves into full screen. Logs showed them on the same surface going in and coming out.
- The checkpoint when the app leaves the foreground is unchanged.

What ran, on a new disposable iPhone 18 Pro simulator (iOS 27.2), deleted afterward:
- **Unit tests:** `xcodebuild test -scheme Flick` passed 15 of 15.
- **UI tests:** `FlickPlayback` passed 5 of 5 on a fresh install against loopback flick-serve with the standard generated media. The 5 were the 4 earlier tests and the new `testFullScreenKeepsPlayingWithGestures`, which passed 3 more times on its own. The new test:
  - pauses at 0:00 and enters full screen, where `playing-title` is no longer visible;
  - double-taps the right side (10 s, with the indicator showing), then the left (0 s);
  - plays, and checks that the position advances;
  - closes full screen with AVKit's Close button;
  - checks that the position continues from where full screen left it and keeps advancing.
- **Builds:** `FlickTV` and its tests built for `generic/platform=tvOS Simulator`, and `Flick` built for `generic/platform=iOS Simulator`, from clean DerivedData with no compiler warnings. Nothing ran on tvOS. XcodeGen produced no project diff.
- **Measured from captures (simulator, synthesized touches):** OCR of the burned-in timestamp gave these results.
  - **Local video:** playback ran at 0.997× in full screen and 1.001× after Close, with no gap in frame times around the tap.
  - **Swipe-down exit:** after a swipe down, the video kept playing to its last frame, 23.967 s.
  - **Remote 60-second episode:** this hand check used a temporary test and its own loopback server. It chose 1.5× in AVKit's speed menu, which for remote video is under More Controls, and turned the SRT sidecar on. Playback measured:
    - 1.502× inline;
    - 1.506× in full screen;
    - about 1.95× while held, in full screen;
    - 1.502× after release;
    - 1.492× after leaving full screen.
  - **Captions:** screenshots showed the sidecar caption on the bottom of the picture in full screen, and in place again after leaving.

**Not run or not verified**
- No physical iPhone or iPad, and no human touches. Every gesture was synthesized by XCUITest in a simulator.
- Picture in Picture wasn't started, so the switch-off path is untested. Starting it from full screen is untested too.
- Reduce Motion wasn't turned on.
- No VoiceOver action was activated, because XCUITest can't pick a custom action.
- Double taps weren't tried on a remote video. Nothing was tried in iPad landscape, and full screen wasn't tried on iPad.
- A long press on a paused video is covered by unit tests only.
- CI hasn't run this branch.

### Android double-tap seeking, hold for 2×, and delayed spinners on 2026-12-02

Requested by the user: YouTube-style touch gestures in the Android app. Built on branch `worktree-agent-ae8bd6b0b29e99280` from `main` at `7bd4667`.

What changed, in `apps/android` only:
- **Double-tap a side.** Double-tapping the outer 40% on either side seeks back or forward 10 s. An arc over that side shows arrows and the run's total ("20 seconds"), with a ripple from each tap. While the arc is up (750 ms after the last tap), each further tap on that side adds 10 s at once. A tap on the other side starts a run that way, and taps in the middle are ignored. Seeks stop at 0 and at the duration.
- **Taps.** A single tap still shows or hides the controls. In the middle it does so at once; on a side it waits for the double-tap timeout (300 ms). A double-tap in the middle toggles twice, as before. A touch that moves past the touch slop is a plain tap.
- **Touch and hold.** After the system long-press timeout, the video plays at 2× until the finger lifts or the touch is cancelled. A "2×" pill shows at the top center, and the controls and the top bar step aside. A paused video plays while held and pauses again on release. The speed before the hold is put back exactly, unless another speed was picked during it. Nothing is saved. Holding does nothing at the end of the video.
- **How.** `FlickPlayerView` subclasses Media3's `PlayerView`. It sees only the touches that no control takes, so the buttons and time bar work as before. The tap, run, and hold logic is plain Kotlin (`PlayerGestures`), as are the speed restore (`SpeedHold`) and the indicator timing (`DelayedIndicator`).
- **Accessibility.** Accessibility services still click the player to show the controls. The player also offers "Back 10 seconds" and "Forward 10 seconds" actions. The arc is a polite live region described as, for example, "Forward 20 seconds".
- **Off cases.** The gestures are off in Picture in Picture and while an error shows. With Remove animations on, the arc, arrows, ripple, and pill appear and go without motion.
- **Spinners.** "Opening video…" shows only after loading has lasted 300 ms, then stays at least 400 ms, like the desktop's `OPEN_DELAY` and `LOADING_MIN`. Media3's buffering spinner showed at once and Flick only chose its mode. Flick now draws its own spinner in the player's overlay frame, under the controls, with the same timing. It shows only after the video first played, since "Opening video…" covers the first load.

Checked on the Mac mini (macOS 27.2) with Homebrew's JDK 17.0.21.1, Gradle 9.9.3, AGP 9.5.3, Kotlin 2.4.21, Compose BOM 2026.11.01, and Media3 1.11.1. The SDK was reinstalled for this: platform 37.2, build-tools 36.0.0, platform-tools 37.0.3, and emulator 37.3.10.

**Baseline.** On an exported copy of unmodified `main`, `./gradlew :app:assembleDebug :app:testDebugUnitTest :app:lintDebug` passed: 20 unit tests in 4 classes. Lint reported three `NewerVersionAvailable` warnings (Kotlin 2.5.0 is out).

**JVM unit tests.** `:app:testDebugUnitTest` passed 52 tests in 7 classes, 32 of them new:
- `PlayerGesturesTest` (19): the 40% zones, the middle answering at once, a side waiting 300 ms, and a double-tap seeking without a tap. Also each further tap adding a step, a run ending and starting over, the other side starting a run, middle taps ignored during a run, and different sides being two taps. Holds start at the timeout and end on lift, cancel, reset, or a lost lift. A held tap drops the pending tap and ends a run, and a moved touch is a plain tap. Without gestures every touch is a plain tap, and accessibility seeks join a run.
- `DelayedIndicatorTest` (6): the 300 ms and 400 ms values, work under 300 ms showing nothing, and the 400 ms minimum. A long wait hides at once when it ends, resumed work keeps the indicator up, and a new wait gets its own delay.
- `SpeedHoldTest` (7): the exact speed is put back, and a paused video plays while held and pauses after. A speed picked during the hold and a pause during the hold are both kept. A second begin and an end without a begin change nothing. Seeks are clamped.

**Builds and lint.** On the final commit, `./gradlew --rerun-tasks :app:assembleDebug :app:testDebugUnitTest :app:lintDebug :app:assembleDebugAndroidTest :app:assembleRelease` passed. The debug APK is 17.6 MB and the minified, unsigned release APK 2.6 MB. Lint reports the same three `NewerVersionAvailable` warnings as `main` and nothing else. One new `ClickableViewAccessibility` warning was suppressed: lint can't follow a tap through `PlayerGestures` to `performClick`.

**Instrumented test on an emulator.** The emulator was headless API 37 (AOSP `default` arm64 image), started with `-gpu swiftshader_indirect -feature -HardwareDecoder`. It decoded with `c2.android.avc.decoder`. The video was a generated 120 s `testsrc` H.264/AAC MP4 with the time drawn in each frame, pushed to `/sdcard/Movies`. Playback was muted.
- The new `GestureTest` passed all 5 tests: twice on the final code and three times on the code just before the top-bar fix (about 15 s per run). It injects touches through UiAutomation with set event times, with the video paused at 30 s, and checks:
  - A double-tap seeks to exactly 40 s, and further taps reach 50 s and 60 s. The arc's text in the accessibility tree reads "Forward 10/20/30 seconds" and then goes. The controls never toggle, and it stays paused. Back from there lands on 50 s, and the other side then on 60 s.
  - A double-tap at 4 s lands on 0. One 3 s before the end lands on the end: ExoPlayer reports 119,999 ms of 120,000 ms.
  - A side tap hides the controls only after the double-tap wait. Middle taps show and hide them, and a middle double-tap doesn't seek.
  - Holding from a paused 1.25× gives 2×, playing, the pill, and hidden controls. Release gives 1.25×, paused, no pill, and a position past 31 s.
  - "Forward 10 seconds" and "Back 10 seconds" performed on the player's accessibility node move to 40 s, then 20 s, and the arc reads "Back 20 seconds".
- Two test-only problems came up while writing it. A Compose test rule drove the app's frame clock, so the player screen never composed between waits; the test doesn't use one. UiAutomation's node cache kept the arc's old text after it changed; the test clears that cache before each search.

**Interactive playback, by hand with `adb`, screenshots inspected:**
- **Seeking while playing.** A double-tap on the right while playing at 40 s showed the arc with "10 seconds", and a third tap showed "20 seconds" with a fresh ripple. From the end (2:00), a double-tap on the left showed "10 seconds" with left-pointing arrows and the video at 110 s.
- **Seeking while paused.** With the video paused at 0:27 and the controls up, a double-tap on the right gave 0:37. Three taps on the left then gave "20 seconds" and 0:17. The controls stayed up and the video stayed paused.
- **Hold while paused.** A 3 s hold from paused 0:17 showed the 2× pill with the controls hidden and the video moving. After release it was paused at 0:21 with the controls back, and Media3's Speed menu read Normal.
- **Hold from 1.5×.** With 1.5× picked in that menu and the video playing, a hold showed the pill, and the menu read 1.5× afterwards.
- **Rate.** From the drawn time: 3 s in 3.11 s before a hold, and 7 s in 3.13 s during one.
- **Remove animations.** With all three animation scales at 0, the arc looked the same in two captures 250 ms apart: three full-white arrows and no ripple. The pill's arrows were static too.
- **Found by hand: the top bar dimmed the pill.** In that run the pill was dimmed, because the top bar was still up and its gradient covered it. The pill's brightest pixel was 189 of 255. The bar now hides during a hold, and in the recapture it is 255.
- **Home during a hold.** Pressing Home 1 s into a 6 s hold moved Flick into a pinned window with no pill or arc. It played at 1× there: 32 s to 35 s in 3.4 s.
- **Landscape.** The arc, ripple, "20 seconds", and pill drew as in portrait.
- **Spinners over slow HTTP.** A loopback server answered each request after 1.5 s, and the app opened its URL through a `VIEW` intent, with emulator Wi-Fi off and local network access granted.
  - A double-tap back past the buffered range stalled for about 1.5 s. Flick's buffering spinner appeared between 0.25 s and 0.38 s after the seek, in frames about 130 ms apart. It stayed until the video moved again.
  - The slow open showed "Opening video…". The launch animation covered the player's first frames, so the 300 ms delay before it was not measured on screen; the unit tests cover that timing.

**Seen on `main`, not changed.** From open, the top bar stays up while Media3's controls are hidden, until the controls are first toggled. `controlsVisible` starts true. Main's own APK showed the bar without controls 6 s after open. Starting a `VIEW` intent while Flick was in Picture in Picture played the new video inside the pinned window with the top bar showing. This was seen once and not investigated.

**Not covered:**
- TalkBack itself: the AOSP image has none. The custom actions were run through UiAutomation's accessibility tree. Whether TalkBack announces each change to the arc's live region is unverified.
- Physical phones and tablets, and Android 8 to 11.
- Remote and HLS playback with the gestures, and a quality switch near a hold.
- `PlaybackTest`, which needs a flick-serve.
- The buffering spinner in Picture in Picture.
- The CI workflow.

The AVD and the system image were deleted afterwards. The screenshots are in `/tmp/flick-android-gestures-ae8b/shots` on the Mac mini.

### Fedora RPM on 2026-12-01

- On Fedora 44, DNF rejected the published v0.1.3 `.deb`. The tarball failed to start because `libxkbcommon-x11.so.0` was missing.
- `scripts/package-fedora.sh` built the locked release profile and produced `flick-0.1.3-1.fc44.x86_64.rpm` on Fedora 44. `desktop-file-validate` and the staged RPM's checksum passed.
- On clean Fedora 44 and 45 x86_64 containers, `dnf install` resolved the system libraries. `rpm -V` passed, the launcher and icon were installed, and `flick --probe-disc-libraries` loaded libdvdnav and libbluray. `flick --smoke-test` decoded and sought in generated VP9 and H.264 clips with software rendering. `dnf remove` removed the executable, launcher, and icon.
- On Fedora 44 x86_64 with Rust 1.99.0, `cargo fmt --all -- --check`, `cargo check --locked --all-targets`, `cargo clippy --locked --all-targets -- -D warnings`, and `cargo test --locked --all-targets` passed (929 tests passed, 58 ignored). ShellCheck passed for both Linux packaging scripts, and actionlint passed for the changed workflows.
- On Fedora 44, `gio launch` opened a local WebM through the installed desktop entry. Flick advertised the `flick` Wayland app ID and submitted its first video frame under headless Weston with Mesa software graphics. Playback on a physical GPU and audible output remain to be checked.
- On Fedora 44 with GNOME 50, the old PNG in `hicolor/1024x1024/apps` resolved to a generic icon. GTK resolved the installed SVG from `hicolor/scalable/apps` at 24, 32, 64, 96, 128, and 256 pixels. The GNOME search result and dock displayed Flick's icon. The desktop entry's `StartupWMClass` matches the window class on X11.
- On Ubuntu 26.04, `scripts/package-linux.sh` built the tarball and `.deb`. The packaged tarball and the installed `.deb` played the generated H.264 fixture. The installed desktop entry passed `desktop-file-validate` and used the shared SVG.
- A release RPM built with the Linux portal fix completed first-time setup from GNOME search at 1280×800. The native file picker opened a generated VP9/Opus clip with a space in its name. Playback sent audio to virtual PipeWire, and keyboard pause, seek, and fullscreen worked. The setup and opened video persisted. The same RPM passed DNF install and removal and both codec smoke tests on Fedora 45 with weak dependencies disabled for installation. [Linux portal fix](https://github.com/MohtashamMurshid/flick/pull/45)

### Playback shutdown waits for the renderer

- **Rust checks:** on Fedora 44 x86_64 with Rust 1.99.0, `cargo fmt --all -- --check`, `cargo check --locked --all-targets`, `cargo clippy --locked --all-targets -- -D warnings`, and `cargo test --locked --all-targets` passed. The suite reported 930 passed, 0 failed, and 58 ignored.
- **Regression check:** the isolated shutdown test returned early with the old behavior, where the player control thread was detached. The test holds that thread open after dropping the proxy and checks that `services::finish_shutdown()` returns only after it finishes.
- **Desktop build:** `cargo build --locked --bin flick` passed on Fedora 44 x86_64 with the pinned Rust 1.99.0 toolchain.
- **Wayland playback:** ran that build on Fedora 45 x86_64 with headless Sway, Mesa 26.2.7 software rendering, and libmpv 0.41.0. Flick presented moving frames from a generated MKV through its Wayland/EGL video path. Closing the window or pressing Ctrl+Q during playback saved the resume position and exited with status 0. Closing the main window also closed picture-in-picture. A separate window close while a loopback HTTP server held a response open exited with status 0.
- **Original machine:** the reporter's equivalent fix passed 930 tests and closed with active playback and with a blocked local HTTP response on KDE Plasma Wayland. A separate simulated HTTP interruption resumed at the interrupted byte. The trigger for the original crash is unconfirmed, and the crash remains unreproduced.

### README screenshot shows the translucent sidebar on 2026-12-02

Requested by the user: the README's picture should show the new glass look from #38. `docs/screenshots/release/mac-dark-home.png` was captured again from `main` at `c19e4df`.
- **Build:** the `runtime-shaders` debug build, on the Mac mini, with IINA's libmpv and an isolated profile: macOS style, dark scheme, update checks off. A temporary, uncommitted driver in `ui.rs` resized the window to 1040×640, switched to All Videos and back to Home with `show_page` to force a fresh layout, and forced frames. The screen was locked, so the window was never active. The driver also made Flick draw its active look (`window_active`), which is what shows the glass, because an inactive window's sidebar is solid.
- **Films:** the same four Blender open movies as the previous README picture, from download.blender.org: Sintel, Tears of Steel 720p, Elephants Dream 480p, and Big Buck Bunny 640×360. Sintel, Tears of Steel, and Elephants Dream had saved positions, and Big Buck Bunny was marked watched. The thumbnail worker made the posters.
- **Backdrop:** a borderless window just below Flick's, painted with a dark abstract gradient (navy to plum, with teal, coral, violet, magenta, and blue glows). The picture is the window server's composite of Flick's window and that backdrop (`CGWindowListCreateImage`), with a 48 px margin: 1136×736 at 1×. The blur in the sidebar is macOS's real blur of that window, not of a real desktop or wallpaper.
- **Not done:** no input was sent, nothing was played, and no Retina capture was made. The driver was removed (`git diff` shows no `SHOT` lines).

### Release 0.1.3 retried after a stale Cargo.lock on 2026-12-02

The first 0.1.3 release run (Actions run 46691470543) failed in both macOS jobs at `cargo build --locked`: "cannot update the lock file". The release pull request had bumped `Cargo.toml` to 0.1.3, but `Cargo.lock` still listed `flick-cast`, `flick-control`, `flick-network`, and `flick-tags` at 0.1.2, because `knope.toml` names only the crates whose lock entries it bumps, and those four were added after it was written. Nothing was tagged or published. The release pull request's own builds would have caught it, but they waited for a maintainer's approval and the pull request was merged without them.
- **Fix:** the four lock entries are at 0.1.3 and the four crates are in `knope.toml`'s `versioned_files`. `scripts/check-knope-crates.sh` fails when a workspace crate is missing there, and CI's Linux crates job runs it.
- **Checked on the Mac mini:** the script failed on main before the fix, naming exactly those four crates, and passed after it. `cargo metadata --locked` failed on main and passed after the fix.

### Linux desktop color scheme on 2026-12-01

- On Fedora 44 with the GNOME desktop portal, opening Flick with the system set to dark mode reproduced a `RefCell already borrowed` panic during the first appearance notification. The same backtrace occurred on Wayland in GNOME 50 and in the X11 backend under Xvfb with the same portal session.
- The rebuilt desktop app opened to first-time setup in both backends. Changing GNOME's `org.gnome.desktop.interface color-scheme` from `prefer-dark` to `prefer-light` updated the window and kept it open. Switching back to dark on Wayland also updated the window. The session used Mesa software graphics.
- `cargo fmt --all -- --check`, `cargo check --locked --all-targets`, `cargo clippy --locked --all-targets -- -D warnings`, and `cargo test --locked --all-targets` passed on Fedora 44 with Rust 1.99.0 (929 passed, 58 ignored).

### macOS sidebar shows the desktop through it on 2026-11-30

Requested by the user: the macOS style's sidebar didn't look like Liquid Glass. The approved plan was to show the blurred desktop through the sidebar, as Finder does, and keep everything else opaque.

What changed, in the macOS style only:
- **Window:** in the library, on macOS, the window uses GPUI's `WindowBackgroundAppearance::Blurred`, set each frame from `Theme::backdrop`. The player, onboarding, Reduce transparency, high contrast, and every other style keep `Opaque`. Windows and Linux are never touched. The picture-in-picture window is unchanged.
- **Blur:** GPUI's blur view uses the selection material, which has no backdrop layer on macOS 27.2, so it would not blur. `window_ext::set_backdrop` gives it the sidebar material instead. GPUI strips every fill, the desktop tint, and the saturation from that material's layers, leaving its 30 pt blur, kept active.
- **Sidebar:** Flick paints `SidebarMaterial::tint` over the blur: `#2c2c2c` at 81% in dark mode and `#e7e7e7` at 90% in light mode. This one color gives exactly the material's result over a black and over a white desktop. The material itself is measured (below), and the tint stays within 1.4% (dark) and 3.6% (light) of it between those ends. While the window is inactive the sidebar is solid (`#282828`, `#f3f3f3`), as an inactive Finder window's is.
- **Sidebar colors:** text, headings, and icons over the glass are moved only as far as WCAG AA needs over the tint on any desktop from black to white. Light mode: headings `#4e4e51`, icons `#0066d6`. Dark mode: headings `#dadadd`, icons `#70b7ff`. The text color is unchanged.
- **Reduce transparency:** read through `NSWorkspace.accessibilityDisplayShouldReduceTransparency` on the main thread at launch and whenever the window becomes active.
- **Toolbar:** no hairline (high contrast keeps it). Once a page has scrolled, it fades out under the toolbar over 20 pt. Virtual lists (All Videos, Shows, History, episodes) fade under the controls above them, from the page color.
- **Cards:** no Remove and Delete… buttons. A glass "…" button over the poster's top-right corner opens the existing card menu. It shows on hover, on keyboard focus of the card or the button, and while that card's menu is open. While it shows, the resolution badge under it fades out. List rows show a "…" at their end in the same way. It is one Tab stop, in the slot the Vercel and Cloudflare More buttons use. Right-click, Shift+F10, and the Menu key still open the menu. The button drops its tooltip while its menu is open, so the tooltip doesn't cover Play.

Tested on branch `t3/macos-glass-sidebar` from `774560c` (release 0.1.2), on the Mac mini, which runs macOS 27.2 with its screen locked.

**Measuring the real thing**
- A temporary AppKit program, not committed, was built with the Command Line Tools' `swiftc`. It drew a source-list sidebar in an `NSSplitViewController` sidebar item, and behind-window `NSVisualEffectView`s, over a borderless backdrop window.
- Screen captures could not measure translucency here (see Captures), so the layers of the views were read directly, in light and dark mode:
  - **Sidebar material (`.sidebar`), active:**
    - a backdrop layer: `gaussianBlur` with radius 30, `colorSaturate` 2.4 in dark mode and 2.2 in light, `windowServerAware=1`
    - fill: `#282828` at 80% (dark), `#f6f6f6` at 84% (light)
    - tone: `#242424` in a lighten blend (dark), `#e9e9e9` in a darken blend (light)
    - a 5% desktop tint
  - **Sidebar material, inactive:** an opaque `#282828` (dark) or `#f0f0f0` (light) fill with a 5–10% desktop tint.
  - **macOS 27.2's own split-view sidebar is not that material.** It is an `NSGlassEffectView` whose backdrop has `windowServerAware=0`, over the window's own background: an opaque `#1e1e1e` with a 5% desktop tint. So AppKit's split-view sidebar on 27.2 tints with the wallpaper but does not show the desktop. Flick follows the sidebar material, which AppKit still provides and which shows the desktop.
- Flick's own window was then read the same way through the temporary driver. With the change, GPUI's view holds the sidebar material with only `sdrNormalize` and `gaussianBlur` left on its backdrop (`windowServerAware=true`), and no fills. With Reduce transparency on, and in the player, the window is opaque and has no blur view.

**Backend and unit checks**
- `cargo fmt --all -- --check` passed.
- `cargo clippy --locked --workspace --features runtime-shaders --all-targets -- -D warnings` and `cargo clippy --locked --workspace --no-default-features --all-targets -- -D warnings` passed.
- `cargo test --locked --features runtime-shaders --workspace` passed:
  - 420 desktop unit tests (18 ignored), 5 of them new
  - 7 core, 51 fetch (1 ignored), 62 remote, and 21 torrent library tests
  - 18 HLS (1 ignored), 8 pairing, 23 server (1 ignored), 7 transfer-route, and 9 transfer tests
- New tests:
  - `mac_style_shows_the_desktop_through_its_sidebar`: the macOS style on macOS chooses the blurred background and a translucent sidebar tint. Off macOS, and in every other style, the window stays opaque and the sidebar keeps its usual colors.
  - `glass_falls_back_to_the_opaque_sidebar`: the player and onboarding, Reduce transparency, high contrast, and an inactive window all get the opaque sidebar.
  - `sidebar_material_follows_its_measured_layers`: the material's arithmetic reproduces the measured layers. The tint matches it over black and white and stays within the stated bounds for all 256 grays.
  - `glass_sidebar_meets_wcag_aa_over_black_and_white_desktops`: with every accent, in light and dark, text and headings reach 4.5:1 and icons 3:1 over the tint on a black desktop, a white one, and all 256 grays between, and over the inactive solid sidebar. Plain rows and the current or hovered row are both covered.
  - `mac_card_actions_appear_without_moving_anything`: macOS uses the hover-revealed More button and the other styles keep theirs. Revealing it changes only opacity in the element's style. The poster's button is absolutely positioned, outside the card's layout. Focus and an open menu reveal it.
  - The existing focus tests pass unchanged, including `tab_moves_through_a_more_button_as_one_action` and `stable_focus_ids_follow_paths_and_scope_actions_to_the_section`.

**Desktop build:** `cargo build --locked --features runtime-shaders --bin flick` (debug, runtime shaders, not a shipping build). The "before" build was the same configuration of `774560c`, in a temporary worktree.

**Captures:** throwaway profiles, IINA's libmpv from `/private/tmp/iina-mpv.bIml/fw`, `FLICK_AUDIO=null`, 1100×720 windows at 1× (the Mac mini's display is not Retina). The library was six generated 30 s, 1280×720 clips from ffmpeg's `mandelbrot`, `gradients`, `life`, `testsrc2`, `cellauto`, and `smptehdbars` sources, with three in Continue Watching and one watched.
- **What a capture can show here:**
  - `screencapture -l`, with or without `-o`: the blur is a flat gray. The reference window's active sidebar material was the same `#494847` over a black and over a white backdrop window, and Flick's glass sidebar captured as `#474747`.
  - A capture of the whole display shows only the lock screen.
  - `CGWindowListCreateImage` of Flick's window and the windows below it shows the window server's real blur of what is behind. With a borderless gradient window (with a white block) placed just below Flick, the sidebar showed it blurred and tinted. Every "after" composite was taken this way, over that gradient, with the "before" captures taken the same way for comparison.
  - So the composites show the real window-server blur of a known window, not of a real desktop. They do not show desktop wallpaper, other apps, saturation as Finder has it (GPUI strips it), or how it looks on a Retina screen.
  - The MacBook Pro was tried as asked: `screencapture -x` over ssh failed with "could not create image from display", so nothing ran or was captured there, and no privacy settings were changed.
- **Driver:** a temporary, uncommitted driver in `ui.rs` and `shot_driver.rs` forced frames every 300 ms and stood in for input:
  - `show_page` for sidebar clicks, `window.resize` for window size, and `set_appearance` for the scheme, contrast, and style settings.
  - Reduce transparency: the driver set `SystemPreferences::reduce_transparency` and reapplied the theme, as the activation observer does after reading AppKit. The system setting itself was not changed.
  - Active window: the locked screen keeps every window inactive, so the driver overrode Flick's `window_active` for the "active" captures. The window server's blur was active either way.
  - Pointer: real `mouseMoved:`, `mouseDown:`, and `mouseUp:` NSEvents sent to GPUI's view, outside entity updates, ran GPUI's real hover and click handlers. Right-clicks were CoreGraphics events with button 1 (`rightMouseDown:`), since `mouseEventWithType:` events always report button 0.
  - Keys: Tab, Return, Escape, and Page Down were real `keyDown:` NSEvents. `focuscard` focused a card's focus handle in place of tabbing to it, and `focus page-scroll` focused the page for Page Down.
  - `toggle_palette` stood in for ⌘K, and `open` for clicking a card.
- **Seen in the captures (macOS style):**
  - Home and All Videos, before and after, light and dark. After: the gradient shows blurred through the sidebar, including a white block under it. Posters, the page, and the toolbar are unchanged and opaque. The toolbar has no line, and cards have no buttons under them.
  - **Hover:** the poster dims with the play button, the glass "…" appears top right, and the resolution badge fades out. Nothing moved compared with the capture at rest.
  - Clicking "…" opens the card menu, Play first, with no tooltip over it. Only that card's "…" stays shown, even though the same video is also in Recently Added.
  - **Right-click** on another card opens its menu at the pointer and reveals that card's "…".
  - **Keyboard:** a focused card shows its ring and its "…". Tab moves to "…", with a ring and the "More Actions" tooltip. Return opens the menu with Play focused.
  - **Scrolled Home**, light and dark: the section title fades out under the toolbar.
  - **Reduce transparency:** an opaque sidebar with the usual colors. The window was opaque, with no blur view.
  - **High contrast:** an opaque sidebar, and the toolbar line is back.
  - **Inactive window:** a solid sidebar.
  - **The player:** opaque. The window was opaque, with no blur view.
  - **List layout:** the hovered row shows "…" before its play icon.
  - **Wrong-backdrop check:** the palette, the delete dialog, and the welcome screen are opaque. Tooltips, menus, and toasts use the opaque popover fill, as before. The palette's and dialogs' dimming still covers the sidebar, which now dims the glass.
  - **760×500 minimum:** nothing overflows.
- **Other styles:** Windows, GNOME, Cloudflare, Vercel, Linear, and PostHog were captured at rest on Home and All Videos, in light and dark, with the "before" and "after" builds. All 24 pairs were pixel-identical, with every profile using the same poster files.
  - A control run of the same build twice, with posters made anew each time, differed in up to 232 pixels inside posters. That is why the posters were shared.

**Not done**
- Nobody saw it on a real desktop or an unlocked screen, and no real pointer, keyboard, or System Settings change was used. The blur was seen only in composites over a generated window, at 1×.
- The MacBook Pro could not be captured over ssh.
- No shipping (Xcode-shader) build, and nothing was built or run for Windows or Linux here. CI's Rust job lints, tests, and builds on Linux, Windows, and macOS.
- Shows, History, Downloads, Settings, and the onboarding flow were not captured in the new style. Motion was not checked; the hover reveal and the scroll fade have no animation.

**Rebased onto main at 0e07bed on 2026-12-02**, after 220 commits, for the 0.1.3 release:
- Conflicts were joined, not dropped: main's accessibility nodes (the toolbar group, the page and list scroll areas, the More button's label) wrap the PR's toolbar fill and scroll edges, and main's translated strings (`tr("More Actions")`, the episode title's `trf`) replace the PR's English ones. The More button now opens its menu from the accessible click, so screen readers can open it, and its label stays when its tooltip is hidden. The window background keeps main's uncovered native picture in the player and the PR's clear background behind the sidebar. Main's Music song rows pass their own id to the card menu.
- CodeRabbit's note: after an arrow key scrolls a video list, GPUI applies the scroll while laying out the next frame, after the view drew its scroll edge from the old offset. The key handler now asks for one more render on the frame after, so the edge follows the jump. Not seen on screen.
- On the Mac mini (`runtime-shaders`): `cargo clippy --locked -p flick --features runtime-shaders --all-targets -- -D warnings` passed; `cargo test --locked -p flick --features runtime-shaders` passed, 650 tests and 66 ignored. Backend and unit tests only: the rebased build was not captured or run interactively.

### Website offers each platform its own download on 2026-12-02

Release 0.1.3 adds an Intel Mac DMG, a Windows zip, and a Linux `.deb` and tarball, and the site still said there was no Windows installer and no Linux package. Rebased onto main at 0e07bed with the cleanup below.
- **What changed:** `summarizeRelease` reads `Flick-macOS-x86_64.dmg`, `Flick-Windows-x86_64.zip`, and `Flick-Linux-amd64.deb` from the release when they are there (the Intel build may fail without holding back a release). The hero's button downloads the file for the visitor's platform, and Download shows Windows and Linux buttons and the Intel DMG link. Without a file, each platform keeps its build-from-source text. The badge reads "Flick X.Y.Z is out". The browser cache key moved to v3, so no visitor keeps a cached release without the new files.
- **Checked:** `npm ci` and `npm run build` in `apps/website` passed. `heroAction` was run under Node (bundled with esbuild) for Mac, Intel Mac, Windows, Linux, and mobile, with a release that has every file, one with only the Apple silicon DMG, and a cached release without the new field: each gave the right file, label, and note, or building from source. `astro check` is not installed, so the types were not checked.
- **Not done:** the Download section with the new files was not seen in a browser before 0.1.3 existed; it is built from GitHub's latest release at deploy time.

### Website leads to the download on 2026-11-30

Requested by the user, from six notes on the live page and a follow-up asking to cut the copy that tells a visitor nothing. Only `apps/website/` and this entry changed. Nothing here touches the app, so no Rust tests, desktop builds, or playback were run.
- **Hero:**
  - The badge is 12.5 px text and 28 px tall, down from 15 px and 36 px.
  - The headline is 42 px at 1280 px wide, down from 64 px, and 34 px on phones, still in two tones.
  - One line, "A free, open-source video player for your library, torrents, and links.", replaces the paragraph, the license line, and the `curl` box.
  - The main button downloads the latest release's DMG, with "vX.Y.Z · Apple silicon · size" under it and an "All platforms" link beside it.
  - The picture is the 0.1.2 Home capture in the macOS style, dark mode, at 1100×720.
- **Player:** the 27 chips and 8 shortcut cards are now four groups of four items, with the 0.1.2 player capture (Media information open) beside them.
- **Download:** it's now the last section. Under the platform cards is one sentence, the `curl` line marked Recommended, and two closed disclosures: the four Open Anyway steps, and the checksum.
- **Copy cut elsewhere:**
  - The section paragraphs are gone, and Docs lost its second title line.
  - Features went from nine cards to six, each a sentence or two, worded from the README.
  - The facts strip swaps hardware decoding for "Free and open source".
  - "Star on GitHub" is no longer an orange button, so the download is the only one.
  - The film credits moved to the footer.
- **Page length:** 7,140 to 6,153 px at 1280 px wide, and 11,799 to 8,365 px at 390 px.

Tested on branch `t3/website-cleanup` from `774560c`, on the Mac mini, with Node 24.21:

- **Website build:** `npm ci` and `GITHUB_TOKEN=$(gh auth token) npm run build` passed. The token appears nowhere in `dist/`, and the output has no inline scripts or `style` attributes. TypeScript 5.9.3 strict passed on `src/lib/*.ts`, `src/scripts/*.ts`, and `src/consts.ts`.
- **Release link:** the build saw v0.1.2, published during this work. The hero button's `href` is `https://github.com/MohtashamMurshid/flick/releases/download/v0.1.2/Flick-macOS-arm64.dmg`, which answered 302 and then 200 with 41,824,734 bytes.
- **Rendering:** Playwright drove Chromium's headless shell (build 1255) at device scale 2 against the local build. It captured 1280×800 and 390×844 in light and dark, before and after, plus a 390-wide window on a Mac. None scrolled sideways, and the screenshots were read by eye.
- **Hero button by platform:**
  - The browser's own macOS (Apple silicon) user agent got Download for Mac.
  - An iPhone user agent got View on GitHub.
  - A Windows user agent got Build from source, with "No Windows installer yet".
  - A Mac user agent set by Playwright got the Intel Mac case, because Playwright then reports an x86 CPU in `navigator.userAgentData`. The same browser without the override reports `arm`.
- **GitHub states, mocked:**
  - A newer release (v0.2.0) moved the button, its line, and the badge to v0.2.0.
  - A 404, or a release without the DMG, switched the button to Build from source.
  - A 403 kept the built v0.1.2 link.
  - The real API also returned 403 after this Mac used up its hourly quota, and the page kept the built link.
- **Other states:**
  - With JavaScript off, the button is still the v0.1.2 DMG link.
  - With Reduce Motion, no element has a transition or animation, and scrolling isn't smooth.
  - Tab reaches the hero button, which shows a 2 px outline.
  - Both disclosures open and read correctly in light, dark, and at phone width.
  - The 404 page keeps its large headline.

Not done:

- Nothing was checked in Safari, Firefox, on a real phone, or with a screen reader.
- The DMG wasn't downloaded through a browser from the page.
- The Intel Mac case was only seen through Playwright's x86 report, not on an Intel Mac.
- The page was deployed only as a Vercel preview, not to production.

### MPEG-2 and interlaced H.264 decoded by Flick on AVFoundation, and libmpv's automatic deinterlacing, on 2026-12-01

On the Mac mini (Apple M6, macOS 27.2, screen locked), branch `t3/interlaced-followup` from `main` at `f865d39`, Rust 1.99.0, Homebrew FFmpeg 9.1 for fixtures and the `ffmpeg` comparisons, and the shipping 0.1.2 DMG's libmpv with its FFmpeg 9.0.2 libraries from `/tmp/flick-dmg/fw`. VLC 3.0.24 is the notarized build in `/tmp/vlc-bench`. Nothing was heard: the Mac's output stayed muted, Flick ran with `FLICK_AUDIO=null` and a saved mute, and VLC used its dummy output.

This also records the MPEG-2 and interlaced work merged in `2817c92` (pull request #39), which had no entry of its own: MPEG-2 in transport streams, program streams (`.mpg`) and DVD-style `.vob` files, and H.264 coded as MBAFF frames or as separate fields (paired into one sample per frame), remuxed for AVFoundation and deinterlaced on the GPU with VLC's default method, X (`av_deinterlace.rs`). DVD LPCM stays on libmpv.

- **What VideoToolbox does with this video.** A Swift probe made `VTDecompressionSession`s for 10 s of generated 1080i (29.97 fps) video and decoded every sample.
  - **H.264 coded as MBAFF frames**: a session that requires hardware is refused (−12911). Without that, Apple's software decoder runs in `VTDecoderXPCService` and used 2.36–2.41 s of CPU for 300 frames in three runs. FFmpeg 9.1 took 0.92 s on one thread (`ffmpeg -threads 1 -benchmark`) and 1.17 s with its own thread choice. Progressive H.264 of the same size decodes in hardware.
  - **MPEG-2**: refused in hardware too (−12906). Back to back, Apple's software decoder took 0.35–0.42 s for 300 frames and FFmpeg 0.19 s, and NV12 IOSurface output cost Apple's nothing extra. While AVPlayer played, though, its decoder used 18.7% of a core on 1080i MPEG-2 (below).
- **AVPlayer decodes any video it is given.** With the HLS video track turned off (`AVPlayerItemTrack.enabled`), `VTDecoderXPCService` still used 29.9% of a core on 1080i H.264. With the AVPlayerLayer's player removed as well, the decoding moved into Flick's process (43%). Only serving the sound alone stopped it. So for MPEG-2 and interlaced H.264 the HLS server now gives AVPlayer no video (`Local::without_video`): the first audio stream as the main playlist, or, with several audio tracks, a multivariant playlist whose variant is the default rendition's own playlist. The main part still reads each segment as it would with video: read on its own, a DVB-T recording's LATM sound came out 0.64 s late (`tfdt` 6.528 s against 5.888 s for segment 1).
- **Flick's decoder** (`av_software_video.rs`) decodes the remuxed samples with the bundled libavcodec on its own thread. It shows each picture over the player layer when AVPlayer's clock reaches it, through the Metal X deinterlacer for frames flagged as fields. On the 1080i H.264 file, by the decoding thread's CPU time:
  - Decoding a picture as each left the queue cost 12.4 ms of CPU a picture. The same binding took 2.5 ms back to back in a test (750 pictures in 1.9 s): the core slowed down between pictures. Raising the thread's QoS to user-interactive changed nothing. Refilling the queue in bursts (from 8 pictures up to 24) brought Flick's whole process from 41.8% to 19.2%.
  - With bursts, one decoding thread cost 18.8–19.2% in all, two threads 23.3%, three 26.7%, and libavcodec's own choice 32.4%, so it decodes on one thread.
  - The binding decoded at the same speed with Homebrew's FFmpeg 9.1 and the DMG's 9.0.2.
- **Backend tests.** With `CARGO_INCREMENTAL=0 FLICK_AUDIO=null`, `cargo test -p flick --features runtime-shaders` passed 642 tests, with 66 opt-ins ignored. New: planar 4:2:0 and 4:2:2 pictures written as NV12 with padded strides, segments found by their start, the audio-only multivariant playlist, and libmpv's automatic deinterlacing on frames in memory (below).
- **Real tests**, with `FLICK_MPV_LIBRARY=/tmp/flick-dmg/fw/libmpv.2.dylib`, all passed:
  - `real_offsets_match_the_headers` checks the new `AVFrame` and `AVCodecContext` offsets, flags, and pixel formats against FFmpeg 9.1's headers.
  - `real_interlaced_video_decodes_with_libavcodec`: each interlaced fixture decodes from its remuxed samples to 240–250 whole 720×576 pictures, flagged as fields exactly when interlaced, 40–120 ms apart in presentation order. The second segment decodes to the same pictures again after a flush. The fixtures are MPEG-2 TS with AC-3, `.mpg` with MP2, `.vob` with AC-3, MBAFF H.264 TS, and a progressive MPEG-2 control; the LPCM `.vob` stays on libmpv.
  - `real_avplayer_plays_sound_alone_when_flick_decodes_the_video`: AVPlayer played, sought, and resumed the sound alone of those fixtures and of the DTS, TrueHD, and PCM TS, M2TS, and AVI files. On the TS and AVI with three audio tracks it switched to each rendition in turn (the server saw requests `[9, 3, 3]`). A generated 12 s file with 7.9 s of sound was served as 8 s and played to its end.
  - `fixture_folder_remuxes_and_plays` with three real recordings from VideoLAN's sample archive (`archive/all/`): the NTV and Norwegian DVB-T captures (576i25 H.264 coded as separate fields, HE-AAC in LATM) and Sky One HD (1080i25 MBAFF H.264, AC-3). Flick's decoder gave 750 pictures over 30.72 s, 454 over 18.72 s, and 536 1920×1088 pictures over 21.40 s, one per frame, each flagged as fields. FFmpeg logged the expected reference errors where each recording starts mid-GOP. AVPlayer played each with and without video. A fourth, `MPEG4-1080I-DN-SV8K.trp`, isn't opened by Flick's demuxer ("No program map with video") and stays on libmpv, as before.
  - `real_mpeg2_and_interlaced_files_remux_to_fragments_that_decode_alone`, `real_mpeg2_and_interlaced_avplayer_plays_seeks_and_resumes`, `real_containers_avplayer_plays_seeks_and_resumes`, and `real_avplayer_plays_and_switches_decoded_audio` passed again.
- **Interactive playback** (release build, temporary driver):
  - **1080i H.264 TS**: logged `Decoding video with FFmpeg while AVFoundation plays the sound`, with the first picture 301 ms after opening. A seek to 40 s was playing at 41.375 s 1.5 s later. Pausing held frame 1243 for 2 s. A seek to 12 s while paused showed 12.012 s, and resuming played on. No `VTDecoderXPCService` started.
  - **576i MPEG-2 `.mpg` with real field motion** (a 50 fps source woven into fields), paused: with deinterlacing off, the moving diagonal and the ends of a moving bar were combed; turned back on, the same paused frame redrew without combing, from its top field.
  - **Frame steps** became exact seeks a frame apart: 21.402 s forward, then 21.362 s back, since AVPlayer has no video frames to step through.
  - **Picture in picture** showed the decoded picture playing in its 480×270 window.
  - **The Norwegian recording**, whose sound ends 2.3 s before its picture: its first picture showed 80 ms after opening (it had waited 1.7 s for the clock to reach the first keyframe before the first picture was shown at once). It was served to 18.18 s, where its sound ends, and ended there, paused. Before the playlists stopped with the sound, AVPlayer stalled at 15.00 s after a seek near the end. Before the end check allowed for AVPlayer stopping a sound-only item early (0.12 s here), playback held at 18.06 s without ending.
- **libmpv's automatic deinterlacing.** It now runs Bob Weaver at the frame rate (`bwdif=mode=send_frame:deint=interlaced`) on frames in memory: always for the software renderer, and for the GPU renderer once libmpv reports software decoding. libmpv's own automatic choice there is field rate. In a first, noisier round of three runs on 1080i MPEG-2, field rate cost 52.0–56.0% and frame rate 22.6–34.5%. On 1080i H.264, decoding dominated, and the two were within noise (41.5–61.1% against 35.8–53.1%).
- **CPU against VLC**, three alternating rounds per file, as percent of one core. Each run read WindowServer's rate over 10 s, launched one player alone, and let it warm up for 14 s. Flick opened the file 2 s in and stopped forcing redraws 6 s in; VLC warmed up for 12 s. Then `ps -o time=` read the player, the `VTDecoderXPCService` processes that started after it launched, and WindowServer over 20 s, less WindowServer's idle rate. Flick's window was 1100×740. The 60 s fixtures are 1080i29.97 H.264 at 10 Mb/s with AC-3, 1080i29.97 MPEG-2 at 15 Mb/s with AC-3, and a 576i25 MPEG-2 `.mpg` at 6 Mb/s with MP2. The aerial wallpaper's long-lived `VTDecoderXPCService` used 2–4% throughout and is left out. Medians, with each run in brackets:

  | File | Flick, its own decoder | Flick, AVPlayer decoding | Flick on libmpv | VLC 3.0.24 |
  | --- | --- | --- | --- | --- |
  | 1080i H.264 TS | **17.8%** [17.6, 17.8, 17.8] | 34.9%: 2.2% and its decoder 32.6% [34.7, 34.9, 35.0] | 55.8% [55.1, 57.8, 55.8] | 71.7% [71.1, 71.7, 71.8] |
  | 1080i MPEG-2 TS | **10.3%** [10.3, 10.3, 9.7] | 25.4%: 6.7% and its decoder 18.7% [25.4, 25.4, 25.1] | 37.2% [37.5, 37.2, 36.9] | 57.8% [58.6, 57.7, 57.8] |
  | 576i MPEG-2 `.mpg` | **5.5%** [5.6, 5.5, 5.5] | 13.1%: 5.8% and its decoder 7.3% [13.1, 13.0, 13.1] | 11.9% [12.1, 11.9, 11.9] | 19.2% [19.2, 19.2, 19.3] |

  VLC ran with `--zoom` for Flick's picture size (0.573 for 1080, 1.074 for 16:9 576i); at the video's own size it measured 70.0%, 57.6%, and 19.3%. "AVPlayer decoding" is the same build with `FLICK_AV_SOFTWARE_VIDEO=0`, and libmpv is `FLICK_ENGINE=mpv` with the new automatic deinterlacing. No `VTDecoderXPCService` started for Flick's own decoder or for VLC. WindowServer's rate over its idle swung from below idle to +15 points in the same configuration, so it isn't compared. An earlier round, which counted every decoder process but the wallpaper's, measured VLC at 22.6%, 51.3%, and 40.9% on the H.264 file: VLC's cost on it varies, and Flick's decoder stayed below every run.
- **After review** (CodeRabbit on pull request #41):
  - The showing thread no longer takes AVPlayer's clock at its word until AVPlayer reports the seek done: a step back could otherwise show the frame it stepped from. It reads the clock after that state, under the queue's lock, and each seek is a generation: the decoder tags the queue with the one it took, and no picture from an older seek shows while a newer one is pending. Seeks are published under the queue's lock, which the showing thread holds from choosing a picture until it is shown. Seeking to 15 s and then 5 s 0.15 s apart, while paused, showed the source's frame 248 (4.96 s) and played on from 5 s. Paused on a 576i H.264 file with field motion, three steps forward and three back read frames 108, 110, 112, 114, then 112, 110, 108 (each frame holds two of the 50 fps source's pictures).
  - Decoded sound now ends the playlists too, by its packets' times. A generated 12 s file with 7.9 s of DTS was served as 7.89 s and played to its end; its AAC twin was served as 8 s. Packets without a PTS of their own (allowed in TS and program streams) carry the end past the last timed packet at the rate measured between timed packets. When a segment has too few timed packets to measure that rate, it comes from the segment before; without any rate their length is unknown and the segment is kept whole. `decoded_sound_ends_after_its_untimed_packets` covers those cases, a segment of untimed packets alone, a timed packet at the cut, and constant-rate AVI; `playlists_keep_segments_whose_sound_end_is_unknown` runs them through the playlist trim. For a real fixture, the DTS file's TS had the PTS taken out of two of every three DTS PES headers (flags cleared, the five bytes left as header stuffing); it was served to 8 s like its timed twin, and AVPlayer played it to its end at 7.91 s. The AVPlayer tester now plays every sound-only stream to its end and fails if AVPlayer stalls short of it: all 16 files in that test ended within 0.05 s of their playlist's end.
  - If the second of the decoder's two threads can't start, the first is stopped and joined before the item is released.
  - The flush check in `real_interlaced_video_decodes_with_libavcodec` fails if the re-decoded segment is empty.
  - Alternate audio renditions keep the default rendition's timeline, as HLS has every rendition in a group do.
- **CI on `main` at `f865d39`** (packaging run 46494141723): the Orca check on Linux and the NVDA check on Windows passed, with the GPU video and CPU comparison steps. On the pull request's last commit, `0c90917` (run 46493759689), the Windows GPU check failed once with "You cannot call a method on a null-valued expression" at `(Read-Log).Contains(...)`: Windows PowerShell's `Read-Log` gave `$null` despite its `[string]` cast. It now reads the log into a variable, with `-ErrorAction SilentlyContinue` for a read that races Flick's first write, and returns `"$text"`, always a string. That change hasn't run in CI yet.

### Drawing under Xvfb, and the Linux AT-SPI check passing, on 2026-12-01

From CI on `82d22a3` (packaging workflow run 46471368228), whose artifacts were downloaded and looked at.

- **Linux AT-SPI check: passed.** It opened Settings through AT-SPI's click action without the pointer moving: the step's artifact has the before-click and end captures, and no after-click capture, which the script takes only when Settings doesn't appear. Before GPUI's fix (FLICK_PATCH.md item 8), Flick drew one frame and then nothing until input. A MapNotify that x11rb read while GPUI waited for a reply sat in x11rb's queue, the socket's read source never fired for it, and the window's refresh loop never started.
- **X11 shared textures.** The first capture, 1.27 s into playback and before any input, shows the test pattern playing, upright, in its colors, with the player's controls over it. On `e01d01f`, before the fix, the same capture was entirely black.
- **Linux CPU comparison.** It played on Wayland, then on X11 under Xvfb, but stopped while placing VLC's X11 window: `xdotool search` exits 1 until the window exists, and under `pipefail` that ended the script before it wrote the tables. Fixed; the next run reports both.
- **Windows.** Two failures:
  - The BD-J jar build found the runner's `ant` as a Chocolatey shim, with no `lib/ant-launcher.jar` beside it. The script now uses `ANT_HOME`, an `ant` whose home has the launcher, or its pinned download. Under PowerShell 7.4.6 on macOS, with a fake shim on `PATH`, it fell back to the download and built both jars.
  - The recovery test counted every result ahead of recovery and found 9,663 on Windows. Once the offline folder exists, the other files become Missing, which is as urgent as recovery and shares its lane; on Windows, recovery comes from the reconcile scan among them. The test now counts only the Unavailable results it guards against.

### Orca and NVDA in CI, and announcements on Windows and Linux, on 2026-12-01

On the Mac mini (Apple M6, macOS 27.2, screen locked), branch `t3/screen-readers-ci` from `82d22a3`, Rust 1.99.0. **Nothing ran on Linux or Windows, and no screen reader spoke**: the new CI steps run for the first time when the branch is pushed. Nothing was heard. The Mac's output stayed muted, Flick ran with `FLICK_AUDIO=null` and saved mute, and neither Orca nor NVDA was started here.

- **What a screen reader would have read wrong, found by reading the bridge before CI:**
  - **Announcements reached only VoiceOver.** `announce::speak` did nothing outside macOS, and the announcer listened only for VoiceOver. So NVDA and Orca users never heard "Paused", "Playing", the title, the volume, status messages, or errors, and the player's controls still hid while they used it. Now `a11y::Tree::announce` speaks through VoiceOver as before, and on Windows and Linux it adds each announcement to the AccessKit tree as a new label under the window, marked as an assertive live region. AccessKit 0.25 reports a new live node with a name as UI Automation's `LiveRegionChanged` (`accesskit_windows` 0.35.2, `adapter.rs`), which NVDA speaks as `ui.message(name)`. On Linux it becomes AT-SPI's `object:announcement` (`accesskit_atspi_common` 0.21.1), which Orca speaks through its `onAnnouncement`/`_on_announcement` handler, checked in Orca 46.1's and 50.1.2's source. Each announcement is a new node, so "Paused" twice is spoken twice. Several in one frame are joined as sentences, so the second doesn't cut off the first.
  - **Which screen reader is running.** On Windows, Flick reads the system's screen reader flag (`SPI_GETSCREENREADER`), which NVDA, JAWS, and Narrator set. On Linux it reads AT-SPI's `ScreenReaderEnabled`, which GNOME sets with its screen reader switch, or finds an `orca` process (by `comm`, or by the command line with `setproctitle`). It checks every 2 s, on its own thread.
  - **A page change went unannounced.** Pressing Return on a sidebar item changes the page, but focus stays on that item, so nothing said the page had changed. Every screen reader now hears the page's name, VoiceOver included. The page Flick opens on isn't spoken.
  - **The play button read backwards.** It was a check box named for its action and checked while playing: "Pause (Space), check box, checked". It is now a button named Play (Space) or Pause (Space), in the player and in picture in picture. AppKit maps it to `AXButton`.
  - No new strings: the page names are the sidebar's existing ones.
- **Backend tests.** With `CARGO_INCREMENTAL=0 FLICK_AUDIO=null`, `cargo test -p flick --features runtime-shaders` passed 629 tests, with 62 opt-ins ignored. Three tests are new:
  - `announcements_publish_a_new_live_region_each_time`: the live region is a `Label` with `Live::Assertive` under the root and after the registry's nodes. A repeat is a new node and removes the old one. Two announcements join as "Paused. Volume 80%". An empty one publishes nothing, and the last region stays across later frames and in the activation snapshot.
  - `page_changes_are_spoken_but_not_the_first_page`.
  - `orca_is_found_by_its_command_line`.
- **Lint.** `cargo fmt --all -- --check` and `cargo clippy -p flick --features runtime-shaders --all-targets -- -D warnings` passed. With the stand-in C tools in `/tmp/flick-tools/standin` (and `AWS_LC_SYS_PREBUILT_NASM=1` for Windows), `cargo clippy -p flick --target x86_64-unknown-linux-gnu --all-targets -- -D warnings` and the same for `x86_64-pc-windows-msvc` passed on the whole crate. An unused variable injected into `announce.rs`'s Linux code failed the Linux run, and one in its Windows code failed the Windows run.
- **macOS, VoiceOver's AppKit tree.**
  - The external client (`swiftc scripts/check-macos-accessibility.swift`, run on Flick's process) again got only `AXWindows returned no AXWindow elements. Returned roles: ["AXApplication"]` in the locked session.
  - A temporary in-process probe, not committed, did what VoiceOver does from inside Flick. It forced frames, walked `NSApp.windows` through `accessibilityChildren`, and called `accessibilityPerformPress` on elements by title. The debug build ran on a throwaway profile with `FLICK_SCREEN_READER=1`, its library holding a generated 60-second 1280×720 H.264 clip titled "Screen reader test":
    - The library read `AXGroup "Library"` with nine `AXRadioButton`s, Home's value 1 and Settings' 0, then `AXButton "Add Folder…"`, `AXButton "Add Files…"`, `AXTextField "Search library"`, and `AXRow "Screen reader test"`.
    - Pressing Settings logged `Showing a library page page=Settings`, then `Screen reader announcement text="Settings"` 224 ms later. Pressing Home gave `text="Home"`.
    - Pressing the row opened the clip on AVFoundation (first picture 71 ms) and logged `text="Playing Screen reader test"`.
    - The player's play control was `AXButton "Pause (Space)"`, where it had been an `AXCheckBox`. Pressing it logged `text="Paused"`, and it became `AXButton "Play (Space)"`. Pressing that logged `text="Playing"`.
    - The rest of the player's tree read as before: Back to Library, Play on, the volume and position sliders, and the other buttons.
  - VoiceOver wasn't running, so this shows the tree and the announcements Flick posts, not VoiceOver's speech.
- **CI steps, checked but not run.** Both steps run after the existing tree checks, in the packaging workflow, and use Flick the way a blind user would: Tab through the sidebar and toolbar until Home and Settings were read as tabs and some button by name and role, Shift+Tab back to Settings and Return, the same back to Home, Tab to the video and Return, Space, Tab to the play button, and Space on it. After each key they listen until the screen reader is quiet for 0.8 s, and write the key and what was said to `transcript.txt`. A failure prints the transcript, everything said, the end of the screen reader's log and Flick's, and Flick's accessibility tree. Pull requests fail; elsewhere a failure only warns.
  - **Linux, "Check what Orca says in Flick"** (`scripts/check-linux-screen-reader.py`). The step installs Ubuntu's `orca` without recommends, so there's no synthesizer, and generates a 2-minute clip. It then runs Orca and the installed Flick under `xvfb-run` and `dbus-run-session` with AT-SPI on. Keys go through `xdotool key` (XTEST) after `xdotool windowfocus`. `ubuntu-latest` is now Ubuntu 26.04 (runner-images README), whose Orca is 50.1.2; 24.04's is 46.1. Both versions' source was read for this:
    - Orca has no speech server: `SPEECHD_ADDRESS` names a socket nobody listens on and `SPEECHD_CMD=/bin/false`, so speech-dispatcher can't start. Orca logs each utterance in its debug log as `SPEECH OUTPUT: '…'`, in both versions.
    - `orca --debug-file` opens that log block-buffered, so the script opens it line-buffered at `LEVEL_INFO` before starting Orca's own launcher in the same Python process. Orca 50 dropped the `--disable` and `--user-prefs` options, so Orca keeps its defaults (key echo on), with GSettings in memory and its own data folders.
  - **Windows, "Check what NVDA says in Flick"** (`scripts/check-windows-screen-reader.ps1`).
    - It downloads NV Access's NVDA 2026.3.1 launcher (`nvda_2026.3.1.exe`, 69,896,584 bytes). It checks its SHA-256, `6f80a5b0ca720a7d0d314b5be212f37388bbe81a1107ac3298c1821a1cd3f052`, the value in NV Access's release notes and GitHub's asset digest; the same hash was computed here from the download, which was then deleted.
    - It makes a portable copy with `--create-portable-silent`, then runs that copy with `--minimal --log-level=12`. Level 12 is input/output, which logs each utterance as `Speaking [...]`.
    - Its `nvda.ini` selects the silence synthesizer and turns off start sounds, the welcome dialog, usage-stats questions, and update checks. NVDA sets the system's screen reader flag, which Flick reads. The script clears that flag afterwards in case NVDA was killed, so the later GPU check's Flick still hides its controls.
    - Keys are sent with `keybd_event`. Before each key, Flick's window is brought to the front with the Alt-key-then-`SetForegroundWindow` method.
    - Guidepup's setup action installs its own NVDA build with an add-on and reads speech from it; this uses NV Access's release and NVDA's own log instead, so no add-on and no registry changes.
  - **Checks of the scripts.**
    - actionlint 1.7.12 (with shellcheck 0.11.0) passed on the workflow, and `python3 -m py_compile` passed on the Orca script.
    - PowerShell 7.4.6 (osx-arm64, checked against its `hashes.sha256`, downloaded into its own folder and deleted afterwards) parsed the NVDA script and the step's inline script.
    - The NVDA script's log functions ran under it against a made-up NVDA log: header lines, speech commands in the list, a string with an apostrophe, and a last line written in two parts. Its C# key helper compiled. The log is read with shared access because NVDA keeps it open for writing, which `[IO.File]::ReadAllText` would refuse on Windows; macOS doesn't enforce sharing, so that part is untested.
    - The Orca script's driving ran against a fake `xdotool` that models Flick's focus order and Orca's log lines. It passed in 41 s. With page announcements missing it failed with "Orca didn't say the page change to Settings", and with role names missing, "Tabbing through Flick, Orca never read a button by name and role" after 60 presses.
- **What CI must show.** The step log, and `transcript.txt` in the `linux-orca` and `windows-nvda` artifacts, list each key and what was said. The checks accept any wording that contains these, and the wording below follows Orca's and NVDA's source, not a run:
  - After the window comes forward, an utterance starting with "Flick": Orca's "Flick frame", or NVDA's window title.
  - While tabbing, Home and Settings read as tabs ("Home page tab." for Orca, with "tab" for NVDA), and a button such as "Add Folder… push button." or "Add Folder… button". Then the line `Heard: Home as '…', Settings as '…', a button as '…'`.
  - After `[Return]` (Orca) or `[Enter]` (NVDA) on Settings, an utterance that is exactly `Settings`, the live region; after the one on Home, exactly `Home`.
  - After Return or Enter on "Screen reader test", within 30 s, `Playing Screen reader test`.
  - After `[space]` (Orca) or `[Space]` (NVDA), exactly `Paused`. Then, tabbing, the play button read as `Play (Space)` with "button". After Space on it, exactly `Playing`.
  - The last line is "Orca read Flick's sidebar, toolbar, page changes, video, and playback state." or "NVDA read …". In the raw logs, Orca's are `SPEECH OUTPUT: 'Paused' …` lines in `orca-debug.log`, and NVDA's are `Speaking ['Paused']` in `nvda.log`. `speech.txt` lists every utterance in order. Flick's own logs, also uploaded, should show `Screen reader announcement text="Paused"` and the like at debug level.
- **Not covered.**
  - Hearing any of it: CI checks the text each screen reader would speak, through a silent synthesizer on Windows and no speech server on Linux.
  - JAWS and Narrator, Orca on Wayland, and braille.
  - VoiceOver itself, which can't run on the locked screen.
  - The order of a right-to-left layout.
  - A slow runner could also need more than 0.8 s of quiet between utterances; then the transcript would show speech landing a key late.

### Audio track switching and DTS, TrueHD, and LPCM outside MKV on AVFoundation on 2026-11-30

On the Mac mini (Apple M6, macOS 27.2, screen locked), branch `t3/avf-audio-everywhere` from `e128e63`, Rust 1.99.0, Homebrew FFmpeg 9.1 for fixtures and references, and the shipping 0.1.2 DMG's libmpv with its FFmpeg 9.0.2 libraries from `/tmp/flick-dmg/fw`. VLC 3.0.24 is the notarized build in `/tmp/vlc-bench`. Other sessions built and ran players on the same Mac throughout. The Mac's output stayed muted; AVPlayer was muted by `FLICK_AUDIO=null` and a saved mute, libmpv used its null output, VLC its dummy output, and nothing was heard.

- **Which way to switch.** A Swift prototype (not committed) played FFmpeg 9.1's fMP4 HLS of a 640×360 clip with an AAC and an AC-3 track from a loopback server, muted, two ways, alternating, two runs each:
  - Alternate renditions (`EXT-X-MEDIA TYPE=AUDIO`) and `AVPlayerItem.select(_:in:)`: the enabled audio track's format changed 42–73 ms after each of six switches, and `AVPlayerLayer.isReadyForDisplay` never went false: the picture stayed.
  - Reopening a muxed stream with the other track (`replaceCurrentItem` with a new item already sought to the same time): ready 32–73 ms later, but the layer had no picture for 9–40 ms each time, a visible blank that holding the last picture would need a second player layer to hide.
  - Steady CPU of the prototype process afterwards was 0.7–2.1% either way, too noisy to separate. Renditions were chosen: no reopening, no blank, and the same `AVPlayer` object, which picture in picture and the video wall share. A file with one playable audio track keeps the muxed stream it had.
- **Backend tests.** With `CARGO_INCREMENTAL=0`, `cargo test -p flick --features runtime-shaders` passed 626 tests, with 62 opt-ins ignored. New unit tests cover: DTS core headers (size, blocks, rate) and DTS-HD extension substreams with short and wide headers; TrueHD and MLP access units, rates from major syncs, and resync only at a major sync; Blu-ray LPCM headers (channel assignments, 48/96/192 kHz, 16/20/24 bits, paired channel storage) and reserved values refused; E-AC-3 dependent substreams joining their frame (including an AC-3 core with an E-AC-3 dependent substream, as Blu-ray has) and refused as copies; the route of each codec (copied, decoded with which framing and decoder, or left to libmpv); frames split across PES and across segments with their times, a DTS-HD substream kept with its core, a run starting on a dependent substream dropping it, one packet per unit for LPCM and PCM, and byte-timed frames in CBR AVI; which segment owns a unit so consecutive segments neither repeat nor miss one; decoding runs starting at a TrueHD major sync; the multivariant playlist (one default, `und` and unsafe language tags left out) and every request name the server answers or refuses; and which `aid` values switch a rendition, stay, or go to libmpv, with the track list marked as libmpv marks it.
- **Opt-in tests**, with `FLICK_MPV_LIBRARY` pointing at the DMG's libmpv so libavcodec loaded beside it, and the FATE sample `eac3/the_great_wall_7.1.eac3` (723 KB, downloaded into its own folder as untrusted data, read only by FFmpeg's stream copy and Flick) in `FLICK_EAC3_SAMPLE`:
  - `real_decoded_audio_matches_ffmpeg` generated 10-second fixtures with FFmpeg 9.1 from PATH: TS and M2TS with DTS 5.1 and TrueHD 5.1, M2TS with `pcm_bluray` 5.1, AVI with DTS 5.1, TS and M2TS with the E-AC-3 7.1 sample (an AC-3 core with a dependent E-AC-3 substream) looped once, and three-track files: TS (AAC `eng`, DTS 5.1 `deu`, AC-3 `fra`), MKV (AAC, TrueHD 5.1, FLAC) and AVI (MP3, DTS 5.1, PCM). For every track AVPlayer gets, fragments were the same requested in order, backwards (a new decoding run each) and from the middle on. FFmpeg decoded every served frame without an error and read 5.1(side) or 7.1. Each decoded track matched FFmpeg 9.1's decode of the source at exactly the sample its times give (0 samples off; TrueHD in MKV 4, Matroska's milliseconds, as before), through to the same last sample: TrueHD, LPCM and PCM bit for bit, DTS within −147 dBFS, E-AC-3 7.1 within −91.7 dBFS. FFmpeg 7.0 and 9.1 decode the raw E-AC-3 sample −91.8 dBFS apart, so that is the decoder's version, not the cut. The E-AC-3 track differed between request orders by up to −51.0 dBFS: the AC-3 decoder fills bits the encoder didn't send with noise from a generator seeded when it opens, and FFmpeg's own decode of the sample from a seek differs from its decode from the start by the same −51.4 dBFS.
  - The first run printed libavcodec's "Stream parameters not seen; skipping frame" for TrueHD: a run started on an access unit without a major sync, which the decoder drops. Runs now start at a major sync; the output is the same and the test is silent.
  - `real_avplayer_plays_and_switches_decoded_audio`: AVPlayer, muted, through Flick's HLS server, reached ready, played past 2 s with a picture and an enabled audio track, sought to 70% and played on, for all 11. For the three-track TS, MKV and AVI it then switched to each rendition in turn, each time playing on a second with a picture, sought after the last switch and played on; the server had been asked for fragments of every rendition (9, 3 and 3).
  - The existing opt-ins passed: `real_offsets_match_the_headers`, `real_audio_is_copied_or_decoded_and_cut_exactly`, `real_avplayer_plays_copied_and_decoded_audio`, `real_beeps_stay_on_their_flashes`, `real_containers_remux_to_fragments_that_decode_alone`, `real_containers_avplayer_plays_seeks_and_resumes`, `real_containers_keep_presentation_times`, `real_mkv_hls_fragments_decode_in_isolation` (its two-track MKV is now a multivariant playlist; both renditions' fragments decode alone), `real_mkv_hls_avplayer_plays_seeks_and_resumes` (which now switches that MKV's two tracks too), `real_webm_mp4_configs_match_ffmpeg_and_fragments_decode`, `real_webm_hls_avplayer_plays_seeks_and_resumes`, and `generated_mkv_extracts_default_and_secondary_tracks`.
  - The tests' shared `ffmpeg_tool` prefers `~/.local/bin`, which on this Mac is a static FFmpeg 7.0 that reads MP4 speaker positions 4 and 5 as unknown; the new tests call FFmpeg 9.1 from PATH, as the brief asked.
- **Desktop build and lint.** `cargo build -p flick --features runtime-shaders`, `cargo build --release -p flick --features runtime-shaders`, `cargo fmt --all -- --check`, and `cargo clippy -p flick --features runtime-shaders --all-targets -- -D warnings` passed. With the stand-in C tools in `/tmp/flick-tools/standin` (and `AWS_LC_SYS_PREBUILT_NASM=1` for Windows), `cargo clippy -p flick --target x86_64-unknown-linux-gnu --all-targets -- -D warnings` and the same for `x86_64-pc-windows-msvc` passed on the whole crate; an unused variable injected into `packets.rs` failed the Linux run. Nothing was built or run on Linux or Windows.
- **Playback in the app.** An unbundled debug build with `runtime-shaders`, the DMG's libmpv through `FLICK_MPV_LIBRARY` and (for the app only) `DYLD_LIBRARY_PATH`, `FLICK_AUDIO=null`, volume 0 and mute in throwaway `FLICK_SETTINGS_PATH` and `FLICK_DATA_DIR`. A temporary file-driven driver, not committed, forced redraws on the locked session, called the methods the controls call (`property("aid", …)` as the track menu's `SelectAudio`, `property("sid", …)`, `handle(Control::SeekTo)`, `handle(Control::Play)` for pause, and `command(["add", "sub-delay" | "audio-delay", …])` as the delay shortcuts) and logged the playback snapshot; a Swift window lister gave IDs to `screencapture -x -o -l`. 60-second fixtures from FFmpeg 9.1 (1080p30 H.264 at 12 Mbit/s and 4K60 at 45 Mbit/s from VideoToolbox, 5.1 test tones):
  - Each of TS with DTS 5.1 (1080p and 4K), TrueHD 5.1 (1080p and 4K) and the E-AC-3 7.1 sample looped; M2TS with DTS, TrueHD, `pcm_bluray` and E-AC-3 7.1; AVI with DTS; and MKVs with AAC then DTS (1080p and 4K) logged `Decoding audio to PCM for AVFoundation` with the right decoder and channels and `Playing a local file engine="AVFoundation"`, with no handover; first pictures came 309–490 ms after opening. A seek to 30 s played on to 31.9–32.4 s two seconds later, and a seek to 57 s reached the end and held there, paused.
  - The three-track TS, MKV and AVI, each with an SRT sidecar of one cue a second: with a +0.5 s subtitle delay, switching to tracks 2 and 3 while playing, pausing, switching to 1 and 2 while paused, resuming, seeking to 40 s, switching to 3 and seeking to 20 s each logged `Switched the audio track in AVFoundation` and no handover. The snapshot named the chosen track each time (`2:dts`, `3:ac3`, …), kept the subtitle track and its 0.5 s, stayed paused at the same position (8.640 s) through two switches, and played on after the seeks. Captures showed the picture throughout and the delayed cues (Cue 5 playing, Cue 8 paused with the controls, Cue 41 after the seek). Then an audio delay of +0.1 s handed over (`Handing playback to libmpv command=["add", "audio-delay", "0.1"]`), and libmpv played on with track 3, the subtitle and both delays; it drew Cue 26 four seconds later. The server had served each rendition's fragments (`fragments=[8, 12, 10]`).
  - In the TrueHD M2TS, track 2 is the AC-3 version Blu-ray TrueHD carries beside it, which FFmpeg and so libmpv list as its own track; Flick lists it too, so IDs agree. FFmpeg's M2TS has none of its frames, so it isn't a rendition: choosing it handed over (`Handing track selection to libmpv name="aid" value="2"`), and libmpv reported `2:ac3`.
- **CPU against VLC**, run on 2026-12-01. A release build (`runtime-shaders`, with the driver, which set Flick's window to 1280 × 800, switched tracks where asked, and stopped forcing redraws after 3 s) against VLC 3.0.24 with `--aout=adummy` and `--zoom` for the same 1280 × 720 picture in its 1278 × 783 window. Each run read WindowServer's rate over 10 s, launched one player alone, let it warm up for 10 s, then read `ps -o time=` for the player, the `VTDecoderXPCService` that started with it, and WindowServer over 20 s, less WindowServer's idle rate. Three rounds rotated the players' order. For the switched files, Flick's driver chose the second track (DTS) 2.5 s in, a rendition switch on AVFoundation and `aid` on libmpv; VLC started on it with `--audio-track=1`. Percent of one core, medians of three runs (each run's figure in brackets):
  - **VLC played the TS files silently.** Its own counters (`stats` over its rc interface) showed `audio decoded : 0` for the DTS and TrueHD TS files, 1080p and 4K alike, and 2,867 DTS and 36,717 TrueHD blocks decoded from the M2TS files. FFmpeg writes DTS and TrueHD in a plain TS with stream types 0x82 and 0x83 and no Blu-ray registration; FFmpeg's demuxer, and so libmpv and Flick, find them by their content, and VLC doesn't. So VLC's TS figures are video alone, and the M2TS table, where all three decode the sound, is the fair comparison.
  - **VLC crashed** in 22 of 23 launches on the 1080p DTS TS, 11 of 13 on the 4K one, and all 24 on the three-track TS, but in none on the M2TS files: an Objective-C "Method cache corrupted" abort in AppKit's text layout, or a stall at 0% in its crash handler, within its first 12 s. Crashed launches were discarded; VLC has one run for the 1080p DTS TS and two for the 4K one.

| Transport streams (VLC without sound) | Flick, AVFoundation | Flick, libmpv | VLC 3.0.24 |
| --- | ---: | ---: | ---: |
| 1080p30 DTS 5.1 TS, player | 2.84 (1.95, 2.84, 3.89) | 5.09 (3.99, 5.09, 7.68) | 1.60 (one run), silent |
| decoder service | 1.25 | 2.50 | 0.65 |
| 4K60 DTS 5.1 TS, player | **5.43** (2.74, 5.43, 5.58) | 13.76 (12.81, 13.76, 15.55) | 10.57 (9.62, 11.52), silent |
| decoder service | 3.89 | 7.48 | 8.60 |
| 1080p30 TrueHD 5.1 TS, player | **3.79** (3.44, 3.79, 3.89) | 10.27 (8.72, 10.27, 10.77) | 6.68 (5.78, 6.68, 6.68), silent |
| decoder service | 1.74 | 3.74 | 4.54 |
| 4K60 TrueHD 5.1 TS, player | **5.48** (5.33, 5.48, 5.48) | 15.90 (15.85, 15.90, 16.50) | 11.47 (9.78, 11.47, 11.57), silent |
| decoder service | 3.89 | 7.73 | 8.33 |
| 1080p30 MKV (AAC, DTS 5.1), after switching to DTS, player | **3.94** (2.15, 3.94, 3.99) | 7.08 (3.64, 7.08, 7.13) | 5.78 (3.84, 5.78, 5.88) |
| decoder service | 1.74 | 3.54 | 4.39 |
| 1080p30 TS (AAC, DTS 5.1, AC-3), after switching to DTS, player | **3.74** (1.70, 3.74, 4.04) | 7.83 (4.09, 7.83, 7.93) | crashed every time |
| decoder service | 1.74 | 3.54 | — |

| M2TS (all with sound) | Flick, AVFoundation | Flick, libmpv | VLC 3.0.24 |
| --- | ---: | ---: | ---: |
| 1080p30 DTS 5.1, player | **3.79** (3.79, 3.79, 4.09) | 7.33 (7.33, 7.33, 7.43) | 6.43 (6.38, 6.43, 6.53) |
| decoder service | 1.79 | 3.49 | 4.29 |
| 4K60 DTS 5.1, player | **5.33** (5.28, 5.33, 5.38) | 13.26 (13.21, 13.26, 13.46) | 11.42 (11.37, 11.42, 11.47) |
| decoder service | 3.89 | 7.23 | 8.43 |
| 1080p30 TrueHD 5.1, player | **3.74** (3.74, 3.74, 3.79) | 9.97 (9.97, 9.97, 10.02) | 6.68 (6.68, 6.68, 6.73) |
| decoder service | 1.79 | 3.59 | 4.24 |
| 4K60 TrueHD 5.1, player | **5.43** (4.79, 5.43, 5.43) | 15.70 (11.52, 15.70, 15.80) | 11.62 (11.57, 11.62, 11.67) |
| decoder service | 3.89 | 7.28 | 8.23 |

  WindowServer, less its idle rate, read medians of 0.1–1.1 points for Flick on AVFoundation, 1.0–3.3 for libmpv, and 7–16 for VLC, with single runs swinging by several points either way. Flick's figures include remuxing and decoding the audio, which happen in its process; AVPlayer muted still feeds `coreaudiod` (about 4% in the earlier MKV measurements), which VLC's dummy output doesn't, and `coreaudiod` wasn't sampled this time. The 4K figures for Flick on AVFoundation (5.3–5.5%) are above the earlier sessions' 2.9% for a 4K TS with AAC and 4.0% for a 4K MKV with DTS; this run decodes 6-channel DTS or TrueHD to PCM, and other sessions shared the Mac.

- **Not done.**
  - Field-coded interlaced H.264 in transport streams (the stretch goal) stays with libmpv: no pairing of fields was written or compared with libmpv's deinterlaced picture.
  - Audio delay still hands over to libmpv, as before; it now does so on the chosen track. AVFoundation could shift a rendition's times instead.
  - Real recordings: no commercial Blu-ray M2TS (TrueHD with its AC-3 frames, DTS-HD Master Audio, secondary DTS Express), broadcast with DTS, or FLV with PCM, ADPCM or Nellymoser was tried; FLV's new decoders weren't tried on any file. The real DTS-HD Master Audio and Atmos samples were checked in MKV in the earlier session, not in TS.
  - VLC's frame counters weren't read during the CPU runs (its HTTP interface never answered here); the rc `stats` checks above were separate launches, which counted 399–419 pictures shown at 1080p30 and 792–810 at 4K60 in their first 15 s, none lost.

### Windows, Wayland, and X11 video in CI on 2026-11-30

From CI runs on `e01d01f` (packaging workflow, run 46413192593), whose artifacts were downloaded and looked at.

- **Windows, Direct3D 11 (WARP).** The GPU video check passed. The CPU comparison in `windows-cpu-comparison` measured 20 s after a 6 s warm-up, one player at a time, in the same 800 × 500 window, on a 1080p30 H.264 file:

  | Player | Process CPU | Desktop Window Manager | Working set |
  | --- | --- | --- | --- |
  | Flick, Direct3D 11 | 56.6% | 5.3% | 187 MB |
  | Flick, software | 209.6% | 11% | 167 MB |
  | VLC 3.0.24, Direct3D 11 | 144.7% | 4% | 219 MB |

  Its screenshots show each player's picture.
- **Wayland subsurface (sway, Mesa software rendering).** The check passed and its screenshot shows the test pattern. In the CPU comparison, VLC 3.0.23 logged "video output creation failed … window not available" and its screenshot is sway's bare background: VLC 3.0 opens Wayland windows only through xdg-shell v6, which current sway doesn't offer. Its 10% only decoded, so it isn't comparable. The script now reports such a player as showing no picture.
- **X11 shared textures, first run (Xvfb, llvmpipe and lavapipe).** Flick logged "Presenting video through a shared GPU texture on X11". The screenshot with the pointer over the window shows the test pattern with the right colors, upright, its clock reading left to right, and the player's controls drawn over it. The two screenshots taken before the pointer moved are entirely black: under Xvfb with no window manager, the window showed nothing until an input event.
- **Linux AT-SPI.** With debug logs, the click on Settings reached Flick, was performed, and changed the page ("Showing a library page page=Settings"), but no tree update was published afterwards: one at startup, none after. That fits the X11 observation: no new frame was drawn. The next run captures the screen around the click and moves the pointer if Settings doesn't appear.
- **Not covered.** Real GPUs, hardware decoding, and power on any of the three.

### Right-to-left sentences that start with a Latin word, and the shortcut hint, on 2026-11-30

On the Mac mini (macOS 27.2, screen locked), an unbundled debug build against the shipping libmpv, `FLICK_AUDIO=null`, and a throwaway profile set to Urdu.

- **Found by the nine-languages work.** In every right-to-left catalog, a sentence that starts with a Latin word ("Flick", "TV", "Blu-ray") was laid out left to right, with that word at the left end: 82 strings in Kashmiri, 89 in Urdu, 23 in Persian, and 11 in Arabic. CoreText takes a line's direction from its first strong letter. While the layout is mirrored, a line with Hebrew or Arabic-script letters now gets a right-to-left base direction.
  - **Seen:** Home's "Flick میں خوش آمدید" now has "Flick" at the right end, where the sentence begins, and the buttons' ellipses sit at the left end, where Urdu sentences end.
- **The shortcut hint under Home's buttons.** Its source string was "{0}K to search or paste a link · {0}, for Settings", with only "⌘" as the argument, so translators had to keep "K" and "," beside the placeholder. In Urdu the result rendered "K⌘" and ",⌘". 15 catalogs had broken it outright:
  - Turkish, Azerbaijani, Kazakh, and Uzbek put a word between "⌘" and "K".
  - Czech, Polish, Slovak, Thai, Khmer, and Georgian lost the ",".
  - Greek used a Greek "Κ".

  The string now takes the whole shortcuts as `{0}` and `{1}`. A right-to-left interface wraps them in Unicode first-strong isolates (`i18n::isolate`), which only that call uses. The 85 catalogs were rekeyed mechanically, and the 15 broken ones and Latvian's comma were rewritten by hand.
  - **Seen in Urdu:** "⌘K" and "⌘," read correctly, with nothing visible from the isolates.
- **Tests and lint.** `cargo test -p flick --features runtime-shaders` passed 555 tests, with 45 ignored, including the catalog coverage test. `cargo fmt --all -- --check` and strict clippy passed.
- **Not covered.** Linux (cosmic-text) and Windows (DirectWrite) still take a line's direction from its first strong letter, and weren't seen in a right-to-left language.
### FFmpeg for YouTube downloads on 2026-11-30

The macOS app now carries FFmpeg's `ffmpeg` and `ffprobe`. On Windows and Linux, Flick installs them from yt-dlp's FFmpeg-Builds release when someone presses **Install yt-dlp** and none is found, or **Install FFmpeg** on a download that failed for want of it. Checks ran on the Mac mini (Apple M6, macOS 27.2, Rust 1.99.0, screen locked, sound muted), with Homebrew's mpv 0.42.0_1 and FFmpeg 9.1.

- **Design, and where it differs from the brief.**
  - **Search order.** FFmpeg on `PATH` comes first, then the copy beside Flick's executable (the app's `Contents/MacOS`), then beside yt-dlp, the install folders, and last the `tools` folder. The brief asked for both "beside the executable before the other places" and "`PATH` still first"; this order keeps both. An app opened from the Finder has no Homebrew on `PATH`, so it uses its own copy.
  - **`ffprobe` too.** yt-dlp 2026.11.23's merger runs only `ffmpeg`, but its HLS fix-up (`FFmpegFixupM3u8PP._needs_fixup`) asks `ffprobe` for the container and warns and remuxes without it, and its duration checks need it. Both programs are bundled and installed.
  - **Unpacking.** The system's `tar`: Windows' own `%SystemRoot%\System32\tar.exe` (bsdtar, which reads zip) by full path, since the GNU tar that Git for Windows puts on `PATH` reads no zip; on Linux, `tar` with `xz`. No new crates: zip, tar, and xz support would have added three, one of them C code.
  - **Typed check.** yt-dlp's "Requested format is not available", or an error naming ffmpeg, without FFmpeg, is now `MissingFfmpeg` in `flick-fetch`; the row compares the message to that type's own text, as for `MissingYtdlp`. The row offers **Install FFmpeg** only where FFmpeg-Builds has a build: 64-bit x86 and Arm Linux, and 64-bit, Arm, and 32-bit Windows. Elsewhere, including a macOS build run outside the app, the message says the builds have none for this computer and the row keeps **Try Again**.
  - **Resuming installs (not in the brief).** During these runs GitHub's download host stalled for over 30 seconds three times in a row and each yt-dlp install restarted from nothing. A checked download now asks for the rest with a `Range` request, starts over if the whole file comes back, and gives up after three attempts that get no further. The checksum covers the joined file. FFmpeg's Windows build is 206 MB, where this matters most.
  - **Packaging.** `ffmpeg` and `ffprobe` are relinked to the FFmpeg libraries libmpv already brings, so the app grows by 680 KB. Ad hoc they are signed with `Helper-adhoc.entitlements`, which only turns library validation off. The stand-in packaging test had been failing since the script began requiring libdvdnav; it now has libdvdnav, libdvdread, and libbluray, plus fake programs it can start.
- **Backend tests.** `cargo test -p flick-fetch` passed 59 tests, with 1 opt-in ignored. New ones cover:
  - the FFmpeg-Builds file for each platform, and none for macOS, 32-bit Arm Linux, or FreeBSD
  - reading `checksums.sha256`, from lines copied from the real file, where each build sits beside a `-shared` one whose name contains it
  - `MissingFfmpeg` by type and by message, from yt-dlp's three ways of saying it, and not when FFmpeg was present
  - the search order
  - a loopback install of a stand-in archive, as `.tar.xz` and, through macOS's bsdtar, as `.zip`: it unpacks `ffmpeg` and `ffprobe`, leaves out `ffplay` and the license, starts each, and leaves only the two programs. A wrong checksum, and a checked archive without `ffprobe`, each fail and leave the folder empty.
  - a checked download that breaks off at 70 KB: it resumes with `Range: bytes=71680-` where ranges work, starts over where they don't, and gives up after four requests against a server that always breaks off there, leaving no file.
- **Desktop tests and lint.**
  - `cargo test -p flick --features runtime-shaders` passed 556 tests, with 45 ignored. A new test covers which rows show an install and which start again: Install yt-dlp serves rows waiting for either program and names FFmpeg while fetching it, Install FFmpeg alone leaves rows waiting for yt-dlp alone, and a failed FFmpeg step after yt-dlp still starts the rows that needed only yt-dlp.
  - The catalog coverage test passed with the four new strings in all 85 catalogs. Each language reuses its own terms for the yt-dlp strings and its own word for "video".
  - `cargo fmt --all -- --check`, strict clippy for `flick` and `flick-fetch` on macOS, and `git diff --check` passed.
  - With the stand-in C tools, strict clippy for `flick` and `flick-fetch` passed for `x86_64-unknown-linux-gnu` and `x86_64-pc-windows-msvc`. An unused variable injected into `ffmpeg.rs` failed both.
- **macOS package, built and checked.**
  - This Xcode lacks the Metal Toolchain component, so `cargo build --release` stopped at GPUI's shaders ("cannot execute tool 'metal' due to missing Metal Toolchain"). The package was therefore built with `--skip-build` around a `runtime-shaders` debug binary, into a scratch folder. Everything about FFmpeg is the same either way.
  - The script bundled 53 dylibs, with `ffmpeg` (432 KB) and `ffprobe` (248 KB) from Homebrew's FFmpeg 9.1 keg in `Contents/MacOS`. It started both after signing and made the DMG. `--verify` passed, including starting both programs.
  - `otool -L` on both lists only `/usr/lib`, `/System`, and `@executable_path/../Frameworks/` libraries (18 for `ffmpeg`), with no rpath and no Homebrew path. The hardened runtime ignores `DYLD_PRINT_LIBRARIES` (it printed nothing), so `lsof` looked at a running bundled `ffmpeg` instead: it had 19 dylibs open, all from the app's `Contents/Frameworks`, and none from Homebrew.
  - The bundled `ffmpeg` encoded an H.264 picture and an AAC tone, joined them with `-c copy` as yt-dlp's merger does, and the bundled `ffprobe` read `h264,video` and `aac,audio` from the result.
  - Re-signed without `Helper-adhoc.entitlements`, `ffmpeg` stopped at launch: "mapping process and mapped file (non-platform) have different Team IDs".
  - `packaging/macos/test-package-script.sh` passed all 44 checks under macOS's `/bin/bash` 3.2. `shellcheck` passed on both scripts and `package-linux.sh`, the dry run prints the FFmpeg steps, and actionlint 1.7.12 passed the three changed workflows. The new join step in `package-macos.yml` was run by hand against this bundle and passed.
- **Seen in the app.** Four runs downloaded `https://www.youtube.com/watch?v=pm3fH88zpMQ`, a 68-minute video, through the row's buttons. Runs A to C used an unbundled debug build (`runtime-shaders`) with `DYLD_LIBRARY_PATH=/tmp/flick-dmg/fw`, `FLICK_MPV_LIBRARY` set to the 0.1.2 DMG's libmpv, and `FLICK_AUDIO=null`. Each had a throwaway settings file, data folder, and download folder, all deleted afterwards. A temporary in-app driver, kept out of the commits, started the link through `search_link`, as the search field does. It pressed **Install yt-dlp** and **Install FFmpeg** through `install_tool`, the buttons' handler, only while the row showed that button. It cancelled through the ✕ button's path, and printed each row's state. Windows were captured by id with `screencapture -l`. This Mac has yt-dlp and FFmpeg in Homebrew and `~/.local/bin`. So for runs A to C, an uncommitted switch limited the search to Flick's `tools` folder. It also pointed the FFmpeg install at a loopback server, throttled to 80 KB/s, which served this Mac's Homebrew `ffmpeg`, `ffprobe`, and `ffplay`, laid out as an FFmpeg-Builds archive, with a `checksums.sha256` beside it.
  - **A: Install yt-dlp, then FFmpeg, from nothing.** The row said "Video sites need yt-dlp…" with **Install yt-dlp**. Pressing it showed "Installing yt-dlp… · 7.0 MB of 35.7 MB" and installed yt-dlp 2026.11.23 from GitHub. Then the row said "Installing FFmpeg… · 152 KB of 208 KB", then "Installing FFmpeg…" with the waiting dashes while it unpacked. The stand-in `ffmpeg` then failed Flick's start check ("Symbol not found: _av_strstart"): the harness's `DYLD_LIBRARY_PATH` reaches child processes and pointed it at the DMG's older libavutil. Flick didn't install it, left only `yt-dlp` in `tools`, and started the download again, since yt-dlp was in place. It wasn't an FFmpeg failure, though: YouTube still offers format 18 for this video, 640×360 H.264 with AAC. So without FFmpeg, yt-dlp saved a 143 MB 360p MP4 (`ffprobe`: `h264` 640×360, `aac`) instead of failing.
  - **B: Install FFmpeg.** The stand-in was re-signed with the hardened runtime, which ignores `DYLD_*` as a static build would. A second uncommitted switch asked yt-dlp for `b[height>360]` instead of `b` without FFmpeg, so it found no single file, as for videos without format 18. yt-dlp said "Requested format is not available", and the row said "This video needs FFmpeg, a free tool, to join its video and audio. Flick can install it for you." with **Install FFmpeg**. Pressing it showed "Installing FFmpeg… · 88 KB of 205 KB", installed `ffmpeg` and `ffprobe` after starting each, and started the download again with `ffmpeg=…/tools/ffmpeg`. yt-dlp fetched the 4K AV1 video and Opus audio. The row said "Processing…" while FFmpeg joined them (about 3.5 minutes, with two other downloads running), then "Saved to …" with **Play**. `ffprobe` on the 835 MB WebM: `av1` 3840×2160 and `opus` stereo, 4085.6 s. `tools` then held only `ffmpeg`, `ffprobe`, and `yt-dlp`.
  - **C: the whole chain, after failures.** From an empty `tools` folder, **Install yt-dlp** failed three times in a row, each time with "Could not install yt-dlp: The yt-dlp download was interrupted: … operation timed out", leaving `tools` empty. Two YouTube downloads were sharing the line. That is what led to resuming. With the resuming build, the next press installed yt-dlp, then FFmpeg, then started the download with FFmpeg, as "27.4 MB of 741.0 MB · 11.5 MB/s", the 4K video stream. That install didn't stall, so resuming wasn't seen live. Cancelling removed the row and its private folder.
  - **D: the app's own FFmpeg.** A copy of the packaged app, with its main executable swapped for the driver build (switches off) and the app re-signed, was started with `PATH=/usr/bin:/bin:/usr/sbin:/sbin` and no `DYLD_*` or `FLICK_MPV_LIBRARY`. Flick found Homebrew's yt-dlp in `/opt/homebrew/bin` and logged `ffmpeg=…/Flick.app/Contents/MacOS/ffmpeg`. The row never offered an install. Two tries failed after the 777 MB video stream, while fetching the audio: "yt-dlp: [download] Got error: HTTPSConnectionPool(host='rr1---sn-uh-30ase.googlevideo.com', port=443): Read timed out.. Giving up after 10 retries". Each time the row offered **Try Again**, not an FFmpeg install, and adding the link again retried it. The third try finished with "Saved to …" and **Play**. The app's own `ffprobe` read `av1` 3840×2160 and `opus` stereo, 4085.6 s, from the 835 MB WebM, the same size as run B's.
- **CI, not run yet.** The new `ffmpeg-install` job in `ci.yml` runs `flick-fetch install ffmpeg` on `ubuntu-latest` and `windows-latest` with the job's network, starts both programs, and checks that `tools` holds nothing else. `package-macos.yml` joins the test video's picture and sound with the bundled programs, with Homebrew hidden, and `release.yml` starts them from the DMG. All run for the first time when the branch is pushed. PowerShell 7.4.6 for macOS (checked against the release's `hashes.sha256`) parsed the new step with no errors. On this Mac, the step failed as it should with the real `flick-fetch`, which said "yt-dlp's FFmpeg builds have none for this computer". With a stand-in `cargo` that writes two programs it passed, and with a stray file left in `tools` it failed.
- **Not covered.** No real FFmpeg-Builds archive was installed or started: Windows and Linux couldn't run here, and the CI job is the first real install. Also not covered: a Developer ID or notarized bundle with the helpers, a release-profile build of the app, an Intel Mac, `tar` without `xz` on Linux, and a YouTube video that has no format 18 without a switch. The remote library's quality tiers still find FFmpeg their own way (`FLICK_FFMPEG`, then `PATH`) and don't use the bundled copy.

### Installing yt-dlp from a failed link download on 2026-11-30

On the Mac mini (Apple M6, macOS 27.2, screen locked), an unbundled debug build (`--features runtime-shaders`) against the shipping 0.1.2 DMG's libmpv, with `FLICK_AUDIO=null`, a throwaway profile, and downloads going to a scratch folder that was deleted afterwards.

- **Backend tests.**
  - `cargo test -p flick-fetch` passed 54 tests, with 1 opt-in ignored. New tests cover the release checksum list (binary-mode marks, upper-case digits, missing or short entries) and the release file for each platform. They also check that a missing yt-dlp is recognized by its error type and by the message a failed download carries.
  - A loopback install serves a stand-in script and its checksum from two local servers. The script is installed executable, started with `--version`, and its progress ends at its full size. A wrong checksum fails with a checksum error and leaves the folder empty.
- **Desktop tests and lint.**
  - `cargo test -p flick --features runtime-shaders` passed 555 tests, with 45 ignored, including the catalog coverage test with the four new strings in all 85 catalogs.
  - `cargo fmt --all -- --check` and strict clippy passed on macOS.
  - With stand-in C tools, strict clippy also passed for `x86_64-unknown-linux-gnu` and `x86_64-pc-windows-msvc`.
- **Seen in the app.** yt-dlp is installed on this Mac, through Homebrew and `~/.local/bin`, and Flick always looks in those folders. So for this run only, an uncommitted switch limited the search to Flick's `tools` folder. A temporary in-app driver, also kept out of the commit, started the link download and pressed the button.
  - Without yt-dlp, the row said "Download failed" and "Video sites need yt-dlp, a free downloader. Flick can install it for you.", with a blue **Install yt-dlp** button where Try Again was.
  - Pressing it turned the row into "Installing yt-dlp… · 5.9 MB of 35.7 MB" with a filling bar, then 35.7 of 35.7 MB.
  - Flick logged `Installed yt-dlp path=…/data/tools/yt-dlp version=2026.11.23`. The file was 37,478,576 bytes and executable, and the download started again by itself.
  - yt-dlp then ran. yt-dlp's own test video reported "This video is unavailable".
  - **Found, not yet fixed: YouTube downloads also need FFmpeg.** A current YouTube video failed with "Requested format is not available" and Flick's hint to install FFmpeg. YouTube no longer offers files with both video and audio, and this Mac's FFmpeg was outside the narrowed search, as it would be on a Mac without Homebrew. Bundling FFmpeg, or installing it as yt-dlp is, is the next step.
- **Not covered.** Windows and Linux installs (`yt-dlp.exe`, `yt-dlp_arm64.exe`, `yt-dlp_linux`, `yt-dlp_linux_aarch64`), an install interrupted by a dropped connection, a GitHub outage, and a full download after an install.
### MPEG-TS, M2TS, AVI, and FLV through AVFoundation on 2026-11-30

On the Mac mini (Apple M6, macOS 27.2, screen locked), branch `t3/avf-containers`. Other sessions' builds, tests, and players (including another session's VLC benchmark rounds) ran on the same Mac throughout, so CPU figures are medians of alternating rounds.

- **Experiments that set the scope.** AVPlayer, fed fMP4 HLS from a loopback server by the repository's `tests/avplayer_hls.swift`, refused MPEG-4 Part 2 Advanced Simple Profile with B-frames (Xvid, `-vtag xvid -bf 2`, FFmpeg's own HLS muxer and an `mpeg4_unpack_bframes` remux alike: CoreMedia error -8969), played Simple Profile without B-frames, and reports neither as hardware decodable, so Xvid and DivX stay with libmpv. It refused MP3 and MP2 in `mp4a` entries with object type 0x6B (-12848, "Cannot Open") and played both with QuickTime's `.mp3` and `.mp2` entries, which the remuxer now writes.
- **Backend tests.** With `CARGO_INCREMENTAL=0`, `cargo test -p flick --features runtime-shaders` passed 582 tests, with 45 opt-ins ignored. New tests cover: Annex B splitting with three- and four-byte start codes, emulation prevention, Exp-Golomb codes, H.264 SPS cropping, pixel aspect and VUI frame rate, `avcC` with High profile's extension, an HEVC SPS read through predicted short-term reference picture sets to its VUI and the `hvcC` built from it, in-band parameter sets dropped when they repeat the sample entry's and refused when they change, H.264 picture order counts with B-frames and LSB wrap, and field slices told from frames; ADTS, MPEG audio layer II and III, AC-3 and E-AC-3 frame sizes, AAC configurations with SBR, LATM StreamMuxConfig and bit-aligned payloads, and false sync words; TS geometry for 188-, 192- and 204-byte packets and an offset start, PAT and PMT descriptors (language, AC-3, DVB subtitles, teletext, MPEG-2 video), PES PTS and DTS, 33-bit unwrapping, epochs across a wrap and a splice, keyframes from IDRs and recovery points, and a synthetic stream read into segments and fragments; audio frames timed by unit, by following frames, and by byte position in CBR AVI, and frame time snapping; FLV legacy and Enhanced RTMP tags; DVB subtitle display sets (display definition, region, CLUT, 2-, 4- and 8-bit object strings with map tables, the bottom field repeating the top, page timeouts, clears, other pages, and display sets split across packets) and the default CLUTs.
- **Opt-in remux tests.** `real_containers_remux_to_fragments_that_decode_alone` generated 10-second fixtures with FFmpeg 9.1 (H.264 with B-frames, HEVC with open GOPs; TS with AAC, AC-3, MP2, E-AC-3, M2TS, a 33-bit wrap, AVI with MP3 and AC-3, FLV with AAC and MP3) and every fragment, last first, decoded on its own after the init segment with no ffprobe errors. `real_containers_avplayer_plays_seeks_and_resumes` played each in AVPlayer, seeked to 70% and played on. `real_containers_keep_presentation_times` compared every picture's and audio frame's presentation time in the fragments (decode time plus the signed composition offset) with FFmpeg reading the source file, each against its own first audio frame: TS, M2TS, AVI with VBR MP3 and with CBR AC-3, and FLV all matched within 1.5 ms. It found one bug on the way: empty AVI audio chunks were counted as time, 114 ms of drift by 2 s.
- **Full-size fixtures.** FFmpeg 9.1 made 60-second clips from `testsrc2` with VideoToolbox encoders as the earlier benchmarks did (1080p30 H.264 at 12 Mbit/s, 4K60 H.264 at 45 Mbit/s, HEVC at 8 and 30 Mbit/s) and x264 with B-frames for reordering: TS with H.264/AAC, H.264/AC-3 5.1 and HEVC/E-AC-3 5.1 at both sizes; M2TS (`-mpegts_m2ts_mode 1`) at both sizes; DVB subtitles at both sizes, from a PGS `.sup` that a small Core Text tool rendered (FFmpeg cannot make bitmap subtitles from text) converted by FFmpeg's `dvbsub` encoder on a 1920×1080 plane, and on a 720×576 plane over 1080p; two audio tracks (AAC `eng`, AC-3 `deu`); a PTS wrap 30 s in (`-output_ts_offset 95413.7`); two 30-second recordings concatenated; AVI with H.264 and MP3 at both sizes and Xvid with MP3; and FLV with H.264 and AAC. `fixture_folder_remuxes_and_plays` (with `FLICK_REMUX_FIXTURES` set) opened each, in 9–86 ms for the 1080p files and 25–225 ms for the 4K files in a debug build, and AVPlayer played, seeked and resumed every one; Xvid was refused as intended.
- **Real recordings.** VideoLAN's NTV sample and a Norwegian DVB-T2 capture (from an earlier session's teletext work) carry AAC in LATM and interlaced SD H.264. With LATM support both remuxed and played in AVPlayer, but both code each field as its own picture (PAFF, a PES per field), and MP4 keeps a frame's two fields in one sample, so such files now stay with libmpv until fields are paired.
- **Desktop build and lint.** `cargo fmt --all -- --check`, `cargo clippy -p flick --features runtime-shaders --all-targets -- -D warnings`, `cargo build -p flick --features runtime-shaders`, and `cargo build --release -p flick --features runtime-shaders` passed with `CARGO_INCREMENTAL=0`. The existing MKV and WebM opt-ins (`real_mkv_hls_fragments_decode_in_isolation`, `real_mkv_hls_avplayer_plays_seeks_and_resumes`, `real_webm_mp4_configs_match_ffmpeg_and_fragments_decode`, `real_webm_hls_avplayer_plays_seeks_and_resumes`, `generated_mkv_extracts_default_and_secondary_tracks`) passed unchanged. The new demuxers are platform-neutral Rust in `mkv_hls`, which builds on macOS and in tests elsewhere; no Windows or Linux build was run here.
- **Playback in the app.** An unbundled debug build used the shipping 0.1.2 DMG's libmpv through `DYLD_LIBRARY_PATH` and `FLICK_MPV_LIBRARY`, `FLICK_AUDIO=null`, volume 0 and mute in throwaway settings, and throwaway data. A temporary driver, not committed, forced redraws and sent commands; a Swift window lister gave IDs to `screencapture -x -o -l`.
  - For each of the 17 fixtures above that AVFoundation should take, the log showed `Playing a local file engine="AVFoundation"` with no handover, first pictures 145–494 ms after opening; the position advanced, a seek to 30 s played on from 31.9–32.3 s two seconds later, and a seek to 57 s reached the end, held paused (the spliced file, 62.1 s long, was at 61.1 s). Xvid played through libmpv. Captures showed the right pictures, including 4K HEVC, AVI, FLV and the end of the spliced file. The AVIs in this pass were FFmpeg's 1 ms-clock files (see CPU); the standard-rate AVIs, the FLV and the teletext recording were opened again with the final release build, which logged AVFoundation for each, and the Norwegian broadcast `Using libmpv … error=Field-coded pictures are unsupported`.
  - Switching to the second audio track of the two-track TS handed over to libmpv at the same position (`Handing track selection to libmpv name="aid" value="2"`), which selected the German AC-3 track, with track IDs as libmpv numbers them. Flick's position then stayed at the handover point while libmpv's picture moved on (11.7 s on the clip's timecode four seconds later). That happens without AVFoundation too: with `FLICK_ENGINE=mpv`, any seek in these TS files leaves the reported position at the seek target. An MKV with the same tracks did not.
  - DVB subtitles drew where libmpv draws them. Selecting the track and capturing inside the first cue (about 4 s), the subtitle's near-white pixels had the same bounding box on both engines: (440, 654)–(838, 680) for the 1080p and 4K fixtures, (358, 655)–(923, 680) for the 720×576 plane stretched over 1080p, with 2,427 against 2,528 and 2,631 against 2,664 pixels, Core Animation filtering the edges a little differently. Every FFmpeg-made stream has a display definition segment, so a stream without one (placed on 720×576, as EN 300 743 specifies) was not compared with libmpv.
  - Teletext: on the earlier session's generated recording (`teletext-sub.ts`, page 691 in Norwegian), AVFoundation listed the page as subtitle track 2 after the embedded teletext stream, as libmpv does, and showed "Hei på deg, Flick!" at 4 s. AVFoundation's text overlay drew it about 34 px higher and a little larger than libmpv, exactly as it draws the same cues from an SRT file beside an MP4, so this is the existing overlay's placement rather than anything teletext-specific.
- **CPU.** A release build (`--features runtime-shaders`, with the temporary driver) against VLC 3.0.24 from `/tmp/vlc-bench/VLC.app` with `--aout=adummy`. Each fixture sat alone in its own folder so Flick queued nothing else. For each run, `ps -o time=` sampled the player, the `VTDecoderXPCService` processes that appeared after it launched, and WindowServer over 20 s after an 8 s warm-up; WindowServer's own rate over the 10 s before the launch was subtracted. Flick's window was 1280 × 800, its driver forcing redraws only for the first 3 s, and VLC used `--zoom` for the same 1280 × 720 picture. Rounds rotated the order of the three players. Another session ran VLC benchmark rounds of its own at the same time, and decoder processes can't be told apart by owner (macOS's responsibility API names T3 for both sessions' players), so decoder medians use only runs where one new decoder process appeared (two for libmpv, which starts two); the run count is in brackets. WindowServer's figures swung by several points either way and are not conclusive. VLC's HTTP interface showed every frame of every fixture (603–613 pictures per 20 s at 30 fps, 1,203–1,217 at 60 fps, none lost).

| Median % of one core | Flick, AVFoundation | Flick, libmpv | VLC 3.0.24 |
| --- | ---: | ---: | ---: |
| 1080p30 H.264/AAC TS, player | **3.09** | 6.53 | 6.38 |
| decoder service | 1.59 (2) | 4.13 (3) | 2.41 (1) |
| 4K60 H.264/AAC TS, player | **2.89** | 12.30 | 8.43 |
| decoder service | 1.25 (1) | 7.38 (3) | 6.63 (1) |
| 1080p30 TS with DVB subtitles shown, player | **2.75** | 5.68 | 7.53 |
| decoder service | 1.40 (1) | 2.17 (2) | 4.13 (1) |
| 4K60 TS with DVB subtitles shown, player | **4.33** | 12.36 | 10.48 |
| decoder service | 3.04 (2) | 5.93 (2) | 6.21 (2) |
| 1080p30 H.264/MP3 AVI, player | **3.19** | 5.69 | 6.27 |
| decoder service | 1.64 (1) | 2.65 (3) | 3.74 (1) |
| 4K60 H.264/MP3 AVI, player | **3.48** | 13.50 | 9.17 |
| decoder service | 2.25 (2) | 9.82 (3) | 7.17 (1) |

  Raw player samples (three each, %): TS 1080p AVFoundation 2.89, 3.09, 3.39; libmpv 4.13, 6.53, 6.73; VLC 2.99, 6.38, 6.38. TS 4K AVFoundation 2.49, 2.89, 3.69; libmpv 8.72, 12.30, 12.46; VLC 1.59, 8.43, 8.72 (VLC's window wasn't found in the low run). DVB 1080p 2.44, 2.75, 2.89; 5.03, 5.68, 5.89; 6.72, 7.53, 7.67. DVB 4K 3.34, 4.33, 4.39; 10.75, 12.36, 12.57; 7.57, 10.48, 13.80. AVI 1080p 2.42, 3.19, 3.19; 5.24, 5.69, 7.33; 5.83, 6.27, 6.58. AVI 4K 2.29, 3.48, 4.74; 11.51, 13.50, 13.69; 8.12, 9.17, 9.68. The AVIs here were remuxed from the H.264 sources at 30 and 60 frames a second. The first AVI fixtures, which FFmpeg wrote from an MKV with a 1 ms frame clock and empty filler chunks, measured Flick 2.79 and 4.48 against VLC 3.19 and 6.69, but VLC showed only 259–263 pictures every 20 s on them (about 13 fps) and reported the rest lost, while Flick played every frame; they are left out of the comparison.
- **Opening.** The release build's new debug log line (`Indexed a file for remuxing`) gave 9 ms for the 1080p TS, 24 ms for the 4K TS, and 258 ms for a 3.47 GB file of ten 4K TS files concatenated, read once per open now that `can_play` hands its opened file to the engine. All three were in the page cache; a cold read of a large Blu-ray file is limited by the disk and was not measured (clearing the cache needs root).
- **Not done.** Field-coded interlaced H.264 (both real broadcast samples) stays with libmpv; pairing fields into one sample needs a visual check against libmpv. Open-GOP streams lose the two or three pictures that lead each cut's I-frame, as HEVC with RASL pictures does in MKV; a progressive open-GOP broadcast wasn't available to see how it looks. DVB subtitles without a display definition segment weren't compared with libmpv. Switching audio tracks hands over to libmpv rather than switching in AVPlayer. No DTS, TrueHD, LPCM or Vorbis passthrough, which the audio transcoder is for. FLV with AV1 is refused.
### MKV and WebM audio on AVFoundation on 2026-11-30

On the Mac mini (Apple M6, macOS 27.2, screen locked), branch `t3/implement-avf-audio` from `ca8c510`, Rust 1.99.0, Homebrew FFmpeg 9.1 for fixtures and references, and the shipping 0.1.2 DMG's libmpv with its FFmpeg 9.0.2 libraries (libavcodec 63.1.102) from `/tmp/flick-dmg/fw`. VLC 3.0.24 is the notarized build. Other agents built and benchmarked players on the same Mac throughout. The Mac's output stayed muted; AVPlayer was muted by `FLICK_AUDIO=null` and a saved mute, libmpv used its null output, and nothing was heard.

- **What AVPlayer plays from fMP4 HLS.** FFmpeg 9.1 wrote fMP4 HLS for each codec, served on loopback to a muted Swift AVPlayer. FLAC (`fLaC` with `dfLa`), ALAC, integer PCM (`ipcm`, 16 and 24 bits) and float PCM (`fpcm`) became ready, advanced, and listed an enabled audio track, in mono, stereo, 5.1 and 7.1, and at 44.1 to 192 kHz. MP3 as `mp4a` with object type 0x6B (also 0x69 and 0x40) failed with AVFoundationErrorDomain −11829, "Cannot Open"; the same stream as `.mp3` played. AVAssetReader decoded each concatenated stream to its full length, with the tone in the expected channel; FLAC 5.1 read as MPEG 5.1 A, and FFmpeg's `ipcm` 5.1 and 7.1 as WAVE 5.1 B and WAVE 7.1. Apple's AAC encoder (`AudioConverter`) refused 96 kHz and tops out at 48 kHz, one reason decoded audio goes to AVPlayer as PCM rather than AAC: PCM is lossless, keeps 88.2 to 192 kHz, has no encoder priming to place, and costs no encoding.
- **Backend tests.** With `CARGO_INCREMENTAL=0`, `cargo test -p flick --features runtime-shaders` passed 570 tests, with 47 opt-ins ignored. New unit tests cover the FFmpeg binding's version check, sample format numbering, and library search order; FFmpeg channel masks to MP4 speaker positions (5.1 side and back, 6.1, 7.1, 7.1.4) and the `chnl` and `pcmC` fields FFmpeg writes; the decoded-audio timeline (cuts at exact sample positions, consecutive segments joining, millisecond-rounded TrueHD times keeping the decoder's clock, gaps as silence, overlaps dropped, end padding trimmed, 1024-frame samples); the fitted start that undoes millisecond rounding; new runs landing on the frame grid for TrueHD, DTS, Vorbis and MPEG Layer II frame sizes; FLAC STREAMINFO to `dfLa`, FLAC frame block sizes, MP3 headers, and ALAC configurations; and the `.mp3`, `fLaC`, `alac`, `ipcm` and `fpcm` sample entries byte for byte, including the version 1 entry with `srat` at 192 kHz.
- **Opt-in tests**, with `FLICK_MPV_LIBRARY` pointing at the DMG's libmpv so libavcodec loaded from beside it:
  - `real_offsets_match_the_headers` compiled `offsetof` against FFmpeg 9.1's headers, matched every offset and constant the binding uses, and loaded the DMG's libavcodec 63 and libavutil 61.
  - `real_audio_is_copied_or_decoded_and_cut_exactly`: 13 generated 20-second fixtures (DTS 5.1, TrueHD 5.1, Vorbis, MPEG Layer II, FLAC stereo and 24-bit 5.1, ALAC, MP3 copied from an `.mp3` file so that Matroska declares no CodecDelay, MP3 encoded straight into Matroska with CodecDelay, PCM s16, s24 5.1, f32 and u8). Each got the expected sample entry. Every fragment was identical whether requested in order, backwards (a new decoding run each time) or after a seek. FFmpeg decoded every frame of the served stream without an error and read the expected channel layout. The served audio matched FFmpeg's own decode of the Matroska file to within 10⁻⁶ after aligning, at most 8 samples from where it was expected (TrueHD 4, MP2 1, the rest 0); lengths matched, except copied MP3, which keeps its encoder's end padding.
  - `real_avplayer_plays_copied_and_decoded_audio`: AVPlayer, muted, through Flick's HLS server, reached ready, played past 2 s with a picture and an enabled audio track, sought to 70% and played on, for all 13 and for a VP9 and Vorbis WebM.
  - `real_beeps_stay_on_their_flashes`: a 1 kHz beep on each white frame, once a second, decoded from the served fMP4 with AVAssetReader (AVPlayer's decoders), from the start and after a seek (the first segment, then the middle one on from a new run), against FFmpeg's decode of the Matroska file. DTS, TrueHD, Vorbis, MP2, FLAC, ALAC, MP3 with declared priming, PCM, AC-3 and E-AC-3 landed within 0.083 ms of FFmpeg's offset (DTS at +10.69 ms in both, the encoder's own delay). Copied MP3 without declared priming lands at +12.0 ms against FFmpeg's +23.0 ms, because Apple's decoder drops its own 529-sample delay. AAC, copied as before this change, lands at −22.65 ms against FFmpeg's +0.02 ms: without an edit list AVFoundation assumes Apple's 2112 samples of priming, where FFmpeg's encoder primes 1024. An Opus-style edit list for AAC and MP3 changed nothing in AVAssetReader, so it was not kept, and MP3 that declares priming is decoded instead. AVAssetReader starts each track of a local file at that track's first time, and AVPlayer did the same to the video of an HLS stream (the white frame showed at 0.500 s, not 0.521 s), so decoded audio now starts with the video in every segment.
  - `real_decoding_cost` (debug build of Flick's code, release libavcodec): a minute of DTS 5.1 took 0.64% of a core to decode and serve, TrueHD 5.1 0.34%, Vorbis 0.17%, and copied AC-3 0.00%.
  - `real_samples_serve_the_same_in_any_order`, on three FFmpeg FATE samples downloaded into their own folder as untrusted data and read only by `ffprobe`, FFmpeg's stream copy into Matroska (no decoding), and Flick's code: `dts/master_audio_7.1_24bit.dts` (DTS-HD Master Audio, 7.1 wide) and `truehd/atmos.thd` (TrueHD with Atmos, 7.1 bed) each became 8-channel integer PCM, identical in any request order. AVFoundation read the DTS-HD MA layout as L R C LFE Rls Rrs Lc Rc and the Atmos one as WAVE 7.1, and FFmpeg as 7.1(wide) and 7.1. `dts/dtsx_7.1.4_24bit.dts` (DTS:X, decoded as its 7.1 bed, as libmpv and VLC play it) differed between request orders by up to −104.3 dBFS; the sample is two frames, looped 120 times by the stream copy.
  - The existing `real_mkv_hls_*` and `real_webm_*` opt-ins passed, with the Vorbis WebM now expected to open with float PCM.
- **Desktop build and lint.** `cargo build -p flick --features runtime-shaders`, `cargo fmt --all -- --check`, and `cargo clippy -p flick --features runtime-shaders --all-targets -- -D warnings` passed. A temporary harness crate (not committed) built the new portable modules, `ffmpeg_rt.rs` and `audio_transcode.rs`, with `cargo clippy --all-targets -- -D warnings` for `x86_64-unknown-linux-gnu` and `x86_64-pc-windows-msvc`; both passed. The rest of the crate wasn't cross-built here.
- **In the desktop app.** An unbundled debug build with `runtime-shaders`, the DMG's libmpv through `DYLD_LIBRARY_PATH` and `FLICK_MPV_LIBRARY`, `FLICK_AUDIO=null`, and throwaway `FLICK_SETTINGS_PATH` and `FLICK_DATA_DIR`. A temporary file-driven hook, not committed, called `handle(Control::SeekTo)` and `property("aid", …)`, as the controls do, and logged the playback snapshot. Each file opened from the command line logged `Playing a local file engine="AVFoundation"` and no handover. A seek to 30 s played on (31.6 s to 34.8 s in 3.2 s), and a seek to 58 s reached the end and held there, paused:
  - 60-second 1080p30 H.264 MKVs with DTS 5.1, TrueHD 5.1, FLAC stereo, 24-bit FLAC 5.1, Vorbis, MP3 with declared priming (decoded), MP3 without (copied), PCM s16 stereo, PCM s24 5.1 and ALAC; a 1080p30 VP9 and Vorbis WebM; 4K60 H.264 MKVs with DTS, TrueHD and FLAC; and the DTS-HD Master Audio and TrueHD Atmos samples above, rewrapped to 20 s.
  - A two-track MKV (DTS 5.1 default, AC-3 stereo) played the DTS on AVFoundation. Selecting the AC-3 track handed over to libmpv at 6.52 s with it selected, as before this change; switching back and seeking then worked on libmpv.
  - Nothing was captured: there is no interface change.
- **CPU against VLC.** A release build (`runtime-shaders`, with the hook, which forced GPUI to lay out the player for the first 6 s and then stopped) and VLC 3.0.24 with `--aout=adummy` played each file in a 1920×965 window. After 10 s of warm-up, `ps -o time=` sampled each player, the `VTDecoderXPCService` instance that started with it, `coreaudiod` and WindowServer for 20 s. Runs alternated players and their order. Percent of one core, medians:

| File | Player | Process | Decoder service | `coreaudiod` | Runs |
| --- | --- | ---: | ---: | ---: | ---: |
| 1080p30 DTS 5.1 | Flick, AVFoundation | **3.54** | 1.55 | 4.06 | 8 |
| | Flick, `FLICK_ENGINE=mpv` | 7.59 | 4.04 | 0.15 | 3 |
| | VLC, dummy output | 4.20 | 2.75 | 0.05 | 8 |
| | VLC, real output at volume 0 | 6.79 | 4.10 | 4.05 | 5 |
| 1080p30 TrueHD 5.1 | Flick, AVFoundation | **3.57** | 1.50 | 4.09 | 8 |
| | Flick, `FLICK_ENGINE=mpv` | 7.29 | 3.15 | 1.05 | 3 |
| | VLC, dummy output | 5.17 | 3.46 | 0.15 | 8 |
| | VLC, real output at volume 0 | 4.99 | 2.47 | 4.20 | 5 |
| 1080p30 FLAC | Flick, AVFoundation | **1.60** | — | 4.04 | 3 |
| | Flick, `FLICK_ENGINE=mpv` | 6.23 | 3.69 | 2.15 | 3 |
| | VLC, dummy output | 5.29 | 3.45 | 1.50 | 3 |
| 4K60 DTS 5.1 | Flick, AVFoundation | **4.00** | 2.29 | 4.02 | 8 |
| | Flick, `FLICK_ENGINE=mpv` | 9.38 | 5.19 | 0.00 | 3 |
| | VLC, dummy output | 5.09 | 6.14 | 0.47 | 8 |
| 4K60 TrueHD 5.1 | Flick, AVFoundation | **4.04** | 2.92 | 3.92 | 8 |
| | Flick, `FLICK_ENGINE=mpv` | 12.74 | 5.09 | 0.25 | 3 |
| | VLC, dummy output | 6.69 | 6.83 | 0.10 | 8 |
| 4K60 FLAC | Flick, AVFoundation | **4.04** | 3.49 | 4.14 | 3 |
| | Flick, `FLICK_ENGINE=mpv` | 11.08 | 6.98 | 0.70 | 3 |
| | VLC, dummy output | 7.38 | 6.69 | 2.59 | 3 |

  - The decoder service column counts only runs in which exactly one new instance appeared; other players' instances started during some runs, and the 1080p FLAC AVFoundation runs had none to attribute.
  - `coreaudiod` and WindowServer serve every process on the Mac. A muted AVPlayer still feeds `coreaudiod` about 4%, as VLC's real output does at volume 0, so with real output on both, Flick plus `coreaudiod` is 7.75% against VLC's 11.04% at 1080p DTS and 7.83% against 9.53% with TrueHD. WindowServer read 17.7 to 23.3% for every player here, too noisy to compare.
  - The first three rounds alone had 1080p DTS and TrueHD level with VLC. A `sample` profile then showed Core Animation's image-queue thread in AVPlayer flipping between about 30 and 180 samples in 15 s from one run to the next, with FLAC, PCM and DTS alike, so five more rounds were run. In the same profiles the decoding and serving thread took 0.37 to 0.48% of a core with DTS.
- **Not covered.** Nothing was heard, through speakers, a receiver, AirPlay or spatial audio. Real DTS:X and Atmos films (only the FATE snippets above); decoded tracks above 48 kHz in the app (FLAC and PCM at 96 and 192 kHz played in the AVPlayer probe); more than eight channels, which hand over to libmpv; and memory over a whole film. Switching to another audio track still hands over to libmpv. The AAC offset above is reported, not changed.
### Blu-ray text subtitles and BD-J menus on 2026-11-30

On the Mac mini (Apple M6, macOS 27.2, screen locked, sound output muted throughout), branch `t3/bluray-textst-bdj`. Debug builds with `runtime-shaders` and `CARGO_INCREMENTAL=0`; libmpv 0.42.0 and libbluray 1.5.0 from the 0.1.2 DMG's Frameworks (`/tmp/flick-dmg/fw`); `FLICK_AUDIO=null`. Java was Homebrew's keg-only OpenJDK 17.0.21 (`JAVA_HOME=/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home`). libbluray's Java classes were built here and found through `LIBBLURAY_CP`, and BD-J's storage went to scratch folders (`LIBBLURAY_PERSISTENT_ROOT`, `LIBBLURAY_CACHE_ROOT`), except in the early probe runs and test runs noted below.

- **How TextST is drawn.** libbluray can decode TextST itself (`BLURAY_PLAYER_SETTING_DECODE_PG`), but it renders a dialog when the disc is *read*, which runs ahead of playback, so turning subtitles on skips the dialog already showing. Its renderer also has no anti-aliasing, no outlines, and one region per dialog (its own log says "unsupported style: outline" and "Multiple regions not supported"). So Flick reads the stream itself (`bluray_textst.rs`): the playlist's sub-paths and stream table, the clip's font list, and the clip through libbluray (`bd_open_file_dec`, so folders, ISOs, and decrypted streams alike), then the dialog style and dialog presentation segments with their inline codes. It draws the dialog at the playing position with the disc's own `BDMV/AUXDATA` fonts through swash 0.2.10, with outlines, bold, italic, colors, sizes, and both regions. The picture goes over the video as a second libmpv overlay (id 12) under the menus (id 13).
- **What libbluray ships.** Homebrew's and MSYS2's UCRT64 libbluray 1.5.0 both have BD-J compiled in (`strings` shows `libbluray-j2se-1.5.0.jar`, `JAVA_HOME`, and the JavaSoft registry keys on Windows), but neither ships the jar. `scripts/build-libbluray-jar.sh` builds `libbluray-j2se-1.5.0.jar` and `libbluray-awt-j2se-1.5.0.jar` from libbluray 1.5.0's release source with Ant 1.10.18, both pinned by SHA-512. Run here with JDK 17, it downloaded both, built Java 7 classes (libbluray's meson rule for javac 12 to 17), and wrote both jars, with the same 856 and 44 files as a manual Ant build. Without a JDK it stops with "/usr/bin/javac is not a working JDK". VideoLAN's single mirrors stalled mid-download from here (`download.videolan.org` once hung a PowerShell run for 15 minutes), so both scripts now try VideoLAN's redirector, then `download.videolan.org`, and move on after a stall or a checksum mismatch. The redirector answered PowerShell's browser-like user agent with a page rather than the file; the script now sends its own. `scripts/build-libbluray-jar.ps1`, run under PowerShell 7.4.6 for macOS with a stand-in `7z` (xz and tar), fell back to the second host, downloaded Ant's zip, and built the same jars in 403 s, using Ant's shell launcher; `ant.bat` and 7-Zip themselves first run on Windows in CI.
- **Fixtures.** `scripts/make-test-bluray.py` now gives Extras (title 2, now four seconds) English and French TextST streams after its PG stream (stream numbers 2 and 3), each a sub-path clip on PID 0x1800 with three dialogs (the second has two lines, the second yellow and bold through inline codes) and `AUXDATA/00000.otf` (Arial, copied from the system at authoring time). With `--bdj LIBBLURAY_J2SE_JAR`, it writes a BD-J disc: First Play and Top Menu are BD-J object 00000, which autostarts `FlickMenu` (`scripts/bluray-bdj-xlet/FlickMenu.java`, compiled with `javac --release 8` against libbluray's jar) from `BDMV/JAR/00000.jar`. The Xlet plays playlist 0, draws Play and Extras buttons (yellow selected, grey not) with HAVi and `java.awt`, plays playlist 1 or 2 on Return or a click, and comes back when it ends. Both scripts wrote folders and ISOs.
- **libbluray as the oracle.** A C probe against libbluray 1.5.0 with its own TextST decoder on listed Extras' subtitle streams as PG 0x1200 eng, TextST 0x1800 eng, and TextST 0x1800 fra (char code 1), chose stream 3 for a French player, and drew three dialogs on the PG plane. On the BD-J disc with JDK 17 it reported BD-J detected and handled, loaded and started `FlickMenu`, sent `ARGB init 1920x1080` on the IG plane with Play's pixel at `0xffffca18`, turned it grey (`0xff96a0af`) on Right, and played playlist 2 on Return. With `JAVA_HOME` pointing nowhere it reported no JVM and no First Play. The probe first showed that the Xlet drew nothing until it called `repaint()` itself, and that libbluray sends the pointer to the focused scene, not its children; the Xlet does both now.
- **Backend tests.** `cargo test -p flick --features runtime-shaders` passed 558 tests, with 50 opt-ins ignored. New unit tests: TextST segment, dialog, inline-code, UTF-16, and multi-packet decoding; finding a text stream's clip from a play item and placing dialogs on the title's timeline; drawing a two-line dialog with a system font (white with a black outline, then yellow, centered); the dialog at a position, between dialogs, and forced dialogs with subtitles off; ARGB drawing with Java's non-premultiplied alpha, clipping, the background plane ignored, and BD-J's picture over subtitles; BD-J's decision (no BD-J, run, needs Java, Java without libbluray's classes) and a BD-J title counting as a menu only while it draws; and the ARGB overlay and file handle struct offsets.
- **Real tests.** With the DMG's libmpv (`DYLD_LIBRARY_PATH`, `FLICK_MPV_LIBRARY`):
  - `FLICK_TEST_BLURAY=… -- --ignored --test-threads=1 real_bluray --skip bdj` passed seven tests on the HDMV folder and again on its ISO, the five earlier ones unchanged. The navigator test, in French: libbluray chose stream 3 and turned it on, Flick published it as text (no libmpv PID) with text streams `[(2, eng), (3, fra)]`, drew "Sous-titres texte" at 0.5 s in the region at (160, 640) 1600 × 220, nothing at 1.5 s, two lines with yellow at 2 s, and nothing at 3.9 s; English, Off, and French again each changed what 0.5 s and 0.9 s showed at once. The libmpv test: the French dialog in the rendered frame; Flick's list showing the PG track (eng) and text tracks eng and fra with fra selected and no libmpv subtitle; then, paused at 1.84 s, English (a narrower yellow line), off (no text), and French again (the same line as before) in the frames that followed.
  - With `JAVA_HOME` set, `FLICK_TEST_BLURAY_BDJ=… -- --ignored --test-threads=1 bdj --skip without_java` passed two tests on the BD-J folder and again on its ISO (five runs in a row passed once the session lock below was in). The navigator: BD-J First Play and Top Menu, title 1 HDMV; the menu's yellow and grey buttons at 1920 × 1080; Right and Return (keys to Java) played playlist 2 with the menu gone and a four-second timeline; the menu came back when it ended; the pointer selected Play and a click played playlist 1. The libmpv test: the menu composited over playlist 0 in the rendered frame, the pointer through the letterbox to Extras, and Return played it with a 4 s duration.
  - With `JAVA_HOME=/nonexistent/java`, `real_bluray_bdj_without_java_plays_the_main_title` passed on both: `Navigator::open` returned `NeedsJava`, and libmpv's own `bd://` played a four-second title.
- **Bugs found and fixed.** (1) A second BD-J disc opened in the same process failed to start ("could not start the disc's First Play title") in about half the runs, while the first disc's Java side was still shutting down; libbluray runs one BD-J program per Java runtime, so Flick now holds a process-wide lock from before `bd_play` until after `bd_close`. (2) libbluray reports a subtitle choice as two events (on, then the stream), and Flick briefly published the old PG stream as on between them; stream events are now published together. (3) The English text track read "eng", like the PG track; text tracks now read "eng (text)".
- **In the app.** The unbundled debug build ran with a throwaway settings file, data folder, and download folder, Mac style, dark scheme, at 1100 × 740 and 1100 × 1000. The screen was locked, so a temporary driver (removed before committing) forced frames and stood in for input: `open_disc` for File → Open Disc, `window.dispatch_keystroke` for the arrow keys and Return (Flick's key handler received them), `bluray_pointer` for the pointer on the video, `bluray_command` for Playback → Blu-ray Title 2, `property("sid", …)` for the subtitle rows, `menu = Tracks` for Audio & subtitles, and, for captures only, a taller cap on that panel. Window captures (`screencapture -x -o -l`) showed:
  - The BD-J disc with GPU presentation: the Java menu over the menu video with no timeline; Extras selected after Right; Return playing Extras with the menu gone; the menu again when it ended, Extras still selected; the pointer selecting Play, and a click playing title 1's playlist, shown paused at 1.75 s with a four-second timeline and its chapter mark.
  - With `JAVA_HOME=/nonexistent/java`: "This Blu-ray's menus need Java. Install a Java runtime to use them. Playing the main title." over a four-second title.
  - The HDMV disc's Extras: Subtitles listing eng, eng (text), and fra (text), and Second subtitles listing only the PG track. With software presentation (`FLICK_PRESENTATION=software`), paused at 1.875 s: French's two lines, English's, nothing after Off, and French again, each within 1.5 s of the choice.
  - **Not right with GPU presentation on the locked screen.** With the default GPU presentation, overlay changes showed late. A key on a BD-J or HDMV menu showed only after a resize, and the text overlay showed a stale image: once a crop of the HDMV menu it replaced, once the previous dialog. libmpv's own `show-text` did the same with no Flick overlay on screen: each new message was drawn with the previous one's pixels. Reporting OpenGL's real version to libmpv instead of Flick's "3.2" changed nothing. Software presentation and every headless render showed each change at once. Earlier runs saw a DVD menu stay stale until a resize, so this predates this work. Whether an unlocked screen shows it is unknown.
- **VLC 3.0.24.** Run silently (`--aout=adummy`) with the same `JAVA_HOME`. It ships libbluray 1.4.1 linked into its plugin, with that version's jars and a TextST decoder module, and it ran the BD-J disc's Java: `FlickMenu` loaded and painted, and Right then Return played Extras. Its libbluray has no fontconfig ("BD-J font config support not compiled in"), so the Xlet's labels threw; the Xlet now draws its buttons first and catches that. VLC's own window, captured on the locked screen, showed the menu video and then Extras but never the BD-J graphics. On the HDMV disc, VLC listed only the PG track for Extras, even with `--sub-language=fra`, and its window at 0.625 s showed no text subtitle: on this disc VLC shows no TextST at all.
- **Packaging.** `scripts/package-macos.sh` copies the jars beside libbluray in `Contents/Frameworks`, built by `build-libbluray-jar.sh` or taken from `--bdj-classes`, under the name the bundled libbluray asks for, and `--verify` fails without them. A test bundle with jars beside a dylib, signed ad hoc as the script signs, passed `codesign --verify --deep --strict`, also from inside a DMG. The 0.1.2 app failed `--verify` on the missing jars, and passed that check once they were added; its libbluray then found them beside itself without `LIBBLURAY_CP` and ran the BD-J menu. `scripts/package-windows.ps1` builds them with `scripts/build-libbluray-jar.ps1` (or takes `-BdjClasses`) and puts them beside `libbluray-4.dll`; `flick --probe-disc-libraries` reports `bdj_classes`, which the Windows jobs now require to be in the package. The macOS and Windows jobs install Temurin 17 with `actions/setup-java@v6`. The Linux package recommends `libbluray-bdj`. ShellCheck and `bash -n` passed for the shell scripts, actionlint 1.7.12 for the three workflows, and PowerShell 7.4.6's parser for the three PowerShell scripts. **No package was built, and the Windows jar build and check run for the first time in CI.**
- **Static checks.** `cargo fmt --all -- --check` and `cargo clippy -p flick --features runtime-shaders --all-targets -- -D warnings` passed. With the stand-in C tools, so nothing is compiled for real, `cargo clippy -p flick --target x86_64-unknown-linux-gnu --all-targets -- -D warnings` and the same for `x86_64-pc-windows-msvc` passed. The new strings are in all 76 catalogs.
- **Not checked.** No commercial disc, drive, or encrypted disc; no TextST in a character set other than UTF-8 and UTF-16, no vertical text, no user styles, and no disc without fonts (Flick then shows no text); no BD-J disc with an idle menu over no video (Flick shows nothing until a playlist plays); no Java other than OpenJDK 17, and no Java found through `/usr/libexec/java_home` or the Windows registry; GPU presentation on an unlocked screen; no Windows or Linux run; no audible output; keys and clicks came through the driver; motion only as stills. Earlier test runs, before the scratch folders were set, left libbluray's default BD-J storage folders (`~/Library/bluray` and `~/Library/Caches/bluray`), which VLC uses too.

### Mirrored right-to-left window, PiP after the library, and CI check fixes on 2026-11-30

On the Mac mini (Apple M6, macOS 27.2, screen locked), an unbundled debug build (`--features runtime-shaders`) against the shipping 0.1.2 DMG's libmpv, with `FLICK_AUDIO=null` and throwaway settings. Windows were drawn by forcing frames from a temporary in-app driver kept out of the commit and captured by window id.

- **Backend tests and lint.** `cargo test -p flick --features runtime-shaders` passed 550 tests, with 41 opt-ins ignored, including `right_to_left_languages_mirror_the_layout` (Arabic, Hebrew, Persian, Urdu, Uyghur, and `ks-Arab` mirror; English, System, Swahili, Amharic, and `ca-ES-valencia` don't). `cargo fmt --all -- --check` and `cargo clippy -p flick --features runtime-shaders --all-targets -- -D warnings` passed.
- **Seen in the app, Arabic.** Library and Settings:
  - The sidebar is on the right, with the traffic lights at its top right, close button rightmost.
  - The search field's icon is on the right and ⌘K on the left.
  - The language grid and the theme cards run from the right, with each radio button to the right of its label.
- **Seen in the player, Arabic, paused 4K60 H.264 on AVFoundation:**
  - The back button sits at the top right and points right. The four toolbar buttons are at the top left.
  - The control bar stays left to right, as in English: volume, then play in the middle, then fullscreen, with elapsed time on the left and remaining time on the right, at the same pixel positions as in English (0:03 at x = 247).
  - The Info popover opens under its mirrored button, right-aligned. The Video and Sleep Timer panels open on the left, their button rows running from the right.
  - The English Video panel has the same indent before Flip and Mirror (space for the check mark), so that indent is mirrored correctly.
  - Picture in picture shows the video, and the main window's "Playing in picture in picture" placeholder reads right to left.
  - The video itself isn't mirrored.
- **Found and fixed: a black picture-in-picture window.** In English and Arabic alike, the following showed a black PiP window while the video played (`picture=false` at 20 s): open a video on AVFoundation, pause, go to Settings (which leaves the player, pausing and clearing its picture), resume from there, then open picture in picture. libmpv sends a fresh frame, but AVFoundation reports its first picture only once per file. Flick now asks whether AVPlayer's picture is still on its layer and shows it again in the player or picture in picture. After the fix, the same steps showed the color bars in the PiP window, playing (`picture=true`).
- **CI fixes, not yet rerun.** On `20ad9be`:
  - The Windows Direct3D 11 check failed before measuring: Windows PowerShell's `Get-Content -Raw` returns `$null` for Flick's still-empty log, and `.Contains` on it threw. Both Windows scripts now read an empty log as an empty string.
  - The Linux AT-SPI check listed the tree and found a `click` action on the Settings page tab, but Settings never opened in 30 s. The same path opened Settings through UI Automation on Windows, and libatspi doesn't cache without a main loop, so the check's view wasn't stale. The bridge now logs at debug level each action AT-SPI sends, and whether Flick ignored or performed it. The check turns that logging on and prints Flick's log, so the next run shows which side fails.
- **Not covered.** A real right-to-left macOS system language (the layout follows Flick's language setting); the library's context menus, which GPUI's `anchored` element places at the pointer (mirroring moves the menu and its container alike, so it should still open there, extending to the right as in English), weren't captured; Windows and Linux in a right-to-left language; screen readers reading the mirrored order.

### Video on the GPU on X11 on 2026-11-30

On X11, libmpv's OpenGL renderer now draws each frame into a texture shared with GPUI's Vulkan context, and GPUI paints that texture in the video area (`x11_video.rs`, GPUI patch item 7, and a vendored Blade). X11 can't put a window beneath GPUI's drawing, so this replaces the software renderer there. The render thread owns an EGL context on its own Xlib connection (GPUI's X11 client uses only XCB, and libmpv's `MPV_RENDER_PARAM_X11_DISPLAY` takes an Xlib `Display`). It imports each texture with `GL_EXT_memory_object_fd` into a framebuffer that libmpv draws into, and sends it to the player as a frame. The player paints the newest frame, so the interface repaints for each video frame with no copy or upload. Startup decides: a missing extension, different OpenGL and Vulkan devices or drivers (UUIDs), or a failed test import keeps the software renderer and logs why. All checks ran on the Apple M6 Mac mini (macOS 27.2, Rust 1.99.0). **Nothing here ran on Linux: no EGL context was made, no texture was imported, and no video played through this path.**

- **Design, and where it differs from the brief.**
  - Blade 0.7.1 is vendored (`vendor/blade-graphics`, see its `FLICK_PATCH.md`), because its public API can't make the texture. `TextureDesc::external` `unwrap()`s the allocation and the export. It picks the highest-numbered memory type allowed, never makes a dedicated allocation, and doesn't report the allocation size that `glImportMemoryFdEXT` needs. Blade exposes no raw Vulkan handles or device UUIDs. The vendored copy adds `Context::create_exported_texture` and `Context::device_uuids`, which first ask the driver whether it can export such an image.
  - Synchronization is a ring of up to five textures and `glFinish`, not semaphores. Blade can't wait on or signal an external semaphore, and llvmpipe has no `GL_EXT_semaphore_fd`. GL draws only into a texture GPUI no longer reads: no `Frame`, scene, or unfinished GPU frame holds a `SharedTextureRead` for it. GPUI's renderer keeps the last submitted frame's reads until the GPU has finished that frame. If every texture is still read after 50 ms, the frame is skipped and a warning is logged once. Both APIs use optimal tiling on a dedicated allocation, and Vulkan keeps the texture in `GENERAL` from creation on.
  - Textures are rounded up to multiples of 256 px. They grow at once and shrink only after the smaller size has held for a second, so resizing a window doesn't make textures every frame. libmpv draws the top-left part at the area's size, unflipped, and GPUI paints that part with `ObjectFit::Contain`, as the software image did.
  - EGL uses a surfaceless context where `EGL_KHR_surfaceless_context` exists, otherwise a 1×1 pbuffer. It tries OpenGL 3.2 core, then any OpenGL, then OpenGL ES 3. OpenGL ES 2 has no sized texture storage.
  - Picture in picture paints the same textures: its window renders the player's frame view and shares the Vulkan context. Wayland keeps its sub-surface and doesn't fall back to shared textures. `FLICK_PRESENTATION=software` keeps software on X11. Screenshots use libmpv's `screenshot-to-file`, and thumbnails use their own libmpv, so neither changed.
  - The log says `Presenting video through a shared GPU texture on X11` when the path starts. A fallback logs `GPU video presentation is unavailable; drawing in software` with the reason.
- **Mesa on the CI runner, from source.** Ubuntu 24.04's `mesa-vulkan-drivers` is 25.2.8 (`25.2.8-0ubuntu0.24.04.4`, noble-updates). In its source tarball from the Ubuntu archive:
  - `docs/features.txt` lists llvmpipe for `GL_EXT_memory_object` and `GL_EXT_memory_object_fd`, and lavapipe (`lvp`) for `VK_KHR_external_memory_fd`. llvmpipe isn't listed for `GL_EXT_semaphore_fd`, nor lavapipe for `VK_KHR_external_semaphore_fd`.
  - lavapipe allocates `OPAQUE_FD` memory with `allocate_memory_fd(…, dmabuf = false)`, even where `/dev/udmabuf` is usable. That is a memfd with llvmpipe's header (`"llvmpipe" MESA_GIT_SHA1`), which llvmpipe's `memobj_create_from_handle` imports through the same `import_memory_fd`.
  - Both drivers lay the texture out with `llvmpipe_texture_layout`. lavapipe takes its UUIDs from the same `pipe_screen` functions OpenGL uses: device `mesa25.2.8`, driver `llvmpipeUUID`.
  - So the runner's drivers can share memory, and the CI step fails on a fallback instead of only printing the reason.
- **GPUI patch.** The GPUI patch was checked with stand-in tools: `cargo clippy -p gpui --target x86_64-unknown-linux-gnu -- -D warnings` passed, using a stand-in C compiler and archiver (`CC_x86_64_unknown_linux_gnu`, `AR_…`) that write empty objects. Clippy only type-checks, so `ring` and `aws-lc-sys` need no real cross compiler. GPUI's `#![allow(warnings, clippy::all)]` was lifted for one run: the only warnings were two existing ones in `taffy.rs`, none in the patched files. naga 25.0.1, Blade's version, parsed and validated `shaders.wgsl` with Blade's flags. `vs_shared_texture` uses `globals` and `shared_locals`, and `fs_shared_texture` uses `shared_locals`, `t_shared`, and `s_shared`, which are exactly `ShaderSharedTextureData`'s fields. `shared_locals` is 48 bytes, the size of the Rust struct, and both entry points compile to SPIR-V. macOS and Windows compile none of the patch.
- **Flick for Linux and Windows, linted for real.** With the same stand-in C tools, `cargo clippy -p flick --target x86_64-unknown-linux-gnu --all-targets -- -D warnings` and the same for `x86_64-pc-windows-msvc` passed on the whole crate, so no harness crate was needed. An unused variable injected into `x11_video.rs` failed the Linux run. The Linux run compiles `x11_video`'s unit tests: texture rounding, `Send + Sync` for `TextureLayer`, `Frame`, and `VideoLayer`, and the UUID formatting. None of them ran.
- **Backend and unit tests (macOS).** `CARGO_INCREMENTAL=0 FLICK_AUDIO=null cargo test -p flick --features runtime-shaders` passed 549 tests with 41 opt-ins ignored. The opt-in real-libmpv tests ran silently with IINA's libmpv (`FLICK_AUDIO=null`) on generated fixtures:
  - `real_gpu_presentation_shows_upright_frames_on_the_layer` passed with a red-over-blue clip that has a small moving box. It covers the render code this change generalizes. A first try with a static clip failed its "new surface" check, because the picture never changed.
  - 16 more passed, among them playback, the render thread's tagged frames, presentation targets, rotation, subtitle shadows, and audio effects.
  - `real_first_picture_is_detected_without_the_update_flag` failed with "Audio claimed a picture" for the generated AAC tone. It fails the same way on the base commit without this change, so the fixture is the cause.
- **Desktop build and static checks (macOS).** These passed: `cargo build -p flick --features runtime-shaders --bin flick`, `cargo clippy -p flick --features runtime-shaders --all-targets -- -D warnings`, `cargo fmt --all -- --check`, and `git diff --check`. The debug build, started on a throwaway profile with `FLICK_AUDIO=null` and `FLICK_ENGINE=mpv`, logged `Presenting video on the GPU` and its first presentation after 565 ms, then was stopped. It was not looked at.
- **CI step, checked but not run.** "Present the test video through a shared GPU texture on X11" in the Linux job of `package-windows-linux.yml` does the following:
  - It starts Xvfb (1280×800×24) and runs the installed Flick on a throwaway profile, with `FLICK_AUDIO=null`, `LIBGL_ALWAYS_SOFTWARE=1`, and lavapipe as the only Vulkan driver.
  - It takes three root-window screenshots with ImageMagick's `import`: the first picture, playback, and the controls with the pointer moved over the window by `xdotool`. It also saves the video's own frame at 6 s as `reference.png`. These and the logs are uploaded as `linux-x11-gpu-video`.
  - It fails if Flick's log has anything matching `in software` (printing the reason), or lacks `Presenting video through a shared GPU texture on X11`, `First video presentation submitted`, or `Presented video frames on the GPU`. Skipped frames only warn.
  - actionlint 1.7.12 (with shellcheck 0.11.0) passed. Run against made-up logs, the checks passed an X11 GPU log, failed a software-fallback log and a Wayland log, and only warned on skipped frames.
  - **The step runs for the first time when the branch is pushed.** On pull requests it fails the job; elsewhere it only warns.
- **What CI's screenshots must show.**
  - `2-playing.png` must show the testsrc2 pattern inside Flick's window, matching `reference.png`: the same colors (not red and blue swapped, not washed out or too dark), upright, with the clock's digits reading left to right.
  - It must not be black, magenta, noise, or a stale frame. `1-first-picture.png` and `2-playing.png` should show different clock times.
  - It must not be squashed or offset: the picture should fill the video area, letterboxed only if the shapes differ.
  - In `3-controls.png`, the player's controls should draw over the video.
- **In the desktop app on Linux.** Nothing ran. Not tried: VAAPI zero-copy on Intel or AMD, NVIDIA's driver, a real X server with a compositor, resizing, fullscreen, picture in picture on X11, scaled displays, and power use against VLC.
### Disc audio and subtitle streams, and Windows disc libraries, on 2026-11-30

On the Mac mini (Apple M6, macOS 27.2, screen locked, sound output muted throughout), branch `t3/implement-bluray-brief`. Debug builds with `runtime-shaders` and `CARGO_INCREMENTAL=0`; libmpv 0.42.0 and libbluray 1.5.0 from the 0.1.2 DMG's Frameworks (`/tmp/flick-dmg/fw`); Homebrew's libdvdnav 7.0.0 and libdvdread 7.1.1; `FLICK_AUDIO=null`. Audio was never heard: which audio stream plays was read from libmpv (`current-tracks/audio/src-id`), not listened to.

- **Fixtures.** `scripts/make-test-bluray.py` (FFmpeg 7.0 from `~/.local/bin`) now writes two AC-3 streams, English on PID 0x1100 and Japanese on 0x1101 an octave higher, and a PG subtitle stream on 0x1200 ("Disc subtitles" on a cyan box, a display set after each keyframe, once a second). The menu has two more buttons: Audio 2, whose HDMV SetStream command chooses audio stream 2 and stays on the menu, and Subtitles, which turns PG stream 1 on and plays title 1. `scripts/make-test-dvd.sh` (dvdauthor and spumux 0.7.2) gives each title English and Japanese AC-3 streams and title 1 an English subpicture stream that isn't forced: yellow text on a black box, one line a second from 0.5 s. A fourth menu button, Audio 2, runs `audio=1; subtitle=64; jump title 1;`. Both scripts also wrote ISOs with `hdiutil`.
- **VLC 3.0.24 as the oracle.** Driven over its `rc` interface with `--aout=adummy --vout=dummy`, VLC played the Blu-ray's menu with English (4352, 0x1100) and no subtitles, switched to Japanese (4353) on Audio 2, and played title 1 with the English PG track (4608) on after Subtitles. On the DVD, Audio 2 played title 1 with Japanese (48513, 0xbd81) and the English subpicture stream (48416, 0xbd20) on. Flick chose the same streams in every case below.
- **ABI.** A C probe against libbluray 1.5.0's `bluray.h` printed a 104-byte `BLURAY_CLIP_INFO` with `audio_streams` at 24 and `pg_streams` at 32, and a 16-byte `BLURAY_STREAM_INFO` with `lang` at 4 and `pid` at 8, as the Rust assertions say. libbluray's ChangeLog dates the four HDR bytes and the chapter name to 1.5.0, so 1.0–1.4 are read with 12-byte streams and 96-byte clips; a unit test reads PIDs and languages at both strides. No libbluray older than 1.5.0 was run.
- **Backend tests.** `cargo test -p flick --features runtime-shaders` passed 551 tests, with 45 opt-ins ignored. `cargo clippy -p flick --features runtime-shaders --all-targets -- -D warnings` and `cargo fmt --all -- --check` passed.
- **Real tests.** `FLICK_TEST_BLURAY=… FLICK_TEST_DVD=… cargo test -p flick --features runtime-shaders -- --ignored --test-threads=1 real_bluray real_dvd`, with `DYLD_LIBRARY_PATH` and `FLICK_MPV_LIBRARY` pointing at the DMG's libmpv, passed ten tests for the folders and again for the ISOs. The new ones:
  - Blu-ray navigator: English by default with the English subtitles off (libbluray leaves them off when the audio is in their language); Audio 2 published stream 2 as PID 0x1101 while the menu stayed; Subtitles played title 1 with PG stream 1 on as 0x1200. Flick's choices (English, subtitles off, subtitles on) went to `bd_select_stream`, and libbluray's events reported them back.
  - Blu-ray with libmpv: libmpv's `current-tracks/audio/src-id` went from 4352 to 4353 on the menu, and title 1 played with audio 4353 and subtitle 4608, the cyan subtitle box in the rendered frame, and the track in Flick's list as source 0x1200. Flick's tracks were named from the playlist's stream table (eng, jpn, eng). English and subtitles-off chosen as Flick's menu does reached libbluray, and a later stream event didn't turn the subtitles back on.
  - DVD navigator: Audio 2 played title 1 with physical audio stream 1 and subpicture stream 0 shown, with the disc's languages (en and ja, en). Subtitles off, English, and subtitles on went to libdvdnav (`dvdnav_set_active_stream`, `dvdnav_toggle_spu_stream`), whose own events agreed.
  - DVD with libmpv: title 1 played AC-3 0x81 with Flick's subpicture overlay in the rendered frame (the box's pixels checked). Flick's list had one subtitle track, English, selected, and the audio tracks named en and ja from the disc. With subtitles off, no frame for the next 1.2 s of playback showed the subtitle; turned back on, it showed again. English (0x80) stayed chosen.
- **Pictures inspected** (`FLICK_TEST_BLURAY_PICTURES`, `FLICK_TEST_DVD_PICTURES`): the Blu-ray title with "Disc subtitles" in the 800 × 600 render and in libmpv's `subtitles` screenshot, and without it after subtitles off; the DVD title with "DVD subtitles" in the render and in libmpv's `window` screenshot, without it at 2.503 s (inside a subtitle line) after Off, and with that same line at 2.636 s after On.
- **Bugs found and fixed.** (1) Turning DVD subtitles off in Flick's menu left the lines Flick had already decoded ahead of playback on screen, here from 1.5 to 2.4 s. Flick now decodes the chosen subpicture stream whether or not it is shown and decides when each picture is displayed, so the viewer's Off and On act on what is queued at once; the disc's own commands still take effect where they are read. (2) libmpv listed a third audio track on PID 0x1FFF, the null packets that pad the disc's aligned units; Flick drops it. (3) Blu-ray tracks had no languages, since a transport stream names none; Flick now takes them from the disc. (4) A DVD's subpicture streams appeared under Second subtitles, where choosing one did nothing; they no longer do.
- **In the app.** The unbundled debug build ran with a throwaway settings file, data folder and download folder, in a 1100 × 740 (then 1100 × 1000) window, Mac style, dark scheme, GPU video presentation, `FLICK_AUDIO=null`, volume 0 and muted. The screen was locked, so a temporary driver (removed before committing) forced frames and stood in for input: `open_disc` for File → Open Disc, `window.dispatch_keystroke` for the arrow keys and Return (Flick's own key handler received them), `menu = Tracks` for the Audio & subtitles button, and `property("sid", …)` for the panel's subtitle rows. Window captures (`screencapture -x -o -l`) showed:
  - DVD: the menu with its four buttons; Down and Return on Audio 2 playing title 1 with the yellow-on-black subtitle; the panel listing audio en and ja with ja checked and subtitles en checked; the subtitle gone at 2.336 s after Off, inside a line; back at 3.237 s after choosing en.
  - Blu-ray: Audio 2 then Subtitles playing title 1 with "Disc subtitles"; the panel listing audio eng and jpn with jpn checked, and subtitles eng checked; Off logged `Blu-ray stream chosen kind=1 number=1 enable=0 status=1` and the subtitle went.
  - Two things seen only here. After title 1 ended and the DVD returned to its menu, the window kept a stale picture (Audio 2 in its activated color, with the last subtitle drawn over the menu) until a resize forced a redraw, after which the menu was right; the headless libmpv test of the same sequence rendered the menu correctly. A locked screen stops the display link, so whether an unlocked one shows this for more than a frame is unknown. And the subtitles a Blu-ray turns on as a title starts appeared about a second in: libmpv keeps only packets it reads after the track is chosen, and the fixture has a display set once a second.
- **Windows package.** MSYS2's MINGW64 index no longer lists libdvdnav or libdvdread, so the package takes MSYS2's UCRT64 builds, which also share Flick's MSVC C runtime: libdvdnav 7.0.0, libdvdread 7.1.1, libdvdcss 1.6.0 and libbluray 1.5.0. Their DLL imports, followed with `llvm-objdump -p`, need 16 more: libxml2, libiconv, zlib, FreeType, brotli, bzip2, libpng, HarfBuzz, GLib, graphite2, PCRE2, gettext's libintl, libgcc, libstdc++ and winpthreads. Every other import is a Windows system DLL. libdvdread links libdvdcss directly, so it ships too, as in VLC's package. `scripts/fetch-windows-disc-libraries.ps1`, which `package-windows.ps1` calls, pins each package by SHA-256, unpacks it with `zstd` and Windows' own `tar.exe`, and copies the DLLs beside `flick.exe` and each license into `licenses\`. NOTICE.txt lists them with their source. Run here under PowerShell 7.4.6 for macOS, the script downloaded all 19 packages, matched every checksum, and produced the 20 DLLs and 19 license folders; with one checksum altered it stopped with "checksum mismatch". `flick --probe-disc-libraries` printed `{"libdvdnav":{"loaded":true,"version":"7.0.0",…},"libbluray":{"loaded":true,"version":"1.5.0",…}}`. The new workflow step's PowerShell, run here on that output with Homebrew's folder standing in for the package's, passed, and failed on a library loaded from another folder and on one that didn't load. `actionlint` 1.7.12 passed both workflows, and PowerShell's parser passed both scripts. **No Windows build ran here: the download, the packaging and the check that Flick loads both libraries from the unzipped package run for the first time in CI when the branch is pushed.**
- **Not checked.** No commercial disc, drive, or encrypted disc; no BD-J (VLC for macOS runs BD-J menus when a Java runtime is installed, and none is); no TextST text subtitles, which libmpv's FFmpeg can't decode; no libbluray before 1.5.0 or libdvdnav before 7.0.0; no Windows or Linux run; no audible output; keys and clicks came through the driver, not a keyboard or mouse; motion was seen only as stills.
### Nine more languages on 2026-11-30

On the Mac mini (Apple M6, macOS 27.2, screen locked), branch `t3/nine-languages`.

- Catalogs: Claude drafted `ast`, `an`, `co`, `fur`, `wa`, `ca-ES-valencia`, `mai`, `brx`, and `ks` (`apps/desktop/locales/<tag>.json`) one language at a time from the English keys, with Spanish, Italian, French, Hindi, and Urdu as terminology references. Valencian started from `ca.json` with AVL forms (este, eixir, vore, -ix and -isca verbs, Valencian subjunctives and imperfect subjunctives, meua and seua, ací), and about 420 of its 1,369 lines were then rewritten by hand, partly because `ca.json` has mistakes of its own that weren't carried over ("Right" as "D'acord", "This Mac" as "Això Mac", the mpv options in an example translated, "Bookmark at {0}" as adding to favorites). Before the Rust test ran on each, a script checked it: every key, the same placeholders, nothing empty, no stray letters from another script. No native speaker has reviewed them; Walloon and Bodo are the least certain.
- Backend: `cargo test -p flick --features runtime-shaders` passed, 552 tests and 41 ignored. That includes `catalogs_cover_the_source_and_have_matching_placeholders` for all 85 catalogs and three tests for the WIP matching: `matches_the_regional_languages_vlc_has` (`ast`, `an_ES.UTF-8`, `co-FR`, `fur-IT`, `wa_BE.UTF-8`, `brx-IN`, `mai-NP`, `ks`, `ks-Arab-IN`, `ks_IN.UTF-8`, and Kashmiri in Devanagari passed over), `tells_valencian_from_catalan` (`ca-ES-valencia`, `ca-valencia`, `ca-ES@valencia`, and `ca_ES.UTF-8@valencia` against `ca`, `ca-ES`, and `ca-AD`), and `disc_menus_use_a_two_letter_code`. In one earlier full run `remote_serve::tests::stopping_the_server_closes_its_code` failed once: after stopping, something still answered on the old port, most likely another test that had taken it. It passed alone five times and in the full rerun. `cargo clippy -p flick --features runtime-shaders --all-targets -- -D warnings` and `cargo fmt --all -- --check` passed.
- GPUI: `test_is_word_char`, now with Maithili, Kashmiri, and Kashmiri's letters beyond Urdu (U+0620, U+0654–U+0656, U+065F, U+0672, U+0673, U+06C4, U+06C5, U+06D0), and the new `detects_right_to_left_scripts` passed compiled on their own with `rustc --test`; `cargo test` doesn't run the vendored crate.
- Fonts: for every character in the three non-Latin catalogs, a Swift check asked CoreText which font it falls back to from the system UI font and whether that font has the glyph. Kashmiri, those ten letters included, is all in SF Arabic; Maithili and Bodo are in SF Devanagari, with the danda from SF Bangla. Nothing is missing on macOS. Windows and Linux fonts weren't checked.
- Desktop: a `runtime-shaders` debug build with IINA's libmpv, the macOS style, dark scheme, a throwaway profile with two test videos, and a temporary uncommitted driver standing in for clicks (`show_page` for Settings, Home, and Downloads, `window.resize`, the page scroll handle's `set_offset`). Captured Settings › Appearance › Language at 1100×740 in Kashmiri, Maithili, and Bodo, and Home and Downloads in Kashmiri and Maithili (Downloads in Bodo too). Kashmiri was also captured at 760×500: Settings scrolled to its long notes, Downloads, and the first-run setup. Every script drew, the new names are in the list, and there were no missing-glyph boxes and no clipped labels. Devanagari conjuncts and vowel signs join. The window isn't mirrored; another change handles that.
- Seen in Kashmiri: a line that starts with a Kashmiri word reads right to left (its first words at the right end, the final stop and a button label's "…" at the left). The 760-wide "Output channels" note wrapped between words with its start on the first line, through GPUI's reading-order patch. A line that starts with a Latin word ("Flick", "TV", "Blu-ray", "Dolby") gets a left-to-right base direction from CoreText's first strong letter, so that word sits at the left end. That holds for every right-to-left catalog: 82 such strings in Kashmiri, 89 in Urdu, 23 in Persian, 11 in Arabic. Setting the base direction from the interface language would fix them all.
- VLC count: in VLC 3.0.24's `vlc.mo` files, the most complete catalogs have 6,214 messages. 36 files have at least 90% of that, 52 at least 75%, and 68 at least half. Flick now has every language in those 68, with VLC's `bn` and `bn_IN` both counting as Bengali, plus English and 18 that VLC hasn't half translated: 86.
- Not done: review by native speakers, real clicks (the driver stood in), a shipping build without `runtime-shaders`, and anything on Windows or Linux.

### Flick for Android on 2026-11-30

All checks ran on the Apple M6 Mac mini (macOS 27.2) with Homebrew's JDK 17.0.21.1, Gradle 9.9.3, Android Gradle Plugin 9.5.3, Kotlin 2.4.21, Compose BOM 2026.11.01, and Media3 1.11.1. The app compiles against Android 17 (API 37.2) and targets API 37. Every video used was generated with silent audio (`anullsrc`). The emulator ran with `-no-audio`, the app was started muted through a debug-only extra, and the Mac's output stayed muted.

- **Backend fixtures.** `CARGO_INCREMENTAL=0 cargo run -p flick-serve -- --help` built the server from an APFS clone of the existing Rust debug cache. The server ran on `127.0.0.1` with a generated H.264/AAC episode, its SRT sidecar, and a generated MKV film with two AAC tracks (English "Main", French "Commentary") and an embedded SRT track. FFmpeg selected `h264_videotoolbox` for the tiers. The fixtures are the real hello, library, pairing (success, wrong code, closed), unauthorized, progress, sidecar, and extracted WebVTT responses, with the token and port replaced. Transfers were off.
- **JVM unit tests.** `./gradlew :app:testDebugUnitTest` passed 20 tests in 4 classes. They cover decoding the captured responses, pairing with ASCII digits only and without a token, and errors from captured 403, 404, 401, 429, and 500 responses. They also cover other protocol versions, malformed replies, pairing-string checks, an unreachable port, a 302 that is not followed, progress upload, the media client adding the token only for its own server, address parsing (IPv6, bad ports, paths, user info, queries), escaped media and HLS URLs with `?audio=`, subtitle parsing (SRT, WebVTT, ASS, MicroDVD, Windows-1252, UTF-16), and the resume-position rule. Breaking one expected header made the suite fail, which shows the assertions run.
- **Builds and static checks.** `:app:assembleDebug` (18 MB APK), `:app:assembleDebugAndroidTest`, and a minified `:app:assembleRelease` (2.6 MB unsigned) passed. `:app:lintDebug` reports no issues. It first found two errors (a byte-order-mark character inside `Subtitles.kt`, and a string read through `LocalContext`) and an unused pair of Picture in Picture icons that the PiP actions should have used; all were fixed. `actionlint` 1.7.12 passed the new `android.yml`. **That workflow runs for the first time when the branch is pushed.** The release-signing commands in `RELEASING.md` (`zipalign -P 16`, `apksigner sign` and `verify`, `-PflickVersionName/-PflickVersionCode`) were run with the debug keystore and gave a signed 9.8.7 (90807) APK.
- **Emulator.** A headless Android 17 (API 37) emulator, 37.3.10, used the AOSP `default` arm64 image (825 MB) rather than `google_apis` (2 GB), for disk space. The app needs no Play services. The emulator rejected a pre-made empty data disk; it booted once it created its own. Two emulator issues needed workarounds. Its simulated Wi-Fi does not reach the host's loopback, so Wi-Fi was turned off (`svc wifi disable`) and 10.0.2.2 went over the emulated cellular network. Its host-backed H.264 decoder (`c2.goldfish.h264.decoder`) failed mid-stream, so it ran with `-feature -HardwareDecoder` and used Android's software decoder. The app now also enables Media3's decoder fallback, which covers decoders that fail to start, not this mid-stream failure.
- **Found on the emulator: Android 17's local network permission.** Pairing first failed with "Could not reach the server" after the 12-second timeout. Requests never reached the server, although the shell could reach it. Apps targeting API 37 need the runtime `ACCESS_LOCAL_NETWORK` permission to reach private addresses. With the permission granted through `pm grant`, pairing worked. Flick now declares the permission and asks for it when **Pair** is tapped. A failure while it is missing names the permission and offers **Allow Access**. After revoking the permission, tapping Pair showed the system prompt. Allow continued the same pairing into the library. The denial path and its **Allow Access** button were not exercised.
- **Interactive playback in the emulator (instrumented).** `PlaybackTest` passed all three tests on the final build: `adb shell am instrument` with `-e flickAddress 10.0.2.2:PORT -e flickCode CODE`. It pairs with a fresh six-digit code and finds the episode under its show with "Season 1, Episode 2". It plays Original until ExoPlayer reports playing, then picks the SRT under **Server subtitles**, and the caption appears. It switches to 480p, which plays past the switch point with the subtitle still selected. It closes back to the list. It opens the MKV, switches to 720p, and picks **Commentary**, so the player loads `…/720p/index.m3u8?audio=1` and plays. It opens the local video, closes it with a saved position over 2 s, and reopens it at that position. Inspected screenshots show moving test-pattern frames at Original (16.07 s, then 20.40 s at 480p), the sidecar caption in the video frame in the system caption style, the 480p and 720p labels, and the audio button, which appears only for a transcode tier with two audio tracks. Earlier runs caught two mistakes in the test, not the app: resuming from the server's saved position put playback past the caption's end. One screenshot showed the subtitle menu still open; by hand with the real clock it closes after a choice, so this was the compose test clock.
- **Checked by hand with `adb` in the emulator.** **Add Videos** opened the system file picker (DocumentsUI). Picking a pushed MP4 listed it with a frame from `MediaMetadataRetriever` as its thumbnail. Android reported the read grant as persisted. A `VIEW` intent for the MediaStore URI played the video titled from its display name, and the package manager listed Flick next to Gallery for `video/mp4`. Pressing Home during playback moved Flick into a pinned 16:9 window. Two crops of it 3 s apart differed and showed 8.23 s, so playback continued in Picture in Picture. Reopening Flick restored the full player with its bar. Home from the library made no pinned window. After the source rect hint was added, PiP still entered without errors in logcat. The server's progress file then held the episode as finished at revision 23 and the film at 7.375 s, matching the app's acknowledged copies. `pairings.xml` held only ciphertext keyed by server id. The minified release APK, signed with the debug key and installed over the debug build, loaded the library and played the MKV at Original. That confirms R8 kept the JSON models. Media3's own menus there listed the MKV's embedded English subtitle and both audio tracks ("English, Stereo", "French, Mono"). The embedded caption was not captured on screen because the video had ended. One cold library load failed with "Could not reach the server" and loaded on **Retry**. Three later cold opens loaded at once.
- **Not covered.** Physical phones and tablets; Android 8 to 11 and their Picture in Picture path (`onUserLeaveHint`); tapping the PiP play and pause action; Android TV, which is declared but untried; servers on a real LAN or tailnet, since all remote traffic was loopback through 10.0.2.2; posters (the fixture server had none); ASS and MicroDVD sidecars in the app (unit tests only); dark theme, tablet and landscape layouts with the navigation rail, rotation during playback, and TalkBack; and the CI workflow itself. Screenshots and the generated media are under `build/android-verification` in the verification worktree.

### PGS, VobSub, and styled ASS on AVFoundation on 2026-11-30

On the Mac mini (Apple M6, macOS 27.2, screen locked), branch `t3/bitmap-subs`. Other agents' builds, browsers and players ran on the same Mac throughout, so CPU figures below are medians of repeated runs with that noted.

- **Backend tests.** With `CARGO_INCREMENTAL=0`, `cargo test -p flick --features runtime-shaders` passed 521 tests, with 34 opt-ins ignored. The new tests cover PGS run-length forms, fragmented objects, window clipping, epoch resets, timed clears and one image per object of a display set; BT.601 and BT.709 palettes; VobSub through the DVD subpicture decoder with the IDX palette and DVD alpha; ASS events in Matroska blocks, promoted from plain text when an event carries overrides; zlib-compressed and header-stripped PGS tracks in a Matroska file the test writes, with other content encodings refused; libass mask compositing (clipping, stride, alpha, separate images for separate rows); where bitmaps go (Blu-ray planes fit to the picture's height and centered, DVD planes stretched, `sub-pos` raising lower images, `sub-scale` about each image's center); and restyled ASS going to libmpv. The opt-ins `reads_fate_sup` (FFmpeg's FATE sample `sub/pgs_sub.sup`, 49,382 bytes, read only by `ffprobe` and Flick's parser), `reads_bitmap_and_styled_mkv_fixtures` (the fixtures below, with the shipping libass) and `generated_mkv_extracts_default_and_secondary_tracks` passed with `FLICK_MPV_LIBRARY` set, so libass loaded from beside the DMG's libmpv, and without `DYLD_LIBRARY_PATH`, which would make Homebrew's FFmpeg load the DMG's libraries.
- **Fixtures.** FFmpeg 9.1 muxed a 60-second 1920×1080 30 fps H.264 clip with silent AAC and an SRT second track into three MKVs: PGS from a small test encoder (FFmpeg has no PGS encoder), VobSub from a generated MPEG-PS `.sub` and `.idx` (FFmpeg cannot encode DVD subtitles from text), and an ASS script with two styles, `\pos`, `\move`, `\kf` karaoke, colors and an attached font. Also a 1920×800 crop carrying the 1920×1080 PGS plane, as cropped Blu-ray encodes do; an ASS track naming FCMetro34, a font inside iMovie that macOS does not have installed, with and without the font attached; and the `.sup`, `.idx`/`.sub` and `.ass` files beside an MP4 of the clip. mkvmerge was not installed, so zlib-compressed and header-stripped tracks were checked by the unit test alone, not in the app, and Blu-ray graphics on SD video only by the placement test.
- **Desktop build and lint.** `cargo fmt --all -- --check`, `cargo clippy -p flick --features runtime-shaders --all-targets -- -D warnings`, and `cargo build -p flick --features runtime-shaders` passed with `CARGO_INCREMENTAL=0`. The build and the subtitle unit tests also passed at each of the two earlier code commits, which warn about unused code until the third uses it.
- **Playback in the app.** An unbundled build used the shipping 0.1.2 DMG's libmpv and libass through `DYLD_LIBRARY_PATH` and `FLICK_MPV_LIBRARY`, `FLICK_AUDIO=null`, volume 0 and mute in throwaway settings, and throwaway data. A temporary driver, not committed, forced redraws on the locked session and sent player commands; a Swift window lister gave IDs to `screencapture -x -o -l`. The log showed `Playing a local file engine="AVFoundation"` and no handover for all of the fixtures above. Each was compared with `FLICK_ENGINE=mpv` at the same moment, measuring the subtitle's bounding box in the captures:
  - PGS: (568, 512)–(703, 567) on both with the controls showing, the same 3,072 glyph pixels when GPUI drew the bitmap and 2,816 once Core Animation did, which filters the edges differently; (568, 635)–(703, 689) against (568, 635)–(703, 690) with the controls hidden; at 1.5× size, (532, 498)–(735, 581) on both.
  - The cropped encode: (587, 483)–(686, 523) against libmpv's (588, 482)–(687, 523), the plane fit to the picture's height and centered rather than squashed.
  - VobSub: (513, 509)–(759, 549) against (513, 509)–(759, 548).
  - ASS at 4.0 and 4.5 s: the `\pos` line identical on both, (795, 257)–(1045, 292) with 827 glyph pixels; the `\move` line and the karaoke sweep at the same places and progress; at 1.5× only the unpositioned karaoke line grew, on both.
  - The attached FCMetro34 drew on both engines, and both fell back to Arial without the attachment.
  - libmpv shows nothing after a paused seek past a bitmap cue's start, so those comparisons paused after playing into a cue.
- **Tracks, delay and fallback.** Captures showed the PGS cue clear between display sets, absent at 0.5 s and present at 2 s with +1.5 s of delay, with the SRT track as secondary text, both tracks off, the SRT switched in as primary, and PGS back, all without a handover. Picture in Picture showed PGS and ASS, and the main window had them again afterwards, re-rendered at its size. With **Restyle styled subtitles** on, the ASS MKV moved to libmpv as it opened (`Styled subtitles in the user's style require libmpv`) and the PGS MKV stayed on AVFoundation. The video wall shows no subtitles, as for text. libass's messages went to Flick's log instead of standard error, which had six `[ass]` lines per run before.
- **CPU.** `ps -o time=` sampled Flick, the `VTDecoderXPCService` instance that started with it, and WindowServer over 20 s after an 8 s warm-up with the controls hidden, and WindowServer's own rate over the 10 s before each run is subtracted. The driver forced a redraw every 16 ms, as a display link would. Flick was this branch's debug build with the `flick` and `gpui` crates at opt-level 3 (`--config 'profile.dev.package.flick.opt-level=3'`), in about 1280 × 800 windows. VLC 3.0.24 from the notarized DMG ran with `--aout=adummy` and `--zoom=0.667`; its HTTP interface reported about 29 pictures shown a second and none lost. Other agents' compilers, browsers and players ran throughout and moved single runs by up to about 6 points, so these are medians:

| 1080p30 H.264 MKV | Player | Decoder service | WindowServer added | Runs |
| --- | ---: | ---: | ---: | ---: |
| PGS, Flick on AVFoundation | 3.40% | 1.15% | 1.36 | 3 |
| PGS, Flick on libmpv | 5.95% | 2.65% | 1.51 | 3 |
| PGS, VLC 3.0.24 | 4.25% | 2.75% | 13.75 | 3 |
| Animated ASS, Flick on AVFoundation | 7.12% | 1.00% | 1.63 | 8 |
| Animated ASS, Flick on libmpv | 7.22% | 2.62% | 1.38 | 8 |
| Animated ASS, VLC 3.0.24 | 15.60% | 3.30% | 12.15 | 3 |

Before two fixes, animated ASS on AVFoundation measured 10.4% over three runs: the UI tick and the animation timer both re-rendered it, and compositing blended every mask pixel. Now an animated frame is drawn at most once in 20 ms, and empty and opaque mask pixels skip blending. A sample profile then put the compositing at about a fifth of Flick's busy time. In the same three-run set, a temporary build that also repainted the GPUI window for every bitmap change, as drawing bitmaps through GPUI would, measured 10.8% and +1.3 points of WindowServer against the layers' 10.4% and +0.85. That is within the noise, so the layers stay for leaving GPUI's window alone rather than for a measured saving. An earlier single run of the GPUI overlay with WindowServer at 18.8% did not reproduce once runs had a baseline.

### Blu-ray menus on 2026-11-30

On the Mac mini (Apple M6, macOS 27.2, screen locked), branch `t3/implement-bluray-brief`, debug builds with `runtime-shaders` and `CARGO_INCREMENTAL=0`, libmpv 0.42.0 and libbluray 1.5.0 from the 0.1.2 DMG's Frameworks (`/tmp/flick-dmg/fw`), `FLICK_AUDIO=null`.

- **Fixture.** No free tool authors HDMV menus, so `scripts/make-test-bluray.py` writes the BDMV files from the specification as libbluray 1.5.0's parsers read them: `index.bdmv`, four HDMV movie objects, three playlists, clip information with EP maps, and BDAV streams. FFmpeg 7.0 (the static build in `~/.local/bin`, passed as `FFMPEG`; Homebrew's FFmpeg 9.1 has no `drawtext`) encoded 1080p24 H.264 and AC-3. The script adds the TP_extra_header, a PAT and PMT before each keyframe, and an Interactive Graphics stream on PID 0x1400 that it writes itself: an always-on menu page with Play, Chapter 2, and Extras buttons and their normal, selected, and activated objects, and a pop-up page on title 1. The streams total 288 KiB; `hdiutil makehybrid -udf` made a 1.5 MB ISO.
- **libbluray as the oracle.** A throwaway C probe against Homebrew's libbluray 1.5.0 reported First Play and Top Menu supported, two HDMV titles, no BD-J, the IG stream in playlists 0 and 1, and chapters at 0 and 2 s. `bd_play` drew three buttons (three `BD_OVERLAY_DRAW` and a `FLUSH` on the IG plane), raised `BD_EVENT_MENU` 1, and held at `BD_EVENT_STILL_TIME` 0. Right and Enter played title 1 from chapter 2 (`BD_EVENT_SEEK`, `BD_EVENT_CHAPTER` 2), and the end of the title returned to the Top Menu. Title 1 from its start raised `BD_EVENT_POPUP` 1. The ISO behaved the same through libudfread. VLC 3.0.24, with dummy audio and video, logged "First play: 1, Top menu: 1, HDMV Titles: 2, BD-J Titles: 0", initialized its overlay, and held the infinite still.
- **Backend tests.** `cargo test -p flick --features runtime-shaders` passed 530 tests with 35 ignored. New unit tests cover run-length decoding with and without end-of-line runs, BT.709 conversion, FLUSH, WIPE, HIDE, CLEAR and CLOSE, clipping, compositing IG over PG, scaling onto a letterboxed picture, pointer mapping, language codes, chapters by position, and libbluray's struct sizes and offsets, which a C probe printed from the 1.5.0 headers. `cargo clippy -p flick --features runtime-shaders --all-targets -- -D warnings` and `cargo fmt --all -- --check` passed.
- **Real tests.** `FLICK_TEST_BLURAY=… FLICK_TEST_BLURAY_PICTURES=… cargo test -p flick --features runtime-shaders real_bluray -- --ignored --test-threads=1` passed three tests for the folder and again for the ISO. The navigator test checked the menu's three buttons by their outline colors, moved to Chapter 2, pressed it, and got title 1 from 1.997 s, chapter 2 of 2. At the end of the title the disc returned to its Top Menu. It then played title 1 from its start, showed the pop-up, chose Extras (title 2), ran the Top Menu, title, and chapter commands, and hovered and clicked Extras with the pointer. The libmpv test rendered the composited menu at 800 × 600, moved with keys and the pointer, showed the activated color, played title 1 from 2 s with a 4 s duration and two chapters, and returned to the menu. The actor test checked that the view stays published across the menu-to-title switch and that each segment is a new frame generation. The DVD real tests still passed three of three on a freshly generated DVD fixture.
- **Pictures inspected.** From the libmpv test, in `target/bluray-pictures`: the letterboxed menu with Play outlined in yellow, then Chapter 2 and Extras selected, Chapter 2 in green when pressed, and title 1 whose own clock read 00:00:02.250. libmpv's `window` screenshot stretched the video to 800 × 600 while the overlay kept its letterboxed place; its `video` screenshot has no overlay, as expected.
- **One stream or segments.** Fed as one continuous file (menu, title 1 from chapter 2, menu again), libmpv held the last menu picture through the 1.04 s timestamp gap before the title, counted the title as 2.0–3.9 s, jumped to 0 when the menu's timestamps restarted, and reported a 4 s duration for the whole. It also can't drop what it has buffered when the viewer jumps. So Flick starts a libmpv demuxer per playlist, seek, and non-seamless clip, as it does for DVDs.
- **In the app.** The unbundled debug build ran with a throwaway `FLICK_SETTINGS_PATH`, `FLICK_DATA_DIR`, and download folder, in a 1100 × 740 window, Mac style, dark scheme, with GPU video presentation. The screen was locked, so a temporary driver (removed before committing) forced redraws and stood in for input: `open_disc` for File → Open Disc, `window.dispatch_keystroke` for keys (Flick's own key handler received them), `bluray_pointer` for pointer motion and clicks on the video (what its mouse handlers call), `bluray_command` for the Playback menu's Blu-ray commands, and the palette's own methods with "Blu-ray" typed. Window captures (`screencapture -x -o -l`) showed: the folder's menu over the letterboxed video under the player controls, titled "disc (Blu-ray)", with an empty timeline; Right moving the outline to Chapter 2; Return playing "Title 1 - Chapter 2" halfway along a 4 s timeline; the menu returning; the pop-up's Top Menu and Extras drawn over title 1, Right selecting Extras and Return playing "Title 2 - Extras"; the pointer selecting Extras on the menu and a click playing it; the ISO's menu (libdvdnav declined the image first); and the command center listing Blu-ray Top Menu, Pop-up Menu, Titles 1 and 2, and Chapters 1 and 2. Two bugs found this way are fixed: a command sent right after a title started was refused while its segment loaded, and Top Menu at the Top Menu showed an error, since libbluray masks that call there. The captures are in `target/bluray-app-captures` in the worktree.
- **Packaging.** `bash -n` and ShellCheck passed for both package scripts. `scripts/package-macos.sh --verify` on the 0.1.2 app found its libbluray (the release predates the DVD libraries, which it reported missing). The Linux package now depends on `libbluray2`; the Windows package has no libbluray. No package was built.
- **Not checked.** No commercial disc, no drive, no AACS or BD+ disc (the encrypted message comes from libbluray's disc information and its encrypted-unit event, not a real disc), no BD-J. Keys and clicks came through the driver, not a keyboard or mouse. No audible output. Audio and subtitle streams chosen by a disc's menu aren't followed; libmpv chooses by language, and decodes PG subtitles itself, as VLC does with its own decoder. No Windows or Linux build ran.

### Windows GPU video on 2026-11-30

On Windows, libmpv now draws the playing video into a child window inside GPUI's window, with its own Direct3D 11 output (`vo=gpu-next,gpu`, `gpu-api=d3d11`, `hwdec=d3d11va`), instead of the software renderer and a GPUI image upload per frame (`windows_video.rs`). GPUI composes its DirectComposition content above child windows and clears to transparent, so the controls draw over the picture wherever the player paints nothing, as on macOS. The window is disabled, so the pointer reaches GPUI's window beneath it, and picture in picture moves it with `SetParent`. libmpv opens the output at startup (`force-window`), and if it can't, Flick falls back to software. It also falls back over remote desktop (unless `FLICK_PRESENTATION=gpu`), with `GPUI_DISABLE_DIRECT_COMPOSITION`, or with `FLICK_PRESENTATION=software`. The GPU deinterlacing choice uses `d3d11vpp` on Windows instead of VideoToolbox's filter. All checks ran on the Apple M6 Mac mini (macOS 27.2, Rust 1.99.0), which can't build or run Flick for Windows. **Nothing here ran on Windows.**

- **Backend and unit tests (macOS).** `CARGO_INCREMENTAL=0 FLICK_AUDIO=null cargo test -p flick --features runtime-shaders` passed 524 tests with 34 opt-ins ignored. The new `window_pictures_are_reported_once_settled_and_per_size` covers the thread that, while libmpv draws into a window, tells the player when to show it. It reports nothing before a load's picture is decoded, then reports 100 ms after the decode. It reports once per video-area size, again after being hidden, and never a new load's picture before that load decodes its own.
- **Real libmpv (macOS, IINA's bundled libmpv).** Opt-in tests, run with `FLICK_AUDIO=null`:
  - `real_window_output_opens_and_reports_each_picture` runs the Windows sequence with libmpv's `null` output standing in for Direct3D 11. The output opens before any video, the player counts it as GPU presentation, `wid` and the input options are set, and each of two loads reports its picture as a frame without pixels, after its decode, under its own generation. Its first run caught a real bug: setting `force-window` before `vo` made libmpv open `vo=libmpv` at once. That fails without a render context and turns `force-window` off again, so it would have failed the same way on Windows. Fixed by setting `vo` first.
  - `real_window_output_falls_back_to_software_without_direct3d` checks the fallback. libmpv rejects `gpu-api=d3d11` here (libmpv -9), and the player is restored to `vo=libmpv`, `force-window=no`, and `wid=-1`. The software renderer then draws 320×180 frames.
  - The macOS GPU layer is unchanged: `real_gpu_presentation_shows_upright_frames_on_the_layer` passed with a generated red-over-blue H.264 clip with temporal noise (a solid-color clip fails its "new surface" check by design).
  - Of all 18 real playback tests, 14 passed. `real_audio_effects_and_visualizations`, `real_first_picture_is_detected_without_the_update_flag`, and `real_rotated_files_render_upright` need fixtures that weren't supplied. `real_live_text_reads_the_frame` failed with "Vision could not read the frame" on both the 1080p clip and a fresh `make-test-video.sh` clip; it runs no code this change touches.
- **Desktop app on macOS.** The debug build played a generated clip with `FLICK_ENGINE=mpv`, `FLICK_AUDIO=null`, and a throwaway profile. Its log said "Presenting video on the GPU" and showed the first picture after 567 ms, with libmpv on VideoToolbox through `vo=libmpv`. It logged no warning, error, or panic in about 9 seconds of playback before it was stopped. It wasn't looked at on screen.
- **Desktop build and static checks (macOS).** `cargo build -p flick --features runtime-shaders --bin flick`, `cargo clippy -p flick --features runtime-shaders --all-targets -- -D warnings`, `cargo fmt --all -- --check`, and `git diff --check` passed.
- **Windows code, cross-linted.** A temporary harness crate (`/tmp/flick-windows-video-harness`, not committed) symlinks the real `windows_video.rs` and `native_video_ui.rs`. It builds them against a type-only stand-in for GPUI 0.2.2 and the real `windows` 0.61.3 with Flick's features, with a `main` that uses the surface the way `ui.rs` and `pip_ui.rs` do. `cargo clippy --offline --target x86_64-pc-windows-msvc --all-targets -- -D warnings` passed, including `windows_video`'s tests. An unused variable injected into the module, the surface, and the test module each failed it. The harness doesn't reach the Windows branch of `Player::render_in_background` or the picture-in-picture close hook in `pip_ui.rs`; CI's Windows clippy compiles those.
- **Windows tests, not run yet.** `windows_video`'s tests run in CI's Windows `cargo test`. They put a stand-in for libmpv's window inside the video window from another thread. `WindowFromPoint` over the video must find the top-level window, which shows the pointer passes through both. libmpv's window must follow a new size without waiting for its thread, `SetParent` into a second window must keep libmpv's window inside, the handle must clear when the parent window is destroyed, and placement must round to whole physical pixels.
- **CI step, checked but not run.** `actionlint` 1.7.12 (with shellcheck 0.11.0) passed on `package-windows-linux.yml`. PowerShell 7.4.6's parser accepted `scripts/check-windows-gpu-video.ps1` and the step's inline script, and the script's P/Invoke type compiled. With its screen captures stubbed (System.Drawing doesn't run on macOS), its picture check passed a varied area and failed a black one and one matching the desktop. The step plays the generated test video in the packaged Flick, silently and repeating, in an 800×500 window at (40, 40). It fails unless Flick's log says "Presenting video through libmpv's Direct3D 11 output" and "First video presentation submitted", and never "drawing video in software". It then captures the screen with the controls hidden (`video.png`) and with the pointer over the video (`controls.png`). Each capture fails if the middle of the video area shows fewer than 24 colors, or matches the desktop captured before Flick started (`desktop.png`) at more than a quarter of its points, which is what shows through a transparent area if libmpv's window isn't composed. The captures and Flick's and libmpv's logs are uploaded as the `windows-gpu-video` artifact. **It runs for the first time when the branch is pushed.** As with the UI Automation step, pull requests fail on it and other runs only warn, and a runner without a desktop skips it.
- **Not checked anywhere.** No Windows machine has shown the picture, the controls over it, pointer input over the video, picture in picture, DPI scaling above 100%, or a Direct3D 11 failure falling back. Power hasn't been measured against VLC.

### Video on the GPU on Wayland on 2026-11-30

On Wayland, the player's render thread now draws with libmpv's OpenGL renderer through EGL into a `wl_egl_window` on the video's own surface. That surface is a sub-surface of GPUI's window surface, placed below it, desynchronized, and positioned and sized each frame by `NativeVideo` (`wayland_video.rs`). The player paints nothing opaque over the video area while the picture is there, as on macOS. X11, and any setup where EGL or the compositor's sub-surfaces or viewports are missing, keeps the software renderer, decided at startup. Picture in picture moves the sub-surface to its own window. All checks ran on the Apple M6 Mac mini (macOS 27.2, Rust 1.99.0), which can't build or run Flick for Linux. **Nothing here ran on Linux: no EGL context was made, no compositor saw the sub-surface, and no video played on it.**

- **Design checked against the sources.** GPUI 0.2.2's Wayland windows are drawn by Blade on Vulkan. blade-graphics 0.7.1 asks for post- or premultiplied composite alpha on a transparent window (Mesa's Wayland WSI offers premultiplied), and each frame clears to transparent black. Flick's Linux windows are already transparent with client decorations (`main.rs`), so GPUI needed no change there. GPUI's raw handles give the `wl_display` and the window's `wl_surface`. Flick binds `wl_subcompositor` and `wp_viewporter` itself, through `Backend::from_foreign_display` and its own event queue on GPUI's connection: wayland-backend 0.3.17 makes a guest backend's new objects through a proxy wrapper on that queue. So `vendor/gpui` is unchanged and `FLICK_PATCH.md` has no new entry. wayland-scanner 0.31.11 always generates the C interface pointers `ObjectId::from_ptr` needs. Where the result differs from the brief:
  - `hwdec` is `auto-safe`, which picks VAAPI on Intel and AMD and NVDEC on NVIDIA, instead of forcing `vaapi`.
  - libmpv gets `MPV_RENDER_PARAM_WL_DISPLAY` for its VAAPI display.
  - The swap interval is 0, because a swap that waits for a frame callback would block the render thread while the window is hidden.
  - The client-side frame drops its shadow and rounded corners while video is beneath it. GPUI's shadow shader fills the inside of the box too, about 19% black over the picture, and the video's square corners would show outside rounded ones.
  - The picture-in-picture window is transparent on Linux, so the video shows through even when the compositor forces server-side decorations.
  - The GPU deinterlacer is `vavpp` on Linux instead of `yadif_videotoolbox`.
  - CI uses sway and grim instead of weston. GPUI 0.2.2 needs a `wl_seat` (`seat.unwrap()` in `client.rs`), which weston's headless backend may not offer, while sway always makes `seat0`.
- **Backend and unit tests (macOS).** `CARGO_INCREMENTAL=0 FLICK_AUDIO=null cargo test -p flick --features runtime-shaders` passed 523 tests with 32 opt-ins ignored. The opt-in `real_gpu_presentation_shows_upright_frames_on_the_layer` passed with IINA's libmpv and a generated red-over-blue H.264 clip. That test covers the macOS side of the render code this change generalizes, which still flips nothing there.
- **Desktop build and static checks (macOS).** `cargo build -p flick --features runtime-shaders --bin flick`, `cargo clippy -p flick --features runtime-shaders --all-targets -- -D warnings`, `cargo fmt --all -- --check`, and `git diff --check` passed. The debug build, started with the clip on a throwaway profile with `FLICK_AUDIO=null` and `FLICK_ENGINE=mpv`, logged `Presenting video on the GPU` and its first presentation 550 ms after opening, then was stopped. It was not looked at.
- **Linux code, cross-linted.** A temporary harness crate (`/tmp/flick-wayland-harness`, not committed) includes the real `playback.rs`, `native_video_ui.rs`, and `wayland_video.rs`. It builds them against a type-only stand-in for GPUI's `Bounds`, `Pixels`, and `Window` (with Wayland raw handles) and the real wayland-client 0.31.15, wayland-backend 0.3.17 (`client_system`, `dlopen`), wayland-protocols 0.31.2, raw-window-handle, libloading, and tokio. Its `main` calls `NativeVideo::new`, `attach`, `place`, and `set_visible`, then `Player::render_in_background`, as `ui.rs` and `playback_actor.rs` do, and asserts that `SharedSurface` is `Send + Sync`. Two lint runs passed: `cargo clippy --target x86_64-unknown-linux-gnu --all-targets -- -D warnings`, and the same for the `x86_64-pc-windows-msvc` binary target, which covers the `cfg` changes in `playback.rs` and `native_video_ui.rs` on Windows. An injected unused variable failed both Linux builds. The two unit tests for `covering`, which rounds the video's area outward to whole pixels, passed on the Mac through the harness. The other changed files (`ui.rs`, `chrome_ui.rs`, `pip_ui.rs`, `video_adjust.rs`) compile the same on every platform. Their Linux-only effects, the frame without a shadow and the transparent picture-in-picture window, were not seen.
- **CI step, checked but not run.** "Present the test video on a Wayland subsurface" in the Linux job of `package-windows-linux.yml` starts sway on a headless output with the pixman renderer and a magenta background, so any transparent hole in Flick's window shows. It runs the installed Flick on a throwaway profile with `FLICK_AUDIO=null` and Mesa's software OpenGL and Vulkan, takes grim screenshots, and uploads them with the logs as `linux-gpu-video`. The step fails if Flick's log has anything matching `in software`, lacks `Presenting video on the GPU, on a Wayland subsurface`, `First video presentation submitted`, or `Presented video frames on the GPU`, or has `Could not present a video frame`. actionlint 1.7.12 (with shellcheck 0.11.0) passed. Run against made-up logs, the checks passed a GPU log and failed a software-fallback log and an X11 log, naming what was missing. **The step runs for the first time when the branch is pushed.** On pull requests it fails the job; elsewhere it only warns. The runner has no VAAPI device, so there libmpv decodes in software and uploads to OpenGL (llvmpipe): the step shows the presentation path, not zero-copy decoding.
- **In the desktop app on Linux.** Nothing ran. Not tried: VAAPI zero-copy on Intel or AMD, NVIDIA, GNOME, KDE, fractional scaling, resizing and fullscreen, picture in picture on Wayland, and power use against VLC.

### Screen readers on Linux in CI on 2026-11-30

GitHub Actions `ubuntu-latest`, the packaged `.deb` installed, run under `xvfb-run` and `dbus-run-session` with AT-SPI turned on (`scripts/check-linux-accessibility.py`).

- At `37c5f4f` Flick panicked as it started: GPUI 0.2.2 left `HasWindowHandle` and `HasDisplayHandle` `unimplemented!()` for X11 windows, and the AccessKit bridge asks for them. The vendored GPUI now implements them (`vendor/gpui/FLICK_PATCH.md`, item 5).
- At `0eb54a8` Flick started, played the smoke-test video, and an outside AT-SPI client (`pyatspi`) read its window: `frame Flick` with `panel Library` holding nine `page tab`s (Home, All Videos, Shows, Music, History, Network, Downloads, Keyboard Shortcuts, Settings), `button Add Folder…`, `button Add Files…`, `check box Search`, and `list Home` with `button Open File…`, `button Add Folder…`, `button Paste Link`. The check failed only because it required the "Search library" text field, which a narrower toolbar replaces with the "Search" toggle; both checks now accept either. The Settings click through AT-SPI's Action interface runs from the next CI run.

### AVFoundation audio tap on 2026-11-30

Apple M6 Mac mini, macOS 27.2, Rust 1.99.0, branch `t3/audio-tap`, screen locked. Shipping libmpv 0.42.0 from `/tmp/flick-dmg/fw`, Homebrew FFmpeg 9.1, VLC 3.0.24. Every check was silent: the Mac's output stayed muted, Flick ran with `FLICK_AUDIO=null` and a saved `"muted": true` (so AVPlayer was muted too), and VLC used `--aout=adummy`. The fixtures were copies of `long1080.mp4` and `bench-4k60-h264.mp4` with a generated 48 kHz stereo AAC track added, since the originals have no sound.

- **AVFoundation probes (Swift).** An `MTAudioProcessingTap` on a muted AVPlayer still receives every buffer (48 kHz float, non-interleaved stereo). A tap attached by setting the item's `audioMix` during playback starts within about 50 ms. On a loopback fMP4 HLS stream the tap never runs, whether attached before playback (an HLS asset lists no tracks) or after the item is ready, to the item's audio asset track. That is why MKV and WebM, which Flick remuxes to HLS, still move to libmpv for these settings. AVPlayerItem stays at status unknown on a worker thread while the main thread is blocked. libtest's main thread only waits for results, so the real test below uses AVAssetReader with the same audio mix.
- **Backend tests.** `cargo test -p flick --features runtime-shaders` passed 519 tests with 34 ignored. New unit tests check each band's peaking response against the analytic biquad response within 0.05 dB, the Rock preset at every band center, mpv's cubic gain (150% is ×3.375) and the soft limiter (unity up to 0.9, below full scale above it), the six stereo matrices against mpv's `pan` filters, interleaved and planar float buffers, rejection of 16-bit formats, and 20,000 concurrent preset changes read whole.
- **Against FFmpeg.** `cargo test ... audio_dsp::tests::matches_the_ffmpeg_chain_libmpv_gets_at_every_band -- --ignored` passed. Two-channel tones at every band center went through FFmpeg 9.1 with the exact `af` chain libmpv gets, with `lavfi=[…]` unwrapped, and through Flick's processor. The settings were Rock +2 dB preamp, Loudness, Voice −3 dB, alternating ±12 dB with and without a +12 dB preamp, and all six stereo modes over Classical. The largest band-level difference was 0.0095 dB (limit 0.05 dB).
- **Real AVFoundation tap.** `cargo test ... audio_tap::tests::real_avfoundation_audio_tap -- --ignored` passed. A generated WAV with two 0.03-amplitude tones went through the tap in AVFoundation's audio mix. Captured levels were −30.46 dBFS at both 1 kHz and 4 kHz (expected −30.46). At 150% both rose by 10.565 dB (expected 10.565). A +6 dB 1 kHz band left 1 kHz unchanged, since the chain's 6 dB headroom offsets it, and dropped 4 kHz by 5.79 dB.
- **Desktop build and static checks.** `cargo build -p flick --features runtime-shaders` without the hook below, `cargo clippy -p flick --features runtime-shaders --all-targets -- -D warnings`, and `cargo fmt --all -- --check` passed. No new interface strings.
- **In the desktop app.** The unbundled debug build used isolated settings and data. A temporary file-driven command hook, removed before commit, changed settings through the same code as the menus. On the 1080p MP4 at 80%: `Playing a local file engine="AVFoundation"`. Volume 150 logged `Attached the AVFoundation audio tap`, and Rock, karaoke, and volume 200 followed with no handover; the snapshot read muted at 200%. Turning on the compressor logged `Handing playback to libmpv name="af"` and `AVFoundation audio tap closed frames=389120`, about 8.1 s of 48 kHz audio, matching the 8.15 s since the tap was attached. libmpv played on from 9.62 s. Starting at 150% with Rock opened on AVFoundation with no handover, and the tap processed 249,856 frames before the compressor handed over at 4.70 s. An MKV at 150% with Rock opened on libmpv. The same MKV at 80% opened on AVFoundation and handed over at 2.11 s when the volume went to 150.
- **CPU.** These ran on a release build (with the hook) in 1100×740 windows. The hook forced GPUI to lay the player out for 3 s on the locked screen; without it libmpv drew into a 1×1 surface, so an earlier set of samples was discarded. Forcing then stopped. After 6 s of warm-up, `ps -o time=` sampled each player's process for 20 s, in three rounds with the order rotated. libmpv presented 150–151 frames per 5 s at 1080p30. VLC used VLC's Rock bands (`--equalizer-bands`, since `--equalizer-preset=rock` alone was skipped with "No preset selected") and `--gain=3.375`, because the dummy output has no volume. It displayed every frame with none lost. Other sessions played video during some samples, so the decoder service and WindowServer figures, shared by the whole Mac, are left out. Percent of one core, median (three samples):

  | Player | 1080p30, 150% + Rock | 4K60, 150% + Rock |
  | --- | ---: | ---: |
  | Flick, AVFoundation with the tap | **1.84** (4.03, 1.84, 1.79) | **4.58** (5.13, 4.58, 3.63) |
  | Flick, AVFoundation, 80% and flat (no tap) | 1.88 (2.98, 1.49, 1.88) | 4.02 (3.42, 4.18, 4.02) |
  | Flick, `FLICK_ENGINE=mpv` | 6.27 (7.80, 6.27, 4.36) | 10.78 (10.78, 9.98, 11.69) |
  | VLC 3.0.24 | 3.48 (4.03, 3.48, 3.23) | 5.18 (4.02, 5.18, 5.95) |

  `coreaudiod` used 3.0–4.7% during every AVFoundation sample, with or without the tap, because a muted AVPlayer still feeds the speakers. libmpv's null output and VLC's dummy output kept it near 0. A bare Swift AVPlayer on the 1080p file in a 1100×740 window took 1.45% (1.45, 0.90, 1.55) without a tap and 1.20% (1.20, 1.00, 1.85) with a pass-through tap.
- **Not covered.** Nothing was heard: whether 150% sounds the same in both engines, and how the limiter sounds, were not checked by ear. Not tried: multichannel (5.1) files with the equalizer in the app, a mono track with a stereo mode (which the code hands to libmpv), AirPlay output, and spatial audio. The tap is attached only when boost, EQ, or a stereo mode is on, so default playback keeps AVPlayer's own audio path.

### Flick for Apple TV on 2026-11-30

- **tvOS simulator build.** Xcode 27.2 (27B52) built the new `FlickTV` scheme from clean DerivedData for `generic/platform=tvOS Simulator`, using the tvOS 27.2 Simulator SDK, with no compiler or asset catalog warnings. `xcodebuild build-for-testing` also compiled the `FlickTVTests` bundle, which runs the iOS unit test file. The built app's Info.plist names the layered app icon and both Top Shelf images, with a tvOS 17.0 minimum and device family 3. `assetutil` listed the icon layers, their flattened renditions, and the Top Shelf images in `Assets.car`. AppKit rendered the icon layers and Top Shelf images from the brand SVGs, and they were inspected before being added.
- **Not run on tvOS.** This Mac has no tvOS Simulator runtime, and its free space is too small for the 3.76 GB runtime, so neither the Apple TV app nor its unit tests ran on tvOS. Nothing on tvOS has been verified: focus movement and card lift, the on-screen keyboard, pairing, posters, the transport bar's **Quality** and **Server subtitles** menus, the info panel metadata, closing with Back or Menu, captions, resume, and playback. A new CI job builds the app and runs its unit tests on an Apple TV simulator. The job's simulator lookup was dry-run locally with stubbed `xcodebuild` and `simctl create`, both with and without a tvOS runtime present.
- **iOS regression checks.** On a disposable iPhone 18 Pro simulator running iOS 27.2, `xcodebuild test` passed all 7 unit tests. Five are existing tests, and two new ones cover the shared film and show grouping, the detail line, and the tvOS limit on stored positions. Both `FlickPlayback` UI tests passed against flick-serve on `127.0.0.1`, a debug build from 2026-11-30 made after the last `flick-remote` change, with downloads off. The generated media had a silent audio track (−91 dB). The tests launch Flick with `FLICK_AUDIO=null`, which now mutes AVPlayer, and the Mac's output stayed muted. Inspected screenshots showed the Videos and show sections unchanged after the grouping moved into shared code, and the SRT caption at Original and 480p. They also showed the player's muted speaker and local playback resumed at 0:10. The server saved an 18.68-second checkpoint. The simulator was deleted afterward.
- **Project and strings.** XcodeGen 2.49.0 regenerated the project without a diff. The app plists and project passed `plutil -lint`, and the workflow and project spec parsed as YAML. The asset catalog JSON also parsed. The shared English String Catalog matched all 58 strings extracted from both apps: 56 in the iOS app and 50 in the Apple TV app.

### Windows and Linux screen readers on 2026-11-30

Flick's accessibility registry (`a11y.rs`) now feeds AccessKit on Windows (a `SubclassingAdapter` on the HWND, for UI Automation) and Linux (`accesskit_unix`, for AT-SPI over D-Bus) through `a11y_accesskit/`. All checks ran on the Apple M6 Mac mini (macOS 27.2, Rust 1.99.0), which can't build or run Flick for Windows or Linux. **Nothing here ran on Windows or Linux.**

- **Backend and unit tests.** `CARGO_INCREMENTAL=0 FLICK_AUDIO=null cargo test -p flick --features runtime-shaders` passed 517 tests with 32 opt-ins ignored. Three new tests cover the translation from the registry to AccessKit `TreeUpdate`s on macOS, where `accesskit` is a dev-dependency only: roles, labels, descriptions, bounds, toggled, selected, expanded, disabled, read-only, and modal states, and numeric values with ranges. They also check that the right actions appear and disappear. They confirm that node IDs stay the same across frames and when a node leaves and comes back, and that child order follows reordering. Focus-only updates send no nodes, an unchanged frame and a throttled playback value send no update, and activation returns a full snapshot that replaces a pending delta. Action requests are validated against the published node: Click, Focus, Increment, Decrement, ScrollIntoView, numeric and text SetValue, and Expand and Collapse on a menu button are each allowed only in the matching state, and disabled or unknown targets are refused.
- **Desktop build and static checks (macOS).** `cargo build -p flick --features runtime-shaders --bin flick`, `cargo clippy -p flick --features runtime-shaders --all-targets -- -D warnings`, `cargo fmt --all -- --check`, and `git diff --check` passed. `cargo tree --locked --offline -p flick -e normal -i accesskit` resolves `accesskit_unix` 0.24.1 for `x86_64-unknown-linux-gnu`, `accesskit_windows` 0.35.2 for `x86_64-pc-windows-msvc`, and nothing for macOS, which ships without AccessKit.
- **Linux and Windows code paths, cross-linted.** A temporary harness crate (`/tmp/flick-a11y-harness`, not committed) symlinks the real `a11y.rs`, `a11y_accesskit.rs`, and `a11y_accesskit/`. It builds them against a type-only stand-in for GPUI 0.2.2's API and the real `accesskit`, `accesskit_unix`, `accesskit_windows`, `windows` 0.61.3, `tokio`, and `raw-window-handle`, with a `main` that uses every builder the way `ui.rs` does. `cargo clippy --target x86_64-unknown-linux-gnu --all-targets -- -D warnings` and the same for `x86_64-pc-windows-msvc` passed. The first Linux run caught a `let_unit_value` error in the update path that CI's Linux clippy would have failed on; it was fixed. An injected unused variable failed both targets, which shows the harness lints the code.
- **CI steps, checked but not run.** `actionlint` 1.7.12 (with shellcheck 0.11.0 on the bash steps) passed on `package-windows-linux.yml`. PowerShell 7.4.6's parser accepted `scripts/check-windows-accessibility.ps1`, `scripts/package-windows.ps1`, and the step's inline script. `scripts/check-linux-accessibility.py` compiled and ran against a fake `pyatspi` tree. It picked the Settings page tab over a same-named button, clicked it, waited for the Appearance heading, and printed the tree. Without the sidebar it failed, naming the missing items. Both scripts start Flick on a throwaway profile with `remote.setup_done` and `transfers.seed_completed` set, so the library shows instead of first-run setup, with `FLICK_AUDIO=null` and loopback-only transfers. **These steps run for the first time when the branch is pushed.** On pull requests they fail when the tree or the action is missing; elsewhere they only warn. A Windows runner without an interactive desktop skips with a warning.
- **In the desktop app.** On macOS, the debug build above started on a throwaway profile with `FLICK_AUDIO=null`, drew its window, and ran for 10 seconds without a panic or accessibility error in its log before it was stopped. The refactored frame code in `a11y.rs` runs on every frame, but the macOS tree was not read from outside this time. On Windows and Linux nothing ran: no tree was read and no screen reader (Narrator, NVDA, JAWS, Orca) was tried. HiDPI bounds and Wayland are untested.

### Libmpv-only cases against VLC on 2026-11-30

Mac mini (Apple M6, macOS 27.2, screen locked), Flick's debug build with `runtime-shaders` and the 0.1.2 DMG's libmpv, VLC 3.0.24 with `--aout=adummy`; both silent, about 1920 × 965 windows. Rounds alternated Flick and VLC, 12 s each after warm-up (`/tmp/flick-tools/cmp2.sh`). Other agents were compiling throughout, so absolute numbers moved by up to 2× between rounds of the same setting; only differences that held in every round are reported.

- 1080i60 H.264 (generated with FFmpeg's `interlace` filter), Flick's GPU deinterlacing (`yadif_videotoolbox`) against VLC's Yadif: Flick 23.9% and 25.0% of a core, no drops; VLC 37.7% and 39.8%, none lost.
- 1080p30 H.264 with the wave effect: Flick 3.7% and 3.7% (libmpv's shader), VLC 5.0% and 5.1% (`--video-filter=wave`).
- 1080p30 VP8/Vorbis WebM: Flick 27.7% and 27.9%, VLC 29.4% and 27.7%. A tie: VideoToolbox decodes neither VP8 nor MPEG-4 Part 2 in hardware here (`VTIsHardwareDecodeSupported`), so both players decode in software with FFmpeg. Xvid AVI (MPEG-4 ASP with MP3) was likewise about even, 10–13% each. AVFoundation plays MPEG-4 Simple Profile from MP4 but refused Advanced Simple Profile with B-frames, which Xvid files use, so it can't take these.
- Decoder thread counts (`vd-lavc-threads` 2, 4, auto) on VP8 and Xvid varied more between rounds than between settings; not concluded.
- To compare under that load, `scripts/process-work.c` reads each process's retired instructions, cycles, energy, and CPU time with `proc_pid_rusage` (`RUSAGE_INFO_V6`). Instructions held steady between windows (1.16 and 1.17 billion per second for the same VP8 run) where CPU time and energy moved with the core the scheduler chose. On the VP8/Vorbis WebM, Flick did 1.16–1.17 billion instructions per second, VLC 1.22; `opengl-pbo=yes`, which uploads software-decoded frames to the GPU through pixel buffer objects, took Flick to 0.64 with the same 150 frames presented every 5 s and the same 8–9 frames dropped at startup. On the Xvid AVI: Flick 0.96 before, 0.47 with it, VLC 0.92. Hardware-decoded H.264 through libmpv was unchanged (0.09 either way), since its frames are mapped, not uploaded. A capture of the Xvid AVI with it on showed a clean picture. Flick now sets `opengl-pbo=yes`; after the change, VP8 measured Flick 0.64 against VLC 1.22, at 6.5% against 9.8% CPU time and 291 against 399 mW in that window. A thread-count sweep (`vd-lavc-threads` 2, 4, auto) changed nothing measurable in instructions.

### Flick for iPhone and iPad on 2026-11-30

- **Backend setup.** With an APFS clone of the existing Rust debug cache and `CARGO_INCREMENTAL=0`, `cargo run -p flick-serve -- --help` built and ran the server binary. Started it on `127.0.0.1` with a generated H.264/AAC film, a generated episode, and an SRT sidecar. FFmpeg selected `h264_videotoolbox` for the server tiers. Captured the real hello, library, pairing, and authorization responses for the Swift unit tests. The playback checks used generated files, with transfers disabled.
- **iOS simulator build and unit tests.** Xcode 27.2 built Flick with `xcodebuild` for the generic iOS Simulator destination. On an iPhone 18 Pro running iOS 27.2, `xcodebuild test` ran five tests and passed all of them. They cover captured API responses, code and authorization failures, IPv6 and media URLs, and text subtitles.
- **In the iPhone simulator.** Booted a disposable simulator, installed and launched Flick with `xcrun simctl`, and drove the UI through the `FlickPlayback` XCUITest scheme. The app paired with flick-serve using its six-digit code. Inspected `xcrun simctl io` screenshots showing the remote film row, the show and episode, moving frames at Original and 480p, and a visible downloaded SRT caption. The server recorded an 18.90-second checkpoint after the quality switch. The headless fixture had no cached posters.
- **On-device library in the simulator.** Copied the generated MP4 into `Documents/Videos` in the simulator app container. Inspected the thumbnail, moving frames, and a progress bar after closing playback. Reopened the item and inspected the native scrubber at 0:10, with a matching 10.51-second checkpoint in the app’s preferences. The Files picker and Open in Flick route were outside this run.
- **Scope.** Both playback UI tests passed on loopback on the locked Mac. For the passing run, set the XCTest crash-report collection timeout to 5 seconds and used `-collect-test-diagnostics never` after earlier test bodies completed but stalled in teardown. Physical iPhone and iPad playback, device signing, AirPlay, Picture in Picture, embedded track selection and access over LAN or Tailscale were outside this run. XcodeGen 2.49.0 regenerated the committed project without a diff. The project and app plists passed `plutil -lint`, the workflows and project spec parsed as YAML, and the English String Catalog matched all 56 extracted app strings. Simulator screenshots and test logs are under `build/ios-verification` in the verification worktree.

### Picture geometry on AVFoundation on 2026-11-30

- **Desktop tests and lint.** `cargo test -p flick --features runtime-shaders` passed with 517 passing and 32 ignored. The existing storage-lock test failed once with `os error 35` and passed on rerun. Layout tests cover every aspect and crop choice, all zoom modes and step limits, pan limits, all quarter turns paired with flip and mirror, portrait and landscape layouts, and rotation metadata. `cargo clippy -p flick --features runtime-shaders --all-targets -- -D warnings` and `cargo fmt --all -- --check` passed.
- **Desktop build.** `CARGO_INCREMENTAL=0 cargo build -p flick --features runtime-shaders` passed on the Apple M6 Mac mini with macOS 27.2.
- **Playback in the app.** An unbundled debug build used libmpv 0.42.0 from the shipping 0.1.2 DMG with `DYLD_LIBRARY_PATH`, `FLICK_MPV_LIBRARY`, `FLICK_AUDIO=null`, and fresh settings and data directories. The console was locked, so a temporary driver ran Flick's picture controls and requested redraws. A Swift window lister and `screencapture -x -o -l` captured 41 pairs from both engines, at 960 × 600 and 780 × 820 backing pixels. The static H.264 pattern included colored reference edges and asymmetric markers. Pairs covered all offered aspects and crops, all five zoom modes, step extremes, pan limits, rotations, reflections, mixed settings, a portrait source, quarter-turn metadata, and anamorphic pixels. Stable edges generally aligned within 1–2 pixels. Color-region classification matched for at least 99.81% of pixels in the comparison area after accounting for the engines’ different color output. At maximum zoom the scalers differed around some colored edges. Captures and the temporary driver were kept outside the commit.
- **Engine continuity.** Geometry, Sepia, and contrast stayed on AVFoundation, including an adjusted reopen and a move into and out of picture in picture. A 2 × 1 wall showed the rotated crop across its tiles. Wave handed playback to libmpv at 4.86 s and kept the geometry and effects. Separate starts verified that Auto deinterlacing, 360° view, and Puzzle each handed over. The property test covers Deband routing. Layout tests reject display angles other than quarter turns, which use libmpv if geometry changes. Flick's native SRT stayed upright over the adjusted picture and was centered and larger than libass's rendering in the paired capture. Native captions use the visible picture for sizing and stay inside it. Libass can place them in the letterbox.

**4K60 H.264 CPU sample.** Flick played `/tmp/flick-fixtures/bench-4k60-h264.mp4` at a 90° turn and 2:1 zoom in a 1920 × 965 window. A separate instance used `FLICK_ENGINE=mpv` with the same settings. VLC 3.0.24 used `--video-filter=transform --transform-type=90 --zoom=2` with dummy audio. The actual VLC video window was 363 × 682 and showed the entire portrait image. It displayed 1,199 additional pictures during the sample and its lost-picture counter rose by 15. The transform logged an unsupported VideoToolbox pixel format and the rotated image was visible in the capture.

Each run used one 20-second `ps -o time=` CPU sample after about eight seconds of warm-up. Forced GPUI redraws stopped before sampling. The two Flick windows showed moving frames before and after sampling. Figures are percentages of one logical core. Decoder and WindowServer figures include other work those system processes performed on the locked console.

| Engine | App | VTDecoderXPCService | WindowServer | Combined |
| --- | ---: | ---: | ---: | ---: |
| Flick AVFoundation | 2.88% | 5.27% | 8.80% | 16.96% |
| Flick libmpv | 7.59% | 6.15% | 9.17% | 22.90% |
| VLC 3.0.24 | 90.37% | 5.63% | 20.91% | 116.90% |

### macOS live capture on 2026-11-30

- **Native capture probe.** A standalone Swift AVFoundation session delivered 1920×1080 video-range NV12 at 30 fps on the locked Mac. Flick uses `AVCaptureScreenInput`, which continued to deliver frames in this environment. Flick gives libmpv a blocking Matroska stream with AVFoundation presentation timestamps and a bounded packet queue.
- **Backend and unit tests.** `CARGO_INCREMENTAL=0 FLICK_LOCAL_TRANSFERS=1 cargo test -p flick --features runtime-shaders` passed 503 tests with 29 opt-ins ignored. The capture tests use ffprobe to verify NV12 and PCM packets and their timestamps, including audio delivered after a video frame with a later timestamp. They also cover dropping queued frames for a slow reader, cancellation of a blocked read, and preserving device names and native identifiers. Catalog coverage and placeholders passed across all 76 translated catalogs. Any transfer tests in this suite used local fixtures and peers.
- **Desktop build and static checks.** `cargo build -p flick --features runtime-shaders --bin flick`, `cargo clippy -p flick --features runtime-shaders --all-targets -- -D warnings`, `cargo fmt --all --check`, `bash -n scripts/package-macos.sh`, and `git diff --check` passed. Cargo builds used `CARGO_INCREMENTAL=0` and an APFS clone of the existing debug cache. The macOS bundle already carried camera and microphone usage descriptions and signing entitlements. The plist generator now opts into Continuity Camera discovery. A signed bundle and native Windows and Linux builds were outside these checks.
- **In the desktop app.** Ran the unbundled `runtime-shaders` debug build on the locked Apple M6 Mac running macOS 27.2. It used libmpv from `/tmp/flick-dmg/fw` via `DYLD_LIBRARY_PATH` and `FLICK_MPV_LIBRARY`, `FLICK_AUDIO=null`, and isolated settings, data, and downloads. A temporary driver invoked the File menu's Open Capture Device action, dispatched Enter and Shift+R through GPUI, and forced redraws while the console was locked. The capture opened again through a command center search. Choosing Stop Capture made libmpv idle. The driver was removed before the final build. First video presentation took 540 ms from the menu selection. Over 33 seconds, libmpv's time advanced from 9.267 to 42.533 seconds and its estimated frame number from 277 to 1,276. Its display-drop count stayed at 2 and its decoder-drop count stayed at 0. The GPU logs show 150–152 presentations per five seconds during that interval. `mpv.log` had no read errors or EOF until the requested stop. Window-only captures from `screencapture -x -o -l` show the lock screen wallpaper and the 10:18 and 10:19 clocks.
- **Recording and conversion in the app.** Shift+R recorded for 10 seconds. ffprobe decoded 302 NV12 frames in a 10.033-second, 896 MiB MKV. Libmpv warned that stream recording is experimental and that the source lacked explicit DTS on some packets. The normal Convert / Save job, started with a test path in place of the save dialog, used VideoToolbox to save a 6.200-second 1080p H.264 MP4 with 186 readable frames while playback continued. The logs, screenshots, and output files are under `target/capture-validation/run`.
- **CPU comparison.** Averaged 33 one-second `ps %cpu` samples per app after warm-up, in separate runs at 1920×1080 capture and about 1100×618 displayed video, without recording or converting. Flick's debug build averaged 6.46% of a core. VLC 3.0.24 averaged 25.83% playing `screen://` with `--screen-fps=30` and displaying 993 additional pictures over 33 seconds with no additional losses after warm-up. VLC's input used RV32 and Flick's used NV12. These are process CPU samples from one locked-session run per app. Both apps had their video visible in their respective window captures.
- **Untested hardware and permissions.** AVFoundation reported no camera or microphone, including virtual devices. Physical camera and microphone capture, synchronized capture with an actual microphone, fresh permission prompts and denial, and foreground AppKit input were not tried.

### Picture adjustments on AVFoundation's layer on 2026-11-30

On the Mac mini (Apple M6, macOS 27.2, screen locked), branch `t3/vlc-feature-parity`, release build with `runtime-shaders`, libmpv from the 0.1.2 DMG.

- Backend: `colors_and_core_image_effects_become_layer_filters` (brightness, contrast, and saturation become one `CIColorControls`, gamma a `CIGammaAdjust` power of 8, then the effects in order) and `geometry_and_libmpv_only_effects_keep_libmpv` (wave, a quarter turn, or a mirror return none) pass; 502 desktop tests and strict clippy pass.
- Experiment first: a temporary driver command set Core Image filters on the video layer while AVFoundation played. `CISepiaTone` and `CIColorControls` (saturation 0, contrast 1.5) showed on the picture in window captures, and AVFoundation kept playing.
- In the app: on the 1080p `testsrc2` MP4, Sepia and five contrast steps stayed on AVFoundation (no handover in the log), and the capture showed the sepia picture with raised contrast. Turning on Wave then handed playback to libmpv at 6.5 s ("Handing playback to libmpv name=glsl-shaders"), which played on with sepia, contrast, and wave (capture at 10.1 s). A first run of that capture showed a black window: the test driver's continuous redraw had been turned off, and with the screen locked nothing redraws on its own, so the first frame after the handover was never painted. With redraws on, it showed as expected.
- 4K60 H.264 with sepia and contrast, 20 s after warm-up (`sample.sh`): Flick on AVFoundation 1.5% of a core, energy impact 2.3, GPU 9%, 176 MB; Flick on libmpv (`FLICK_ENGINE=mpv`) 5.3%, 6.4, 31%, 232 MB. VLC 3.0.24 with `--video-filter=sepia:adjust --contrast=1.5`, 30 s: 16.1% of a core, energy 16.9, GPU 16%, and it displayed 2,212 of 4,443 decoded frames, about 30 of 60 per second.
- Not covered: AVFoundation's screenshots (`S`) don't include the filters, and the video wall's windows show the picture unfiltered.

### VP9 and AV1 playback on 2026-11-30

Apple M6 Mac mini, macOS 27.2, Rust 1.99.0, FFmpeg 7.0 and the shipping libmpv 0.42.0. Fixtures were generated locally with libvpx-vp9, SVT-AV1, libopus and libvorbis. They included 1080p30 and 4K60 VP9/Opus WebMs, a 720p30 AV1/Opus WebM, VP9/Vorbis WebM and a VP9 MKV with two Opus tones. VideoToolbox reported hardware support for VP9 and AV1 after VP9 registration. It returned false for VP8.

- **Backend checks.** `cargo test -p flick --features runtime-shaders` passed 504 tests, with 31 ignored. Four opt-in tests passed with `cargo test -p flick --features runtime-shaders mkv_hls::tests::real_ -- --ignored --test-threads=1`. The generated VP9 and AV1 fixtures produced `vpcC`, `av1C` and `dOps` boxes identical to FFmpeg's regular and fragmented MP4 muxer output. The reader identified the VP9, AV1 and Opus tracks, retained Opus pre-skip and 80 ms seek pre-roll, and rejected the Vorbis fixture for remuxing. FFprobe decoded video and audio from individual fragments, requested out of order. H.264/HEVC with AAC and Dolby audio also passed the existing fragment and AVPlayer tests.
- **Headless macOS playback.** A Swift AVPlayer test loaded Flick's own loopback HLS, confirmed an enabled audio track and retrieved decoded pictures from VP9 and AV1 with Opus or AAC. It paused, sought across a segment boundary and retrieved pictures after resuming. The same transport also delivered 4K60 VP9/Opus. This is why WebM uses the existing on-demand HLS remuxer.
- **Desktop build.** `cargo build -p flick --features runtime-shaders`, `cargo clippy -p flick --features runtime-shaders --all-targets -- -D warnings` and `cargo fmt --all -- --check` passed. The unbundled debug build used the shipping libmpv via `DYLD_LIBRARY_PATH` and `FLICK_MPV_LIBRARY`, with `FLICK_AUDIO=null` and isolated settings and data. Its engine and first-presentation logs confirmed VP9/Opus WebM, AV1/Opus WebM and H.264/AAC MP4 through AVFoundation, and VP9/Vorbis WebM through libmpv.
- **Desktop interaction on a locked console.** A temporary GPUI command driver paused VP9 at 0.70 s, sought to 7.00 s and resumed to 7.84 s. Window captures showed the 7.000 s frame, the VP9/Opus media information and all four video wall tiles. AV1 showed the 4.00 s frame in picture in picture. In the two-track MKV, selecting audio 2 handed over to libmpv at 3.00 s while paused and selected the second track. Turning on sepia handed VP9 playback over near 5.12 s and drew the effect. Screenshot capture handed over at 4.00 s and wrote a 1920 × 1080 PNG showing that frame. The driver forced GPUI draws for screen capture and was removed from the build. Audible output and synchronization remain unverified.

**4K60 VP9/Opus CPU sample.** The debug Flick build and VLC 3.0.24 played the same 33-second 3840 × 2160 fixture in 1920 × 965 windows, with audio muted in Flick and VLC using dummy audio. After roughly 5 seconds of warm-up, `ps -o time=` measured process CPU over one 20-second sample per engine. The temporary driver's forced drawing was disabled for the samples. Percentages are shares of one logical core. Service values sum all visible `VTDecoderXPCService` instances and include their background work.

| Player | Wall time | Player | VideoToolbox service | WindowServer | Total |
| --- | ---: | ---: | ---: | ---: | ---: |
| Flick, AVFoundation | 20.07 s | 0.95 s (4.73%) | 1.88 s (9.37%) | 4.40 s (21.93%) | 36.03% |
| Flick, `FLICK_ENGINE=mpv` | 20.05 s | 1.89 s (9.43%) | 1.63 s (8.13%) | 5.40 s (26.93%) | 44.49% |
| VLC 3.0.24 | 20.03 s | 12.37 s (61.77%) | 0.72 s (3.60%) | 4.60 s (22.97%) | 88.34% |

AVPlayer reported zero drops. Libmpv reported VideoToolbox decoding and about 300 GPU submissions per five seconds. Its startup output-drop count remained at 19 during measurement. VLC reported `avcodec` with I420 output and 1,208 more displayed pictures with no additional losses during the sample. GPU energy, power draw and physical scanout were unmeasured.

### Text subtitles on AVFoundation on 2026-11-30

- **Backend and unit tests.** With `CARGO_INCREMENTAL=0`, `cargo test -p flick --features runtime-shaders` passed 505 tests, with 30 opt-ins ignored. The subtitle tests cover BOM and CRLF, timestamps, multiline text, basic tags, overlap and delay, sidecar discovery, and native versus libmpv track selection. `cargo test -p flick --features runtime-shaders generated_mkv_extracts_default_and_secondary_tracks -- --ignored` also passed. It generated local H.264/AAC MKVs with two SRT tracks, then with WebVTT and with plain ASS. It checked the default and non-default flags, block timing, and decoded text.
- **Desktop build and lint.** `cargo fmt --all -- --check`, `cargo clippy -p flick --features runtime-shaders --all-targets -- -D warnings`, and `cargo build -p flick --features runtime-shaders` passed with `CARGO_INCREMENTAL=0`. The last command produced an unbundled debug binary on an Apple M6 Mac mini running macOS 27.2.
- **Playback in the app.** Used the shipping 0.1.2 DMG's libmpv 0.42.0 with `DYLD_LIBRARY_PATH` and `FLICK_MPV_LIBRARY`, `FLICK_AUDIO=null`, and throwaway `FLICK_SETTINGS_PATH` and `FLICK_DATA_DIR`. The log showed `Playing a local file engine="AVFoundation"` for `/tmp/flick-fixtures/test-subs.mp4` with its SRT, an FFmpeg remux with two SRT tracks, and an FFmpeg remux with `mov_text`. The Mac was locked. A temporary GPUI driver requested redraws and exercised the player's controls, and a Swift window lister supplied IDs for `screencapture -x -o -l`. Inspected captures around 2 s, in the gap around 4.4 s, and around 6 s. The controls lifted the captions above the bottom bar. Once hidden, captions sat inside the letterboxed picture.
- **Tracks, delay, and fallback.** At 2.1 s while paused, the MKV showed both tracks, with Arabic and CJK on the upper line. The track panel listed both tracks by title. Selecting the second as the primary and then Off changed the captions while AVFoundation stayed active. With a +1.5 s delay, a paused seek to 2.1 s cleared the sidecar cue and a seek to 3 s showed it. A manually loaded SRT and a multiline WebVTT stayed native. Captures showed the latter in yellow with separate bold and italic lines, a background box, and raised positioning in both the main player and Picture in Picture. Loading a styled ASS file moved to libmpv at 2.1 s and kept the paused state. Captures and logs are under `target/subtitle-validation`.
- **Cue timing.** Temporary instrumentation logged AVPlayer media time when the overlay changed. At 30 fps with 1.000, 4.000, 5.000, 8.000 and 9.000 s boundaries, observed overlay changes were about 1.1–1.2 ms after those boundaries. This measures cue state, while the captures confirm the composition.
- **CPU.** Played the same generated 60 s 1920×1080 30 fps H.264/AAC clip and sidecar SRT in approximately 1920×965 video windows. The SRT had 30 cues, each 1.6 s long, starting every 2 s. Sampled player and WindowServer process CPU time with `ps -o time=` over 20 s after an 8 s warm-up. The console session remained locked. The driver initialized Flick's viewport and stopped before the timed interval. Flick used the debug `runtime-shaders` build, with `FLICK_ENGINE=mpv` for the libmpv run. VLC 3.0.24 used its standard arm64 binary from `/tmp/vlc-bench/VLC.app`. Both libmpv and VLC reported VideoToolbox hardware decoding.

| 1080p30 playback | Player CPU time | Player % of one core | WindowServer CPU time | WindowServer % of one core |
| --- | ---: | ---: | ---: | ---: |
| Flick, AVFoundation with text overlay | 0.36 s | 1.80% | 1.52 s | 7.60% |
| Flick, libmpv | 1.50 s | 7.50% | 2.01 s | 10.04% |
| VLC 3.0.24 | 0.40 s | 2.00% | 4.78 s | 23.90% |

Two earlier VLC runs on the same fixture used 6.05% and 6.15% of one core, with WindowServer at 22.94% and 23.14%. VLC's HTTP interface reported playback from about 6 s to 26 s during the final sample.

### DVD navigation on 2026-11-30

- **Local fixture and ABI.** `scripts/make-test-dvd.sh target/dvd-fixture-final` built a 16:9 NTSC `VIDEO_TS` folder and a UDF ISO with FFmpeg 7.0, dvdauthor and spumux 0.7.2, and `hdiutil`. The fixture has three authored menu buttons, two titles, two chapters in the first title, audio tones, and a timed forced subpicture in Extras. A C probe against the installed libdvdnav 7.0.0 and libdvdread 7.1.1 headers agreed with the Rust ABI assertions, including a 979-byte PCI, 18-byte button, 20-byte highlight area, and 64-byte CLUT. Playback tests used only the generated media and null audio.
- **Native navigation and headless playback.** Ran `FLICK_AUDIO=null FLICK_TEST_DVD=… FLICK_TEST_DVD_PICTURES=… CARGO_INCREMENTAL=0 cargo test -p flick --features runtime-shaders real_dvd -- --ignored --nocapture` for the folder and again for the ISO. Each run passed three tests. The DVD navigator found three buttons, activated Extras with keyboard commands, clicked Chapter 2, called both authored menus, and chose titles and chapters directly. Libmpv 0.42.0 decoded Extras with 48 kHz audio, displayed and removed the timed subpicture, and returned to the menu. The playback actor delivered menu and title pictures under separate frame generations.
- **Pictures inspected.** Libmpv's video screenshot showed the three authored labels. Its window screenshot showed the Chapter 2 outline. At a software render target of 800×600, the letterboxed frames showed the orange outline move from Play to Chapter 2 to Extras, the green outline on activating Extras, and cyan “DVD subpicture” text over the decoded “Title 2 - Extras” test pattern. The generated images are in `target/dvd-pictures` and `target/dvd-pictures-iso`. The Mac's screen was locked. No interactive Flick window, GPUI key or mouse events, hardware presentation, audible output, or commercial disc was checked.
- **Stream experiment.** In a continuous MPEG-PS concatenation of the fixture's VOBs, ffprobe observed a video PTS reset from 8.508000s to 0.533367s. Libmpv reported an invalid video timestamp and an A/V desynchronisation warning. The fixture tests with separate demuxer instances verified post-jump frames and the authored return to the menu.
- **Desktop tests, lint, and build.** With `CARGO_INCREMENTAL=0` and `--features runtime-shaders`, `cargo test -p flick` passed 493 tests with 29 opt-ins ignored, including the ten-catalog translation check and the SPU, palette and coordinate tests. `cargo clippy -p flick --all-targets -- -D warnings` and `cargo build -p flick` passed with the same feature. The default-feature-only test and Clippy commands were attempted and stopped in GPUI's build script because Xcode's Metal Toolchain was missing. This was a debug desktop build and the playback tests ran headlessly.
- **Packaging and platform checks.** The macOS packager assembled and ad hoc signed an app from the debug binary staged for `--skip-build --no-dmg`. A separate `--verify` passed signature and closure checks for libmpv, libdvdnav, libdvdread and their dependencies. The three ISO tests also passed with their executable beside the bundled Frameworks, and dyld traced all three libraries to the package. ShellCheck, Bash/sh syntax checks, `cargo fmt --all --check` and `git diff --check` passed. The installed `x86_64-pc-windows-msvc` target check reached `aws-lc-sys` and stopped because the macOS host lacks the Windows SDK header `windows.h`. No Linux package or Windows build ran to completion. The Windows package ships without the optional DVD library and retains the folder main-title fallback.
- **In the app, after merging** (parent branch, debug build with `runtime-shaders`, libmpv from the 0.1.2 DMG, Homebrew's libdvdnav; screen locked, so key presses were dispatched to GPUI by the temporary driver). Opening the fixture's folder showed the menu with Play outlined in yellow under the player controls, titled "disc (DVD)". Two right-arrow presses moved the outline to Extras, and Return played "Title 2 - Extras". libdvdread logged that the folder is not a device, which is expected for a folder. Homebrew's libdvdread links libdvdcss, so the package script bundles it; `docs/PACKAGING.md` records that as an open question.

### macOS accessibility on 2026-11-30

Apple silicon, macOS 27.2, Rust 1.99.0, GPUI 0.2.2. Flick used an isolated
settings/data/download profile and the 12-second 1280×720 H.264/AAC file
generated by `scripts/make-test-video.sh`. Audio was set to null and transfer
discovery was limited to loopback with `FLICK_LOCAL_TRANSFERS=1`. The interactive
check opened local media through AVFoundation and did not start a transfer.

- **Backend and unit tests.** `cargo test -p flick --features runtime-shaders`
  passed 492 tests with 26 ignored. The accessibility registry tests covered
  stable IDs across reordering, parent and child relationships, added/changed/
  removed nodes, focus changes, 250 ms playback value throttling, and
  coordinate conversion for flipped and unflipped Retina views. The catalog
  coverage and placeholder test passed.
- **Desktop build.** `cargo build --locked -p flick --features runtime-shaders
  --bin flick` and `cargo clippy -p flick --features runtime-shaders --all-targets
  -- -D warnings` passed. `cargo fmt --all -- --check` and `git diff --check`
  passed. The default-feature test and Clippy commands both stopped before
  compiling Flick because the installed Xcode lacks the Metal Toolchain
  component. Windows and Linux desktop builds were not run.
- **External macOS AX client.** Compiled
  `swiftc scripts/check-macos-accessibility.swift -o /tmp/flick-ax`. The client was
  trusted, but in the locked console session `AXWindows` returned an
  `AXApplication` placeholder for both Flick and a stock AppKit `NSWindow`.
  Running the probe in the GUI bootstrap domain with `launchctl asuser`
  yielded the same result.
- **Interactive AppKit check.** A temporary in-process probe forced GPUI
  redraws in the locked session and walked `NSWindow.accessibilityChildren`.
  It invoked the native elements' AppKit press and increment selectors on the
  installed tree. Pressing the video row opened the fixture and submitted its
  first video frame. Pressing Pause changed the checkbox value from 1 to 0
  and the label to Play. Pressing Play restored value 1 and the Pause label.
  Volume increment moved from 80 to 85, and position increment sought roughly
  ten seconds while paused, matching the configured seek step. Playback speed
  opened its panel with menu items. Opening the delete confirmation removed the
  library controls from the tree until Cancel was pressed. Scrolling Settings
  exposed the checked **Hide controls while playing** control. Scrolling All
  Videos in a separate profile with 35 hard links to the generated fixture
  exposed eight newly visible rows (Fixture 16–23). The probe was removed
  before the final desktop build.

Selected AppKit dump lines (screen coordinates in points, with y increasing
upward):

```text
AXWindow Flick                         frame=(410, 170, 1100, 740)
  AXGroup Library                      frame=(410, 170, 208, 740)
  AXTextField Search library value=""  frame=(1289, 866, 164, 36)
  AXRow Generated AX Fixture AXPress   frame=(638, 622, 198, 191)

AXWindow ax-fixture.mp4 — Flick        frame=(410, 170, 1100, 740)
  AXGroup Player controls
    AXSlider Volume 80 → 85            frame=(693, 241, 72, 20)
    AXCheckBox Pause → Play → Pause    frame=(940, 231, 40, 40)
    AXSlider Position 0:00 → 0:10 / 0:12
                                       frame=(709, 207, 502, 20)
```

The sidebar spans the left 208 points. The search field lies within the
top-right toolbar, the tile lies under the Recently Added heading, and the
position slider lies below the centered playback button. These checks did
not assess VoiceOver speech or rotor navigation, audible output, or display
scanout. Song rows, onboarding, downloads, remote controls, and picture in
picture were annotated but were not exercised interactively in this run.

### 66 more languages, and line wrapping in every script, on 2026-11-30

On the Mac mini (Apple M6, macOS 27.2, screen locked), branch `t3/vlc-feature-parity`.

- Catalogs: six delegated runs wrote 66 catalogs (`apps/desktop/locales/<tag>.json`), drafting with machine translation (Google Translate) and then reviewing 40 random strings per language. `/tmp/flick-tools/check-catalog.py` (same keys as `fr.json`, same placeholders, nothing empty, few long strings left in English) passed for all 76 catalogs. The video wall's three strings were added to each by hand. No native speaker has reviewed them.
- Backend: `catalogs_cover_the_source_and_have_matching_placeholders` passes for all 76. `uses_the_first_supported_system_language` now covers Swedish, Traditional Chinese by script and region, European and Brazilian Portuguese, Latin American Spanish (`es-MX`, `es-419`) against Spain's, Norwegian `no` as Bokmål, Filipino, Arabic, Serbian, and falling back to English.
- Desktop: Settings › Appearance lists all 78 choices, and every script drew, including Khmer, Georgian, Armenian, the Indic scripts, Arabic, Hebrew, and Ethiopic. The home screen was captured in Hindi, Arabic, Hebrew, Greek, and Vietnamese. That showed two GPUI 0.2.2 bugs: lines wrapped inside words in every script but Latin and Cyrillic (a Hindi word split from its vowel sign), and a wrapped Arabic paragraph showed its last words on the first line and its first words on the second. GPUI is now vendored with both fixed (`vendor/gpui/FLICK_PATCH.md`). Greek and Hindi then wrapped between words, and the Arabic and Hebrew paragraphs wrapped in reading order. GPUI's `test_is_word_char`, extended with Greek, Vietnamese, Hindi, Arabic, Hebrew, Georgian, Armenian, Amharic, Tamil, and combining marks, passes when compiled on its own (`rustc --test`): the vendored crate isn't a workspace member, so `cargo test` doesn't run it. The window is not mirrored for right-to-left languages.

### Desktop translation review on 2026-11-30

Matched 1,330 English catalog keys to their Rust usage and corrected 2,781
translations on `t3/fix-desktop-ui-translations`, based on `24fa9a2`. The
counts measure changed catalog values and include terminology and typography
corrections.

| Language | Entries corrected |
| --- | ---: |
| Spanish (`es`) | 274 |
| French (`fr`) | 447 |
| German (`de`) | 283 |
| Brazilian Portuguese (`pt-BR`) | 232 |
| Italian (`it`) | 228 |
| Japanese (`ja`) | 279 |
| Simplified Chinese (`zh-Hans`) | 258 |
| Korean (`ko`) | 243 |
| Russian (`ru`) | 254 |
| Dutch (`nl`) | 283 |

The review corrected device playback, seeking, subtitle and audio delay,
video adjustments, and sleep timer commands. It also corrected disk-space
and storage-volume messages, file-removal instructions, TV series labels,
torrent seeding, remote-library pairing, and copy placement. Menu wording,
media terminology, and locale punctuation were brought into line with their
use in the interface.

Checks ran on Apple silicon macOS 27.2 with Rust 1.99.0.

- `cargo test --locked --features runtime-shaders -p flick i18n` passed all
  four desktop localization tests, including exact coverage and numbered
  placeholders. An additional catalog comparison checked duplicate keys,
  shortcut literals, format names, URLs, and mpv option examples.
- `cargo fmt --all -- --check` and `git diff --check` passed.
- `cargo build --locked --features runtime-shaders -p flick` passed as a
  development desktop build.
- A temporary startup driver in a separate source copy opened Settings and
  the Video and Audio & Subtitles player popovers in German and Korean at
  1100 × 740 with isolated profiles and a generated local clip. The visible
  labels fit and the option rows wrapped within the popovers. The macOS
  session was locked, so these captures verify layout only. Interactive
  playback and backend transfers were unverified in this review.

The queued-download notifications still interpolate the English words
`download` or `downloads` in `replay_notification`. Fixing that requires a
source change. This revision covers the catalog values.

### Desktop interface localization on 2026-11-30

Checks ran on Apple silicon macOS 27.2 with Rust 1.99.0 on
`t3/localize-desktop-ui`.

- **Formatting and lint:** `cargo fmt --all -- --check` and
  `cargo clippy --locked --features runtime-shaders -p flick --all-targets -- -D warnings`
  passed.
- **Desktop tests:** `cargo test --locked --features runtime-shaders -p flick`
  reported 476 passing tests and 21 ignored. The localization tests cover
  exact catalog coverage, stale keys, numbered placeholders, English fallback,
  and preferred-language matching. The appearance round-trip test saves a
  language override.
- **Backend and workspace tests:** `cargo test --locked --workspace --exclude flick`
  reported 271 passing tests and 5 ignored. Transfer tests used local fixtures and
  loopback peers.
- **Desktop build:** `cargo build --locked --features runtime-shaders -p flick`
  passed as a development build.
- **Running desktop:** A temporary startup driver opened Settings with isolated
  German and Japanese profiles at 1100 × 740. Captures from the locked macOS
  session showed the translated sidebar, Appearance page, language choices,
  and restart message. A second capture showed the corrected German style
  label. A Russian capture at 760 × 740 showed the language choices and style
  tiles wrapping. A separate launch with the System preference also opened a
  window. The driver was removed after capture.
- **Font fallback:** GPUI's macOS text system uses Core Text's shaped font runs.
  A Core Text probe using Flick's bundled Inter and Geist fonts returned
  system CJK glyph runs for Japanese, Simplified Chinese, and Korean samples.
  The Japanese Settings capture also showed the Chinese and Korean language
  names.

Interactive playback and native Windows and Linux locale selection were
unverified.
### Local MKV playback through AVFoundation on 2026-11-30

Apple silicon Mac mini (M6), macOS 27.2, Rust 1.99.0, FFmpeg 7.0 from `~/.local/bin`, and the shipping libmpv 0.42.0 from `/tmp/flick-dmg/fw`. The console was screen-locked.

**Backend tests**

- `cargo fmt --all -- --check` and `cargo clippy --locked --features runtime-shaders -p flick --all-targets -- -D warnings` passed. `cargo test --locked --features runtime-shaders -p flick` passed 479 tests, with 25 ignored. Unit tests cover MP4 box sizes, fragment offsets, signed composition offsets, decode-time continuity, legacy AAC configuration, and audio timestamp rounding.
- `cargo test --locked --features runtime-shaders -p flick real_mkv_hls -- --ignored` passed both tests. FFmpeg generated 10-second H.264/AAC, default open-GOP x265 HEVC/AC-3, H.264/E-AC-3, and H.264 with two AAC tracks, a non-default SRT track, and chapters. The Dolby fixtures used 5.1 audio. The test requested each clip's last fragment first and checked each `init.mp4` plus fragment with `ffprobe -v error -show_frames`. A separate headless AVPlayer process reached ready, advanced past 2 s, sought to the middle within 0.5 s while paused, then resumed and advanced another second on each fixture. These tests used local files and loopback HTTP.
- The broader `real_ -- --ignored --test-threads=1` run with the shipping libmpv and `FLICK_AUDIO=null` passed 21 tests. The existing `real_live_text_reads_the_frame` failed with “Vision could not read the frame” on this branch and on the same fixture at its base, `7ac4221`.
- Full desktop Clippy cross-checks stopped in C dependencies. Linux lacked `x86_64-linux-gnu-gcc` and Windows lacked SDK headers such as `windows.h`. A temporary harness linted the portable remuxer and the non-macOS engine path with `-D warnings` for both `x86_64-unknown-linux-gnu` and `x86_64-pc-windows-msvc`.

**Desktop build and playback**

- `cargo build --locked --features runtime-shaders -p flick` passed. The unbundled development binary presented the MKV fixture through AVFoundation without an Info.plist. `scripts/package-macos.sh --skip-build --no-dmg` built and verified an ad-hoc signed test bundle from a release `runtime-shaders` build. Its Info.plist had `NSAppTransportSecurity.NSAllowsLocalNetworking=true`, and the bundled app also presented the MKV through AVFoundation.
- A temporary command driver exercised the desktop player. The fixture exposed both chapters, audio tracks 1 and 2 with 2 selected, and subtitle track 1. At a paused position of 2.50 s, `add chapter 1` moved to 5.00 s through AVFoundation. Selecting audio 1 reopened the MKV in libmpv with audio 1 selected at 5.00 s, still paused. Selecting subtitle 1 on a fresh open did the same at 3.00 s. `screenshot-to-file` handed over at 4.00 s and saved a 320×180 PNG. Playback was exercised through the window's commands and presentation layer on a locked session.
- The 4K60 H.264 comparison used the same 38 s MKV in both engines. FFmpeg copied the 4K60 benchmark video into Matroska with a generated AAC tone. Muted release builds played in a 1920×965 window. After about 5 s of warm-up, `ps -o time` recorded 0.77 CPU seconds over 20.02 s (3.85% of a core) through AVFoundation with HLS remuxing and 1.79 CPU seconds over 20.01 s (8.94%) through libmpv. AVPlayer reported zero dropped frames across the sample. libmpv presented about 300 GPU frames per 5 s and its output-drop count was unchanged during the sample. The measurement covers Flick's process.

### VLC parity: GPU presentation, player features, and integration on 2026-11-30

On the Mac mini (Apple M6, macOS 27.2, screen locked) with Rust 1.99.0, on branch `t3/vlc-feature-parity`. libmpv for the real tests and the app was the shipping 0.1.2 DMG's own `Contents/Frameworks` (libmpv 0.42.0, FFmpeg 9.0.2), loaded with `DYLD_LIBRARY_PATH` and `FLICK_MPV_LIBRARY`. Fixtures were generated with FFmpeg 7 (`h264_videotoolbox`, `hevc_videotoolbox`).

**Backend and unit tests**

- `cargo fmt --all -- --check`, `cargo clippy --locked --features runtime-shaders -p flick --all-targets -- -D warnings`: pass.
- `cargo test --features runtime-shaders -p flick`: 460 passed, 20 ignored. `cargo test --locked --workspace --exclude flick`: 271 passed.
- Real libmpv tests (`-- --ignored`): `real_gpu_presentation_shows_upright_frames_on_the_layer` (OpenGL into IOSurfaces, upright red-over-blue, one report per picture, `hwdec-current` = `videotoolbox`), `real_picture_adjustments_repeat_and_screenshot` (every software filter and effect, zoom, Bwdif), `real_audio_effects_and_visualizations` (every audio effect and stereo mode, channels, passthrough, pitch; each visualization draws a picture), `real_rotated_files_render_upright`, and 14 others pass. `real_first_picture_is_detected_without_the_update_flag` and `real_live_text_reads_the_frame` fail with these generated fixtures on unchanged `main` (774560c) too.
- Not cross-compiled: `ring` and `aws-lc-sys` need C cross compilers. Windows and Linux are left to CI.

**Desktop build and interactive checks** (`runtime-shaders` debug and release builds, run unbundled with a temporary screenshot driver that is not committed; captures with `screencapture -l`)

- GPU presentation: 1080p and 4K video on the native layer under the controls; the layer hides in the library, moves into picture in picture and back.
- Video panel: sepia, wave, and mirror shaders; a quarter turn with a 4:3 crop and contrast through `video-rotate`, `video-crop`, and `contrast`; 2× zoom. A 2:1 equirectangular clip named as 360° opens in the 360° view, upright and undistorted, and looks around.
- Network streams: a local `udp://127.0.0.1` MPEG-TS stream plays; Record saved 4.7 s of it to an H.264 MKV; a bookmark was saved and listed; the sleep timer panel draws.
- Convert / Save: the playing 60 s 1080p file to H.264 MP4 with progress; output valid. Stream on this network: VLC 3.0.24 played the link, seeking to 40 s.
- Discs: a generated `VIDEO_TS` folder plays its main title through `lavf://concat`. Blu-ray and audio CDs were not tried (no disc). Capture: `Capture screen 0` opens with NV12, then libmpv stops on repeated EAGAIN; no frames come from a locked screen, so capture is unverified.
- Archives: a ZIP plays its first video, titled by its entry.
- Web remote: 401 without the password; JSON status, pause, VLC-API `seek&val=50%`, and `volume&val=128` reach the player; library and playlist listings.
- mpv scripts: a Lua script loaded, showed an on-screen message, wrote a file on `file-loaded`, and its `y` binding ran from a forwarded key; `q` no longer reaches mpv's built-in quit. The JSON IPC socket answered `get_property`.
- Command line: `--start 20 --volume 50 --speed 1.5 --repeat` with two files applied (checked over IPC); a second launch handed its file to the running Flick and exited in 0.02 s.
- Network page: Internet Radio lists live radio-browser.info stations with favicons and details; Media Servers says none answered (no DLNA server here). Messages page lists both logs.
- CI after the AVFoundation engine: Linux and Windows clippy rejected a `return` that ends `Native::property` once its macOS-only block is compiled out; fixed. Since no local Windows or Linux build is possible (ring and aws-lc need cross compilers), `av_engine.rs`, `global_keys.rs`, and `announce.rs` were then linted for `x86_64-unknown-linux-gnu` and `x86_64-pc-windows-msvc` in a harness crate with stub types (`cargo +1.99.0 clippy -- -D warnings`): clean. Two existing timing tests failed once each under load and passed on rerun: `library_files::…ten_thousand_offline_entries_at_500ms_tick` on the Windows runner at `15ede0e`, and `services::…held_lock_reports_complete_roots_and_explicit_retry_restores` locally while another agent built in parallel (five solo runs and two full-suite runs passed).
- Teletext pages: `pages_are_browsed_as_they_were_at_a_time` passes. Each version is dated from the header that began it, the right one is shown for a time, and mosaic codes and blast-through capitals decode. `real_recording_declares_its_subtitle_pages` now also finds more than 50 browsable pages in VideoLAN's NTV recording, each 25 rows of 40 columns. In the app the recording opened in libmpv with 486 pages. Page 100 showed NRK2's front page, with its header and clock, the logo in block graphics, headlines, and the index; page 101 showed the domestic news index with Norwegian letters and its footer row. A first panel cut off the last rows; the text is now 10 points on 12.
- Packages in CI (`b972444`): the Windows zip and the Linux tarball and `.deb` were built, and each packed Flick played the generated test video headless with `--smoke-test` (Windows with only its own `libmpv-2.dll`, Linux with the system's `libmpv2`; the `.deb` installed and played too). The Apple-silicon DMG passed as before. The Intel DMG built and passed its bundle check on `macos-15-intel`, then failed hiding Homebrew before its playback check: `/usr/local` is root-owned there, so the step now uses `sudo mv`. At `a532f4b` all eleven checks passed, among them the Intel DMG with its playback check, the Windows zip, the Linux tarball and `.deb`, and the native builds and tests on Windows, Linux, and macOS.
- MKV memory: a 4K60 MKV through AVFoundation measured 697 MB RSS (VLC 203 MB). `footprint` showed 411 MB, against 86 MB for the same video as MP4 and VLC's 213–218 MB, in CoreMedia's pool and large mallocs: about 2,100 sample buffers alive after 30 s. Capping AVPlayer's read-ahead at 8 s, `Cache-Control: no-store`, and 2-second segments made no difference. Over 80 s it peaked at 433 MB around 40 s, then fell to 193 and 124 MB: AVPlayer keeps a backward buffer and trims it, so it isn't unbounded. CPU on that file: Flick 3.3% of a core, energy 5.6; VLC 7.7%, energy 12.3.
- Puzzle: `the_puzzle_shuffles_swaps_and_solves` passes (a shuffle is never solved, swaps by two clicks restore it, and the tile order packs into three shader parameters). In the app, turning the puzzle on handed the 1080p clip from AVFoundation to libmpv and showed 16 shuffled tiles with a gold outline on the picked one. A first version declared 17 shader parameters, which libmpv refused ("Shader defines too many parameters"); the order now travels packed in three.
- Teletext subtitles (`teletext.rs`): the decoder was first prototyped in Python against VideoLAN's `mpegts+h264++dvbsub+NTVstream8192.ts`, a Scandinavian DVB recording. Hamming 8/4, DVB bit order, odd parity, page headers, and national characters decoded its pages into readable Norwegian ("Brevik Construction AS søker"). Its subtitle pages 690–693 (Swedish, Norwegian, Danish, Finnish) were declared but carried no text while recording. `real_recording_declares_its_subtitle_pages` finds those four pages in that file (0.08 s for 89 MB). Unit tests build an MPEG-TS from the spec (PAT, PMT with a teletext descriptor, PES, packets): two subtitles become cues at the right times with ø and å, repeats merge, and boxed text and parity are handled. In the app, an FFmpeg H.264/AAC MPEG-TS with page 691 injected by a script (PMT rewritten with its CRC) opened in libmpv. macOS 27's AVFoundation also plays MPEG-TS but skips teletext and DVB subtitles, so recordings declaring either now stay on libmpv. Flick logged two cues and added the track "Teletext 691 (nor)"; selected, it showed "Hei på deg, Flick!" at 4.7 s and the two-line second subtitle at 8.7 s.
- Converted stream output: `serves_a_folders_files_as_they_appear_and_nothing_outside_it` (flick-cast) passes: a folder's playlist is served with `no-cache`, a segment written later is served, and `..%2F`, `%2E%2E%2F`, hidden, and missing names get 404. `real_converted_stream_serves_hls_segments` (libmpv) passes: the first 4 s HLS segment of the 1080p clip was ready 0.87 s after starting from 2 s, and fetched over HTTP as MPEG-TS. In the app, Stream Converted on the 1080p clip at about 15 s gave a link whose playlist listed 12 segments 8 s later; VLC 3.0.24 played it (`playing`, 45 s long, 268 pictures displayed, none lost). A first try returned 404: the encoder's thread had owned the folder and deleted it when the 10×-speed conversion finished; the stream now keeps it.
- SRT streams (`srt_relay.rs`): `srt_addresses_read_as_libsrt_does` and `packets_from_an_srt_sender_reach_the_local_port` (an `srt-tokio` listener's 20 packets arrive in order at libmpv's UDP port) pass. In the app, with an ignored test serving a 25 s H.264/AAC MPEG-TS file over SRT at 3.4 Mb/s, `srt://127.0.0.1:9711?latency=200` connected as a caller and played in hardware (`mpegts`, 1280×720, `videotoolbox`), first picture 1.3 s after opening, clean frames at 21.9 s of 23.8 s.
- AVFoundation engine (`av_engine.rs`, `engine_ui.rs`): profiling first showed where VLC won. Counting each player's process, `VTDecoderXPCService`, and WindowServer while the 4K60 clip played: a bare AVPlayer harness 2.5% + 5.9% + 6.7%, VLC 7.2% + 11.8% + 22.7%, Flick on libmpv 14.6% + 12.1% + 26.0%. Rendering every frame was confirmed necessary (300 presented in 5 s at 60 fps), skipping the Core Animation commit saved only 0.2 points, and mpv's own Vulkan/MoltenVK output embedded with `wid` cost more (13.9% with `profile=fast`). In the app, the 1080p clip opened through AVFoundation, first picture in 144–382 ms; pause, two quick seeks (3.96 → 23.96 s), volume down (80 → 70), and resume all applied; turning on sepia handed playback to libmpv at 25.95 s, which showed its first picture in 349 ms and played on with sepia. The S key saved a 3840×2160 PNG of the HDR10 clip through `AVAssetImageGenerator`. Two 3-second clips: the first ended held at 3.00 s, paused, end of file set; the up-next countdown opened the second through AVFoundation, playing (a first run started it paused, since fixed). Library and back, and picture in picture, showed AVFoundation's picture. Back to back with VLC (release build, 20 s after warm-up):

  | Clip | Flick CPU / energy / GPU / RSS | VLC CPU / energy / GPU / RSS | Flick app / decoder / WindowServer | VLC app / decoder / WindowServer |
  | --- | --- | --- | --- | --- |
  | 1080p30 H.264 | 1.7% / 3.5 / 3% / 168 MB | 3.9% / 5.1 / 7% / 182 MB | 2.2 / 1.6 / 6.5% | 4.9 / 4.5 / 21.5% |
  | 4K60 H.264 | 2.7% / 5.2 / 2% / 173 MB | 5.7% / 9.3 / 10% / 210 MB | 3.4 / 4.0 / 6.5% | 7.1 / 8.9 / 21.5% |
  | 4K30 HDR10 HEVC | 1.9% / 3.8 / 2% / 177 MB | 3.5% / 4.1 / 9% / 192 MB | 2.4 / 1.4 / 7.0% | 4.3 / 2.1 / 21.0% |

  Launch to first picture, three runs: Flick 828, 825, 829 ms; VLC 1295, 1300, 1079 ms. Unit tests cover which properties and commands stay with AVFoundation, mpv's cubic volume, and subtitle files beside a video. EDR on an HDR display was not seen; this Mac's display has none.
- CI (GitHub Actions, PR #39): at `65a38d1` the Windows desktop build failed on two warnings denied as errors, for code only Unix used (`web_remote::addresses` and the single-instance hand-off). At `081100d`, with addresses from `if-addrs` and a loopback hand-off on Windows, all six native jobs passed: clippy, tests, and a release build of the desktop app on Windows, Linux, and macOS, and the crates without the desktop app on each. The macOS package job passed. At `f3b27f2` macOS failed once on `turning_downloads_on_restarts_a_server_that_started_without_them`, a timing race in the test (storage reported after the capabilities); it now waits for both, and passed three local runs. The Windows hand-off and network addresses were compiled and linted there, not run.
- Screen reader announcements: with `FLICK_SCREEN_READER=1` standing in for VoiceOver, opening the 1080p clip, pausing, three volume-down keys, and opening a missing file logged and posted "Playing long1080.mp4", "Paused", "Volume 65%" (once, after the keys settled), and the open error, through `NSAccessibilityPostNotificationWithUserInfo`. The first run panicked on a mistyped `NSDictionary` argument, which objc2's message check caught; fixed. VoiceOver itself was not running, so speech was not heard. Unit tests cover what is spoken and when.
- Visualizations: `real_audio_effects_and_visualizations` passes with the three new ones (trails, histogram, stereo field): each draws a picture. Captures with a stereo two-tone clip over pink noise showed each, and showed that the waveform, vectorscope, meter, trails, and histogram had drawn over libmpv's checkerboard, because they output transparency; they are now flattened onto black. A phase meter was tried and dropped: it filled only a thin band.
- Global keys (macOS): with Settings › Playback › Control playback from any app on, Flick registered all eight ⌃⌥⌘ keys with `RegisterEventHotKey` (no warnings). Keys posted with `CGEventPost` from another process did nothing, because the console session was locked and the lock screen takes keyboard events. A temporary driver command (not committed) then sent Carbon `kEventHotKeyPressed` events with Flick's hot-key IDs to the application target: Space cycled pause, ↓ took the volume from 80 to 70, → seeked from 3.7 s to 13.7 s, and Space paused again. A real key press on an unlocked desktop was not tried.
- Single-pass rendering: standard-range video without effects or high-quality scaling now sets libmpv's `gpu-dumb-mode=yes`, which draws straight to the screen. A sample of the render thread had shown its time going to intermediate framebuffer passes (`finish_pass_fbo`), each a separate Metal encoder under OpenGL-on-Metal, even though Flick's settings meet libmpv's automatic conditions for that mode. In the app: the 4K60 clip set `gpu-dumb-mode="yes"` once its Color row read `bt.709 · bt.1886`, the HDR10 clip (`bt.2020-ncl · pq`) kept `"auto"`, and turning on sepia went back to `"auto"` with the shader drawn. A quarter turn, a 4:3 crop, and 2× zoom drew correctly in single pass. `only_standard_range_video_draws_in_one_pass` covers the color rule.
- Performance against VLC 3.0.24 again, each pair back to back (release builds, 20 s after warm-up, `sample.sh`: CPU time, averaged `IOAccelerator` utilization, `top` energy impact):

  | Clip | Flick CPU / GPU / RSS / energy | VLC CPU / GPU / RSS / energy |
  | --- | --- | --- |
  | 1080p30 H.264 | 5.0% / 5% / 191 MB / 8.6 | 4.0% / 9% / 183 MB / 5.1 |
  | 4K60 H.264 | 10.4% / 5% / 238 MB / 14.3 | 5.6% / 10% / 207 MB / 9.1 |
  | 4K30 HDR10 HEVC | 6.0% / 9% / 262 MB / 7.4 | 3.5% / 9% / 192 MB / 3.9 |

  Forcing single pass on the 4K60 clip in two alternating pairs took CPU from 15.3% and 14.4% to 13.2% and 13.0% (`split.sh`, 15 s) and GPU from 21–22% to 9–10%. `vd-lavc-threads=1` changed nothing measurable. A render-thread sample put its busy time in libmpv's draw (shader passes, then mapping each VideoToolbox frame into OpenGL with `CGLTexImageIOSurface2D`) and the Core Animation commit.
- Gapless playback: `real_gapless_songs_join_without_a_break` (libmpv only, generated WAV tones) passes three runs. Two phase-continuous 1.5 s tones queued with `set_next` play as one: no end-of-file for the first, loading the second takes it over (one playlist entry left), the PCM recording is 3.0000 s with no sample jump larger than the tone's, and the real-time null output starts once, where opening the second at the end of the first, as before, starts it twice. In libmpv's log the second song started 2 ms after the first finished decoding, 0.11 s before its sound ended. In the app, an M3U of three songs went 1 → 2 → 3 through the handoff, titles and queue following, with one `starting AO` in `mpv.log`. VLC 3.0.24 with `--aout=afile` over the same two files wrote only the second (3.000 s): its output was reopened for it.
- Overlays: with a marquee of `$t · $T / $D · $H` at bottom left and an 80% transparent PNG logo at top right, the 1080p clip showed the title, live time, duration, and clock and the logo over the picture on the GPU layer; a centered marquee and a 50% bottom-left logo drew the same on the software renderer (`FLICK_PRESENTATION=software`). Settings › Overlays drew its five rows. Unit tests cover the placeholders, ASS markup stripping, logo corners, and premultiplied BGRA scaling.
- Video wall (`video_wall.rs`, `video_wall_ui.rs`): `tiles_run_left_to_right_then_down`, `the_wall_keeps_the_picture_shape_and_fits_the_area`, and `a_tall_area_fits_by_width_and_odd_aspects_fall_back` pass. In the app, a 1080p `testsrc2` WebM played through libmpv. A 2 × 2 wall opened four 715 × 434 windows titled "Video Wall 1 of 4" to "4 of 4", without taking focus from the player. libmpv's drawing size went from 1280 × 760 to 1430 × 804, the four windows at full detail. Window 1 showed the top-left quarter (red, green, and yellow bars and the timecode), and window 4 the bottom-right (blue, magenta, and cyan, with the checkerboard). The player showed the whole frame, letterboxed. Next an H.264 MP4 played through AVFoundation, and a 3 × 2 wall gave each of six windows its own `AVPlayerLayer` on the same player, at the right sixth: window 1 red and green with the timecode, window 6 magenta and cyan. Opening the WebM with that wall open moved it to libmpv, and the windows followed with the new picture. **Off** closed the windows and returned drawing to 1280 × 760. Closing a wall window by hand was not tried, since the locked screen takes no clicks; the check is `isVisible` and not minimized.

**Performance against VLC 3.0.24** (release builds; both windows about 1920×965; 20 s after warm-up; CPU from `ps` user+system time; GPU from `IOAccelerator` "Device Utilization %"; energy from `top`'s POWER; drops from mpv's `frame-drop-count` and VLC's HTTP `stats`)

| Clip | Flick CPU / GPU / RSS / energy | VLC CPU / GPU / RSS / energy |
| --- | --- | --- |
| 1080p30 H.264 | 5.4% / 8% / 191 MB / 8.7 | 4.1% / 10% / 181 MB / 5.4 |
| 4K60 H.264 | 12.2% / 28% / 237 MB / 16.3 | 5.6% / 8% / 209 MB / 7.0 |
| 4K30 HEVC 10-bit PQ | 11.6% / 20% / 239 MB / 15.6 | 3.2% / 3%, but 0 frames displayed of 372 decoded |

Correction, the same day: that HEVC fixture (encoded with `hevc_videotoolbox`) is malformed. FFmpeg 9's software decoder rejects its slices ("Invalid slice cx qp offset"), and VideoToolbox decoded it to 8-bit NV12 with no color tags, so Flick showed it as BT.709 SDR without tone mapping, and VLC's empty picture says nothing about HDR. A conformant HDR10 clip (`libx265`, Main 10, BT.2020/PQ, mastering metadata, `ffmpeg -f null` decodes it cleanly) plays in both: VLC displayed 478 frames in 15 s with none lost, and Flick decodes it to 10-bit `p010` tagged `bt.2020/pq` and tone-maps it. The table below replaces these rows.

- Flick's software path, for comparison, took 140.5% of a core at 4K60 H.264 (385 MB). Hidden GPU timer queries saved about 1 point; mpv's own Vulkan output in its own window measured 13.2%.
- Steady-state drops: 0 over 10 s at 4K60 for Flick; the drops above happen while the window resizes at open. VLC lost none.
- Launch to first picture, 1080p H.264, three runs: Flick 866, 867, 878 ms (process start to the log line); VLC 1053, 1077, 1304 ms (polled through its HTTP interface).
- Converting the 60 s 1080p clip to H.264 MP4: Flick 5.0 s (`h264_videotoolbox` through libmpv's encoder); VLC 52.7 s (`#transcode{vcodec=h264}`, x264).
- The screen was locked throughout, so neither app's window was composited; both still rendered every frame. Interactive playback on an unlocked display, audible sound, and battery use were not measured. HDR EDR output was not built.

### Desktop Network page on 2026-11-30

- **Formatting and lint:** `cargo fmt --all -- --check` and
  `cargo clippy --locked --features runtime-shaders --all-targets -- -D warnings`
  passed on Apple silicon macOS with Rust 1.99.0.
- **Workspace tests:** `cargo test --locked --features runtime-shaders --all-targets`
  passed 700 tests, with 24 ignored.
- **Backend tests:** The 15 `flick-network` tests covered SSDP reply parsing,
  DNS-SD share records, paged UPnP browsing, Radio Browser requests and click
  reports, and podcast search and feeds. They used generated data and loopback.
- **Desktop tests:** 430 passed, with 20 ignored. The new tests covered fast and
  delayed results, cancellation, retry, UPnP resource selection, share
  deduplication, ordering 10,000 radio results, local artwork bytes, and
  favorites and subscriptions surviving a settings save and reload.
- **Desktop build:** `cargo build --locked --features runtime-shaders --package flick`
  passed with the development shader feature.

The Network page was not exercised in a window. Live local discovery, system
share mounting, the public directories, interactive playback, keyboard focus,
and layout at different window sizes and text scales remain unverified.

### Desktop TV playback on 2026-11-30

Checks ran on Apple silicon macOS with Rust 1.99.0.

- `cargo fmt --all -- --check`, `cargo clippy --locked --features runtime-shaders --all-targets -- -D warnings`, and `bash -n scripts/package-macos.sh` passed.
- `cargo test --locked --features runtime-shaders --all-targets` passed. Eight desktop unit tests cover SRT conversion, source and URL selection, format errors, stale session events, and returning to the computer at the last valid position.
- The backend tests used generated loopback fixtures for Cast playback commands and media serving, and for UPnP transport and volume calls. The UPnP fixture also checks the poster URL in DIDL-Lite. Discovery tests use synthetic records and packets.
- `cargo build --locked --features runtime-shaders --bin flick` produced an arm64 macOS debug executable with runtime shaders.

The Play on panel's loading, empty, retry, and long-name layouts were reviewed in code. Desktop interaction, live discovery, playback on a physical receiver, and a shipping build remain unverified.

### Desktop music, tags, and playlists on 2026-11-30

Validation ran on Apple silicon macOS with Rust 1.99.0.

- Formatting and lint passed with `cargo fmt --all -- --check` and
  `cargo clippy --locked --features runtime-shaders --all-targets -- -D warnings`.
- `cargo test --locked --features runtime-shaders --all-targets` passed
  697 tests, including 427 desktop unit tests. The run skipped 24 opt-in tests.
  Desktop unit tests cover mixed-media import, loading older settings,
  album order, music search and sorting, tag edit values, JPEG cover caching,
  and playlist queue mapping with URLs and repeated CUE paths. Existing
  transfer integration tests use generated fixtures and explicit local peers.
- The desktop development binary built with
  `cargo build --locked --features runtime-shaders -p flick`.

The GUI, file dialogs, audible playback, and CUE transitions were untested.
The existing actor loads one file at a time. Flick advances music directly
at EOF without the episode countdown, and native playlist prefetch and
sample-accurate gapless playback would require changes to that load path.
Flick seeks to a CUE entry's start after libmpv reports the file loaded and
checks its end in the player tick.

### Playback remote crate on 2026-11-30

Backend checks passed on Apple silicon with Rust 1.99.0.

- `cargo fmt --all -- --check`
- `cargo clippy --locked -p flick-control --all-targets -- -D warnings`
- `cargo test --locked -p flick-control` ran 11 integration tests on loopback.
  They cover authentication, snapshots, command delivery and backpressure,
  long-poll wakeups and timeout, VLC HTTP mappings and response shapes, poster
  bytes, HTML delivery, and listener shutdown.
- `cargo check --workspace --exclude flick` updated the lockfile and passed.
  `cargo check --locked --workspace --exclude flick` also passed.
- `node --check` passed for the script extracted from the embedded page.

Desktop build, phone browser interaction, third-party VLC remote clients, and
interactive playback were untested in this run.

### Google Cast library on 2026-11-30

**Backend checks on Apple silicon macOS with Rust 1.99.0**

- `cargo check -p flick-cast` passed after resolving the new dependencies in `Cargo.lock`.
- `cargo fmt --all -- --check` and `cargo clippy --locked -p flick-cast --all-targets -- -D warnings` passed.
- `cargo test --locked -p flick-cast` passed 15 tests. The Cast receiver mock used loopback TLS and a generated self-signed certificate. The tests covered playback commands, WebVTT load metadata, out-of-order replies, heartbeat timeout, socket loss, malformed framing, and synthetic mDNS TXT records. The HTTP tests used generated loopback fixtures, including a sparse file to check ranges past 4 GiB.
- `cargo check --locked --workspace --exclude flick` and `cargo doc --locked --no-deps -p flick-cast` passed.

Desktop builds, live mDNS discovery, and interactive playback on a Cast device remain unverified.

### Playlist and media tag libraries on 2026-11-30

Backend checks passed on macOS arm64 with Rust 1.99.0.

- `cargo fmt --all -- --check`
- `cargo clippy --locked -p flick-core -p flick-tags --all-targets -- -D warnings`
- `cargo test --locked -p flick-core -p flick-tags` passed 20 core tests and 10 tag tests. The FFmpeg case is opt-in.
- `cargo test --locked -p flick-tags mp4_family_reads_and_writes_tags_with_or_without_audio -- --ignored` passed with FFmpeg 7.0.
- `cargo check --workspace --exclude flick` updated the lockfile and passed. `cargo check --locked --workspace --exclude flick` also passed.
- `cargo tree --locked -p flick-core -p flick-tags --edges normal` confirmed both libraries are free of GPUI and libmpv dependencies.

Playlist tests cover M3U/M3U8, PLS, XSPF, ASX, WPL, and CUE, including legacy encodings, relative paths, escaped file URLs, XML entities, malformed input, and CUE pregaps and file boundaries. The M3U8, PLS, and XSPF writers are checked by reading their output.

The tag tests build WAV, FLAC, and MP3 files in memory. They check properties, tag and cover edits, clearing fields, preserving unrelated tags, and retaining the original file after a failed edit. The opt-in test generates M4A and MP4 files with AAC and M4V and MOV video without audio. It checks tag round trips and compares compressed stream hashes after edits. The MOV fixture uses iTunes-style `ilst` tags, the tag format Lofty handles in that container, and verifies that the original QuickTime title data survives.

Desktop build and interactive playback were outside these checks.

### Network media library on 2026-11-30

The backend checks ran on macOS arm64 with Rust 1.99.0.

- `cargo test -p flick-network` passed and refreshed `Cargo.lock`.
- `cargo fmt --all -- --check` and `cargo clippy --locked -p flick-network --all-targets -- -D warnings` passed.
- `cargo test --locked -p flick-network` passed 15 fixture tests and one compile-only documentation example. The tests used loopback HTTP servers for UPnP descriptions, SOAP browsing and renderer actions, Radio Browser, podcast feeds, and iTunes search. SSDP and mDNS tests used in-memory packets and records.
- `cargo check --locked --workspace --exclude flick` passed. The locked dependency tree for `flick-network` contained no GPUI or libmpv packages.

Live multicast, public directory requests, desktop builds, and interactive playback were outside this validation.

### Player motion and states on 2026-11-29

Batch 1 of the motion and state work, the player, on `motion.rs`:
- **Controls:** the fade is a `motion::Fade` that reverses from its current value: in over `HUD_IN`, out over `HUD_OUT`. The controls slide `SLIDE` px through `Shift`, paint-only. Once fully hidden they aren't drawn, so nothing invisible is hit tested. Subtitles stay lifted until the fade-out ends.
- **Opening:** `player_ui::OpenState` (idle, opening, shown, failed with a reason) replaces reading the dismissible error banner.
  - "Opening *title*…" with the spinner and Back appears only after `LOADING_DELAY`, through `Delayed`, started at load and checked by a timer.
  - The first frame replaces it at once.
  - A libmpv error before the first frame fails the open in place, with Try Again and Back, whatever the banner does. Failures before libmpv accepts a load (a missing file, a refused load) still go to the banner, since they never became the player's video.
- **Buffering:** `Delayed::update_with(BUFFERING_SHOW, BUFFERING_HIDE)`, updated in the tick so a change in buffering alone redraws. The pill has the spinner and fades in over `NOTICE_IN` and out over `NOTICE_OUT`.
  - `Delayed::update_with` now hides only after the work has been over for `hide_after`. Before, it timed from when the indicator appeared, so one blink of data during a long stall dropped the pill.
- **Picture in picture:** the hover controls and dimmer follow a `Fade` (`PANEL_IN`/`PANEL_OUT`). The window shows its own buffering pill, the main window doesn't add one over its placeholder, and opening it no longer shows a status that repeats the placeholder.
- **Timeline preview:** it reserves the 192×108 frame box before the first preview decodes, and is clamped 8 px inside the player's edges. It fades in over `PREVIEW_IN` (110 ms) and out over `PREVIEW_OUT` (90 ms), from its last position. In the Mac, Cloudflare, and Vercel controls the knob also shows on hover, through a group-hover style.
- **Spinner icon:** `chrome_ui::spinner` turned `rotate-cw`, which in the default icon set is a "skip 10 seconds" glyph with "10" drawn inside. It now turns a new `loader` icon, one 270° arc drawn for this change, in the default, Phosphor, and Lucide sets (PostHog falls back to the default).

Tested on branch `t3/player-motion-state-polish`, on top of `t3/motion-foundation` (`d36c8dc`), on the Mac mini. Then rebased onto `main` at `46548cf`, which adds only #32's README, screenshot, and validation entry, so the tested code is unchanged.

**Backend and unit checks**
- `cargo fmt --all -- --check` passed. `cargo clippy --locked --features runtime-shaders --all-targets -- -D warnings` and `cargo clippy --locked --no-default-features --all-targets -- -D warnings` passed.
- `cargo test --locked --features runtime-shaders --all-targets` passed:
  - 141 library unit tests
  - 351 desktop unit tests (17 ignored), 6 more than the foundation's 345
  - 18 HLS, 8 pairing, 23 server, 7 transfer-route, and 9 transfer tests
- New unit tests:
  - `OpenState`:
    - a failed open stays failed, through a later error, until the next open
    - errors after the first frame, or with nothing opening, go to the banner
    - a frame after a failure wins and hands the reason to the banner
  - The preview's left edge centers on the pointer, clamps 8 px from each window edge, and centers in a window narrower than the card.
  - `Delayed` buffering: blinking `paused-for-cache` never shows the pill, a 300 ms stall does, and a blink of data mid-stall doesn't drop it. It goes 250 ms after data flows again.
  - `Fade::visible`: true while heading up or fading out, false once settled at 0, and immediate under reduce motion.

**Desktop build:** `cargo build --locked --features runtime-shaders --bin flick` (debug, runtime shaders, not a shipping build).

**Captures:** throwaway profiles, IINA's libmpv from `/private/tmp/iina-mpv.bIml/fw`, `FLICK_AUDIO=null`, 1000×620 windows, dark scheme, screen locked, with the temporary screenshot driver (removed before committing).
- **Driver stand-ins:**
  - `open` called `Flick::open`, `stream` `open_stream`, `back` `handle(Control::Library)`, `retry` `retry_open` (Try Again's handler), `dismiss` `handle(Control::DismissError)`, and `pip` `handle(Control::Pip)`.
  - Pointer movement and timeline hover were real `mouseMoved:` NSEvents sent to GPUI's view, so the real handlers ran: the root's mouse move, the timeline's mouse move and hover, the knob's group hover, and picture in picture's hover.
  - The HUD durations were multiplied by 5 for the hide and reversal captures only.
- **Fixtures:**
  - `~/Movies/flick-test/Flick Test 1080p.mp4`
  - 400 KB of random bytes named `Broken Clip.mp4`
  - a loopback Ruby server serving that clip either after a 3 s delay, or with its first 6 MB fast and then 350 KB/s
- **macOS style, full motion:**
  - **Fast local open:** at 100 ms black with the title bar, at 200 ms the controls, at 500 ms the picture. No "Opening" was seen.
  - **Slow open (3 s server delay):** nothing at 150 ms, "Opening 127.0.0.1 video…" with the spinner and Back fading in at 400–500 ms, steady at 800–1000 ms, and the picture at once at 3.9 s.
  - **Controls hiding:** captured partly faded and slid down, with the subtitle still lifted; the subtitle dropped after the fade ended.
  - **Reversal:** moving the pointer mid-hide left the controls at the same partial opacity on the next capture, rising to full over the next captures, with no blink to transparent. Seen twice.
  - **Failed open (`Broken Clip.mp4`):** "Unable to open Broken Clip.mp4", "Playback failed: unrecognized file format", Try Again and Back. It was unchanged after `dismiss`.
  - **Try Again:** ran a second real open (two "Opening video" log lines), showed nothing at 50 ms, and failed again in place by 400 ms.
  - **Throttled stream:** played about 4 s, then the pill faded in with the spinner. It then followed mpv's real stall-and-resume cycles, each about 1 s.
  - **Timeline preview:**
    - Before the first decode, the card had its full size with an empty frame box and the time.
    - After decoding, it centered on the pointer.
    - It was gone 300 ms after the pointer left.
    - The Mac knob showed while hovering and hid after leaving.
  - **Picture in picture:**
    - The main window showed only its placeholder, with no status pill.
    - The window's chrome was nearly full 50 ms after the pointer entered, mid-fade 40 ms after it left, and gone by 400 ms.
    - On the throttled stream the pill appeared in the picture-in-picture window, and the main window showed no pill.
- **Windows style, full motion:** the preview at fraction 0 and 1 stopped 8 px from the window's edges on the full-width bar. Opening and failed states captured.
- **Vercel style, reduced motion:**
  - The knob, hidden until a press in this style, showed on hover, and the preview box was reserved.
  - The controls went from shown to gone between two captures 150 ms apart, with the subtitle dropping at the same time.
  - The opening and buffering spinners were static at the same angle across captures.
  - Opening appeared without a fade.
  - Failed showed "Try again" and Back.
- **Timing:** in this debug build, the first frame of a local open took 249–332 ms. Reopening the clip at its saved position took 660–855 ms.
  - A local open just past 250 ms can show "Opening…" for a few tens of milliseconds before the picture replaces it. Not captured.
  - Reopening took long enough to show it, but the first capture of those reopens ran before the fix that starts the delay at load, so it showed nothing. Not re-captured after the fix.

**Not done**
- No real clicks or key presses: the buttons' handlers were called by the driver. Motion was seen only as stills, not felt.
- No capture of the shown-without-picture state (a file with no video track), a long title or long failure reason, the GNOME, Cloudflare, Linear, or PostHog controls, the light scheme, or the light/dark contrast of the new spinner icon.
- No interactive playback with audio. No release build, and no build with full Xcode.

#### Council round 1 fixes

Everything above is evidence for `0ede2bd`. The council (GPT Sol 5/10, Gemini 6/10, Claude Opus 7/10, all Block) found state and input bugs, fixed in the commit after it:
- **Only fatal errors fail an open.** A new `PlayerEvent::Failed` carries libmpv ending the file with an error, a load libmpv refused, and the playback actor stopping. Refused commands, the event queue overflowing, and a frame that failed to draw go to the banner, and the open keeps waiting.
- **Shown needs a picture.** Each rendered frame says whether libmpv had decoded a picture for that load (`MPV_RENDER_UPDATE_FRAME`, sticky per load). Fills before it, such as a resize's, are skipped, so "Opening…" stays. A file with no video track settles a wait, or a failure, as audio-only.
- **Try Again** moves to Opening at once with a fresh delay, says "Retrying *title*…", and ignores further presses. If the retry is refused before libmpv takes it, the card shows why, not only the banner.
- **The opening card** waits `OPEN_DELAY` (300 ms) and keys its entrance on the wait, not on `open_generation`. Opens from the keyboard (episode shortcuts, media keys, menu items, palette Enter, Enter on a card) appear without an entrance. Focus on its buttons goes back to the player in the frame it disappears.
- **Back with picture in picture** keeps the open, its delay, and buffering. The main window no longer ticks the pill picture in picture draws.
- **Fading controls are inert.** A cover blocks their clicks, hover, and tooltips, lets scrolling through, and turns a move or press into "show them". Picture in picture's fading controls drop their handlers.
- **Controls fade only** (no slide). `HUD_OUT` is 100 ms, under `HUD_IN`'s 120 ms, and a key press shows hidden controls at once.
- **Timeline hover** (`player_ui::TimelineHover`) is dropped when the controls hide, while they aren't drawn, and when the timeline moves under it.
- **Deleting the playing file** resets the open, buffering, and hover state.

Tested on `fix-33` (branched from `0ede2bd`, with `main` at `46548cf`, unchanged), on the Mac mini.

**Backend and unit checks**
- `cargo fmt --all -- --check` passed. `cargo clippy --locked --features runtime-shaders --all-targets -- -D warnings` and `cargo clippy --locked --no-default-features --all-targets -- -D warnings` passed.
- `cargo test --locked --features runtime-shaders --all-targets` passed:
  - 141 library unit tests
  - 359 desktop unit tests (17 ignored), 8 more than `0ede2bd`
  - 18 HLS, 8 pairing, 23 server, 7 transfer-route, and 9 transfer tests
- New or rewritten unit tests:
  - `OpenState`:
    - non-fatal errors leave the open waiting, and only a fatal one fails it
    - audio-only settles a wait and a failed open
    - a retry moves to Opening at once, ignores more presses, carries its wait onto the load it was waiting for, and shows a refusal
    - Back with picture in picture keeps Shown
  - `TimelineHover`:
    - a stale hover is cleared on hide
    - a timeline that moves drops its hover
  - `OPEN_DELAY` is 300 ms: a 280 ms open shows nothing, and a slow one shows the card at 300 ms
  - `HUD_OUT < HUD_IN ≤ 120 ms`
- The ignored real-libmpv tests (`playback::tests::real_*`, 12) passed with IINA's libmpv, including the missing-file and unknown-stream tests, which now expect `Failed`. The shadow and rotation tests needed `clip.en.srt` beside the clip and a rotated copy in `FLICK_ROTATED_VIDEO`.

**Desktop build:** `cargo build --locked --features runtime-shaders --bin flick` (debug, runtime shaders, not a shipping build).

**Captures:** a throwaway profile, IINA's libmpv from `/private/tmp/iina-mpv.bIml/fw`, `FLICK_AUDIO=null`, 1100×740 window, macOS style, dark, full motion, screen locked, with the temporary screenshot driver (removed before committing).
- **Driver stand-ins:**
  - `stream` called `open_stream`, `open` called `Flick::open`, `retry` called `retry_open` (Try Again's handler), `back` called `handle(Control::Library)`, and `pip` called `handle(Control::Pip)`.
  - Pointer moves and presses were real `mouseMoved:`, `mouseDown:`, and `mouseUp:` NSEvents sent to GPUI's view, so the cover's and the buttons' own handlers ran.
- **Fixtures:**
  - a faststart copy of `Flick Test 1080p.mp4`
  - 200 KB of random bytes named `broken2.mp4`
  - a loopback Ruby server switched between answering 500, never answering, and sending the first 3 MB then 4 KB/s
- **Retry card:**
  - The stream answering 500 failed through the fatal path, showing "Unable to open 127.0.0.1 video", "Playback failed: loading failed", Try Again, and Back.
  - With the server then not answering, `retry` ran twice in one batch.
  - At 150 ms the failed card was gone and nothing else showed.
  - At 1.05 s the card read "Retrying 127.0.0.1 video…" with the spinner and Back.
  - The driver's state log showed one wait (attempt 2), so the second press was ignored, and the load libmpv accepted carried that wait on.
- **Refused retry:**
  - `broken2.mp4` failed with "Playback failed: unrecognized file format".
  - The file was then deleted and `retry` sent.
  - At 350 ms the card read "This file could not be opened: …" with Try Again and Back, and the banner said the same.
  - About a second later the library's file watcher saw the file replaced and released playback, so the state went to Idle on Home, which is the delete path.
- **Fading controls take no clicks:** the HUD durations were multiplied by 20 for this capture only.
  - Playing the local clip, a pointer move onto the pause button showed its hover disc.
  - Mid-fade, at about 0.3 opacity, the button under the still pointer had no hover disc, and the state log showed `leaving=true`.
  - A press on the pause button at 0.18 opacity brought the controls back (`controls_shown=true`, target 1), and `paused` stayed false.
  - The next capture showed the pause icon, the time still running (0:12, then 0:13), and the hover disc back.
- **Picture-in-picture buffering after Back:**
  - On the throttled stream, `pip` then `back` left the state at `open=Shown pip=true`.
  - The 480×270 picture-in-picture window showed "Buffering…" with the spinner, and the main window showed Home.

**Reasoned from code only**
- Focus moving back to the player when the open card goes (no key events were synthesized).
- The keyboard-started card appearing without an entrance.
- The main window not ticking the pill while picture in picture draws it: the driver notifies the root every 100 ms, so render counts can't show it.
- A resize before the first picture keeping "Opening…" up: no capture combined a slow first picture with a resize.
- Picture in picture's fading controls without handlers, and the timeline hover being dropped (unit tests only).
- Treating a load libmpv refuses (`Work::Load` failing in the actor, such as a torrent stream when the stream protocol is unavailable) as fatal, alongside the two sources the council named. Without it that open would wait forever.

**Not done**
- No real clicks or key presses. Motion was seen only as stills, at 20× for the fade.
- No reduce-motion, light-scheme, or non-macOS-style captures this round.
- `apps/desktop/tests/playback_actor_backend` (a manual harness crate outside the workspace) got its `PlayerEvent` matches updated but wasn't run. It already fails to build at `0ede2bd`, with 7 errors (`crate::logs`, `AudioDevice`, `media_rows`, and others) unrelated to this change.
- No interactive playback with audio. No release build, and no build with full Xcode.

#### Council round 2 fixes

Everything above is evidence for `86e2423`. The council's round 2 (GPT Sol 6/10, Claude Opus 7/10, Gemini 7/10, all Block) found these, fixed in the commits after it:
- **A first picture is detected without libmpv's update flag.** A headless probe with IINA's libmpv confirmed Sol's finding. A frame handed over while nothing is drawn (the render target is zero until the player sizes the video) becomes libmpv's current frame at its 200 ms flip timeout, and later renders of it carry no update flag. A paused file then never sends another. Each load now has two signals:
  - **Decoded:** a fresh observation of `video-params/pixelformat`, armed at the file's `START_FILE` and dropped at the next load. libmpv reports it only once this file's decoder has produced a frame. `video-params/w` won't do: libmpv answers it from the container before anything decodes.
  - **Handed over:** whether libmpv has handed this load a decoded frame, read from `MPV_RENDER_PARAM_NEXT_FRAME_INFO` (present and not `REDRAW`). The render thread looks on every update callback, even with nothing to draw into.

  A render counts as the picture once the file has decoded one and libmpv has either handed this load a frame or has one waiting. The probe showed the last file's frame being redrawn (`PRESENT|REDRAW`) while the next file starts, so a redraw alone doesn't count. As a fallback, 500 ms after decoding (two flip timeouts) the current frame counts, with a render scheduled for that moment and retried at that pace if rendering fails.
- **Audio-only reads the selected tracks:** sound selected and no selected video track. libmpv leaves a video track listed but unselected when its decoder is unavailable.
- **An end before any picture fails the open.** `PlayerEvent::EndFile` carries libmpv's reason (`EndReason`). End of file, stop, quit, or redirect (a playlist) while the open waits fails it with a reason that fits. The same render error on 3 frames in a row before the first picture fails it too, and fewer go to the banner.
- **Fading controls are inert without a cover.** The full-player cover is gone. While the controls fade out, the title bar and control bar are drawn without click, hover, tooltip, focus, or window-control-area handlers (`Flick::hud_inert`, read by the shared button helpers, `titlebar_area`, and `window_controls`). Clicks fall through to the video, Show Here, the open card, and the drop target. A pointer move or press over the player brings the bars back.
- **Try Again** turns the failure card into "Retrying *title*…" at once: no delay, no entrance, and the same layout, with the reason kept and Try Again dimmed. It clears the banner. Focus stays on Try Again, and the retry's load no longer moves focus to the player, a bug found while capturing.
- **Keyboard origin is passed in.** `open`, `open_stream`, and `open_remote` take a `player_ui::Origin`, carried through path resolution and the remote quality check into `begin_playback`.
  - Menu items and buttons record `ClickEvent::is_keyboard` for their actions.
  - Palette Enter is the keyboard for any row, a stream included.
  - Remote cards, the queue menu, and Try Again pass their click's origin.
- **Timeline hover** keeps the pointer's spot when the timeline's bounds change, measuring it again from the window position. It ends only when the pointer is off the timeline. `player_ui::PreviewRequests` forgets a cancelled request's time, drops its late answer, and shows an image only with the time it was decoded for.
- **Deleting the playing file** returns focus to the window. Picture in picture settles its chrome and buffering fades when reduce motion is on.

Tested on `fix-33b` (branched from `86e2423`), on the Mac mini. `main` then moved twice, and both were merged in: to `d327c78` (#35, overlays and feedback), then `1a4efd7` (#34, library states).
- **Conflicts:** in `chrome_ui.rs`, `library_ui.rs`, `palette_ui.rs`, `player_ui.rs`, `ui.rs`, and this file. The fixes kept their handlers, and #35's `overlays.clicked(event)` calls were kept beside them.
- **Title-bar panels:** #35 shows hidden controls at once when a title-bar panel opens, through `controls_at_once`, keyed on the old fade's `controls_changes` counter. `set_controls_shown` now jumps `controls_fade` to shown for it instead, and the field is gone.
- **#34's conflicts:** in `motion.rs` (its `SWITCH_SLIDE` beside the preview timings, and its public `Fade::running_at` beside `visible`) and this file.
- **After the #35 merge:** formatting, both Clippy configurations, `cargo test --locked --features runtime-shaders --all-targets` (141 library, 390 desktop with 18 ignored, and every integration test), and the 13 real-libmpv tests passed.
- **After the #34 merge:** formatting, both Clippy configurations, and the same `cargo test` (141 library, 415 desktop with 18 ignored, and every integration test), and the 13 real-libmpv tests passed again.
- **Captures:** all taken before the merges.

**Backend and unit checks** (before the merges)
- `cargo fmt --all -- --check` passed. `cargo clippy --locked --features runtime-shaders --all-targets -- -D warnings` and `cargo clippy --locked --no-default-features --all-targets -- -D warnings` passed.
- `cargo test --locked --features runtime-shaders --all-targets` passed:
  - 141 library unit tests
  - 368 desktop unit tests (18 ignored), 9 more than `86e2423`
  - 18 HLS, 8 pairing, 23 server, 7 transfer-route, and 9 transfer tests
- New or rewritten unit tests:
  - Ending without an error (end of file, stop, quit, redirect) fails a waiting open with its reason, and leaves a failure, a shown video, or nothing opening alone.
  - The same render error 3 times in a row is persistent; one-off or changing errors aren't.
  - Audio-only follows the selected video track: decoder unavailable, plain audio, album art, and before selection.
  - A retry shows "Retrying" without waiting for the delay, with the failure card's controls, so Try Again keeps focus.
  - Keyboard origin: Enter in the palette (any row) and a keyboard click (remote cards, menu items, Try Again) open without an entrance.
  - A timeline that moves under a still pointer is measured again, and only one moving out from under it ends the hover.
  - A cancelled preview decodes again on return, its late answer is dropped, and no image is shown with another spot's time.
  - Picture rule (`shows_picture`) and `EndReason` mapping.
- **Real libmpv:** all 13 `playback::tests::real_*` passed with IINA's libmpv (`--ignored --test-threads=1`).
  - Fixtures, generated locally:
    - `FLICK_TEST_VIDEO`, the 12 s fast-start clip from `scripts/make-test-video.sh --with-subtitles`
    - a rotated copy
    - a one-frame red clip
    - an MP3 with a blue cover
    - an MP3 without art
  - The new `real_first_picture_is_detected_without_the_update_flag` keeps the render target at zero for 450 ms after each load, past the flip timeout. In order it opens:
    - a paused clip, then the same clip again
    - the red one-frame file, the blue album art, then the red file again, checking colors so the last file's frame never passes
    - the MP3 without art, which never claims a picture
    - a `flickstall://` stream that loads and blocks inside its media data, which never claims a picture
    - the clip with the h264 decoder unavailable (`vd=…,-`), which never claims a picture and has its video track listed, unselected, with the sound selected
    - the clip again, which plays
  - It passed 8 times in a row. Each picture came 5–15 ms after the video was sized, through the frame-handed-over signal, not the fallback.
  - With the fallback rule removed, it failed ("Same clip again: no first picture"), so it reproduces the stuck case. With `video-params/w` in place of `pixelformat`, it failed on the stalled stream ("A stream with nothing decoded claimed a picture").

**Desktop build:** `cargo build --locked --features runtime-shaders --bin flick` (debug, runtime shaders, not a shipping build).

**Captures:** throwaway profiles, IINA's libmpv, `FLICK_AUDIO=null`, 1100×740 windows, dark scheme, screen locked, with the temporary screenshot driver (kept as a patch file and removed before committing). `HUD_OUT` was 2 s (20×) for the fade captures only.
- **Driver stand-ins:**
  - `open` called `Flick::open`, `stream` `open_stream`, `pause` set libmpv's `pause`, and `pip` called `handle(Control::Pip)`.
  - `focus-retry` focused Try Again's handle with keyboard navigation on, as Tab would.
  - `enter` sent real `keyDown:`/`keyUp:` NSEvents for Return to GPUI's view, so GPUI's keyboard activation ran Try Again's own handler.
  - `move` and `click` sent real `mouseMoved:`, `mouseDown:`, and `mouseUp:` NSEvents.
- **Server:** a loopback Ruby server. `/retry` answered 404 for its first 2 s, then waited 8 s before serving. `/slow` sent the header and 64 bytes of media data, then stalled.
- **Paused local open (macOS style):** the 6 s clip opened and was paused 110 ms in, while `Opening`. "Opening clip.mp4…" showed at about 370 ms, and the first frame (0:00.000, paused) replaced it at 532 ms.
- **Retry card staying put:**
  - The stream failed with "Unable to open 127.0.0.1 video", "Playback failed: loading failed", Try Again, and Back.
  - With Try Again focused, its focus ring showed. Return moved the state to `Opening { retry: true }`.
  - At 200 ms and at 4 s the card read "Retrying 127.0.0.1 video…", with the spinner in the alert icon's place. The reason line and the buttons stayed exactly where they were, Try Again dimmed with its focus ring.
  - The picture came when the server answered, at 8.3 s.
  - On the first build the ring was gone during the retry, which led to the `begin_playback` focus fix.
- **Fade-out over Show Here:**
  - With the 60 s clip in picture in picture, the main window's bars were captured mid-fade over the placeholder, with the state log showing `controls=false`.
  - A click on Show Here mid-fade closed picture in picture (its window left the window list). The video came back in the main window, and the press brought the controls back.
- **Fade-out over Back:**
  - The stalled `/slow` stream loaded (duration 0:12 shown) and stayed on "Opening 127.0.0.1 video…" with Back, with no false picture.
  - The bars faded over it with `controls=false`. A click on Back mid-fade went to Home (`open=Idle`).
  - On the first build, with the `video-params/w` signal, this stream showed the previous video's frame as its picture.
- **Windows-style title bar during a fade-out:**
  - Hovering the media information button showed its hover fill and the "Media information (I)" tooltip.
  - About 0.4 s into the fade, with the pointer still over it, the tooltip was gone, the button had no hover fill, and the back arrow, title, and icons were dimmed.
  - On macOS, Flick draws no caption buttons (`draws_window_controls` is false; the traffic lights are the system's).

**Reasoned from code only**
- That the fading bars register no window-control areas. Windows hit-tests those, and this Mac can't show it.
- The keyboard origin reaching `begin_playback` from the palette's stream row, remote cards, and the context, search, and queue menus. Unit tests cover the pieces those paths use; no keyboard-started open was captured, and the entrance is the only visible difference.
- Re-measuring the timeline hover on a long video, whose labels change width (unit test only).
- A redirect or stop before the first picture failing the open (unit tests; libmpv not driven into them), and a persistent render error failing it.
- Focus returning after deleting the playing file, and picture in picture's fades settling when reduce motion turns on.

**Not done**
- No clicks or key presses by a person: the driver sent real NSEvents. Motion was seen only as stills, at 20× for the fades.
- No reduce-motion or light-scheme captures, and no capture of an audio-only or undecodable-video open in the app (the real-libmpv test covers the backend).
- `apps/desktop/tests/playback_actor_backend` got its `EndFile` matches updated but wasn't run. It fails to build with the same 19 errors at `86e2423` (`crate::video_adjust`, `crate::theme`, `AudioDevice`, and others), unrelated to this change.
- No interactive playback with audio. No release build, and no build with full Xcode.

#### Merged with main after #31

`main` gained #31, which split the shared code into crates. The code from this PR moved to the crate paths: `flick::catalog::` is now `flick_torrent::catalog::`, and `flick::fetch::` is now `flick_fetch::`, with the rest following #31's rewrites. After the merge, `cargo fmt --all -- --check`, clippy with `-D warnings` (the workspace with `runtime-shaders`, and `--no-default-features`), and `cargo test --locked --features runtime-shaders --workspace` passed.

### Workspace crates, step 2 of 2, on 2026-11-29

The shared code that never touches GPUI or libmpv is now in four crates, and `flick-serve` is its own app:
- **`crates/flick-core`:** `library` and `presentation`.
- **`crates/flick-fetch`:** link downloads, `subtitles`, and the `flick-fetch` diagnostic.
- **`crates/flick-torrent`:** transfers, `catalog`, and the `flick-transfer` diagnostic.
- **`crates/flick-remote`:** the protocol and server.
- **`apps/serve`:** `flick-serve`. Its end-to-end tests moved there with it, because they start its binary (`CARGO_BIN_EXE_flick-serve`).

The rest of the change:
- **Dependencies and versions:** the root manifest lists every shared dependency version once in `[workspace.dependencies]`. Every crate inherits the workspace version, and `knope.toml` bumps all six `Cargo.lock` entries together.
- **CI:** the job that skips the desktop app is now "Crates without desktop". It lints and tests everything but the desktop app (`--workspace --exclude flick`) and checks their dependency tree for GPUI. That replaces `--no-default-features`.
- **Commands:** `cargo run` needs `--package flick` in the workspace. The README, CONTRIBUTING, TRANSFERS, REMOTE, and the serve installer say so.

Tested on branch `t3/workspace-crates`, on top of `t3/monorepo-layout`, on the Mac mini:

- **Rust checks**
  - `cargo fmt --all -- --check` passed.
  - `cargo clippy --locked --workspace --features runtime-shaders --all-targets -- -D warnings` and `cargo clippy --locked --workspace --no-default-features --all-targets -- -D warnings` passed.
  - Both test runs passed with the same totals as before the split:
    - library unit tests: 141, now 7 in `flick-core`, 51 in `flick-fetch` (1 ignored), 62 in `flick-remote`, and 21 in `flick-torrent`
    - desktop unit tests (`runtime-shaders` run): 342, 17 ignored
    - integration tests: 18 HLS, 8 pairing, 23 server, 7 transfer-route, and 9 transfer
- **Dependency isolation:** `cargo tree --workspace --exclude flick` contains no `gpui`, `blade-graphics`, `cocoa`, `metal`, or `winit`, and the desktop app's tree does contain `gpui`.
- **Knope 0.24.0:** `knope --validate` passed. A dry run with a throwaway patch changeset would set the workspace version and the `flick`, `flick-core`, `flick-fetch`, `flick-remote`, `flick-serve`, and `flick-torrent` entries in `Cargo.lock` to 0.1.2.
- **Lint:** actionlint 1.7.12 passed on the workflows. ShellCheck 0.11.0 passed on the scripts this change touches. `scripts/make-test-video.sh` has an SC2016 info note on `main` too, and CI doesn't check that file.
- **Not done:** no release build or package was made from this layout. The `macos-package` job and `release.yml` build `--package flick` the same way they did in step 1.

#### Merged with main after #35

`main` gained #32 (the shorter README) and #35 (overlays and feedback). The README now matches `main`'s, which already says `cargo run --locked --package flick`. #35's new code was moved to the crate paths: `flick::catalog::` is now `flick_torrent::catalog::`, and `flick::fetch::` is now `flick_fetch::`. After the merge, `cargo fmt --all -- --check` passed. `cargo clippy --locked --all-targets -- -D warnings` passed for the workspace with `runtime-shaders`, and for `--workspace --exclude flick`. `cargo test --locked --features runtime-shaders --workspace` passed.

#### Merged with main after #34

`main` gained #34 (library, import, and Downloads states). The only code conflict was `fetch_ui.rs`'s imports, which now take both sides. After the merge, `cargo fmt --all -- --check`, clippy with `-D warnings` (the workspace with `runtime-shaders`, and `--workspace --exclude flick`), and `cargo test --locked --features runtime-shaders --workspace` passed.

### Library, import, and Downloads states on 2026-11-29

Batch 3 of the motion and state work, stacked on the workspace layout (#29) and the motion foundation (#30). It fixes the council's library findings.
- **Posters:** a poster still loading shows its placeholder instead of black. GPUI's `img()` draws nothing for its first 200 ms. The frame now carries the placeholder's own fill, set one pixel in so it can't ring a loaded poster's anti-aliased edge. The image has an ID so `with_loading` works, and gets the placeholder for both `with_loading` and `with_fallback`. The remote card does the same. Its image is already decoded, so it needs only the fallback. Posters don't fade in on arrival. While posters are being extracted, every arrival would keep the root library view drawing at display rate.
- **Empty states:** `empty_state` takes dynamic text, an icon slot that can hold a spinner without changing size, and a row of actions:
  - an empty library: Add Folder… and Add Videos…
  - a filter or search that matches nothing: Show All Videos, or Clear Search on Shows
  - empty History: Browse All Videos, or Open Video… when the library is empty
  - empty Downloads: Paste Link and Share Files…

  Home hides "See All" when Recently Added is empty.
- **Imports:** one `Import` state, idle, running, or nothing found, replaces the `importing` flag in `ui.rs`. It counts overlapping imports.
  - The welcome screen stays up during an import into an empty library, and its drop area is the only status area. The spinner joins after `LOADING_DELAY` and stays at least `LOADING_MIN`.
  - An import that found nothing says "No supported videos in *folder*" there, on the empty library page, or on empty Shows, with Choose Another Folder. On other pages it's a notice.
  - A finished import calls `show_status("Added N videos")`, or "Already in your library". Batch 2 draws the status in the library.
  - The import's notice, on every page that doesn't draw the import itself, waits for `LOADING_DELAY` and stays for `LOADING_MIN`, through `motion::Delayed`.
  - Dropping only torrent files doesn't touch the import state.
- **Downloads:** `DownloadsEmpty` picks the page's empty state:
  - "Checking saved downloads…" with the spinner while transfers are checking, or ready with no list yet, after `LOADING_DELAY` and for at least `LOADING_MIN`
  - the reason with **Retry** when they're unavailable. Other pages show the reason in a notice with Retry downloads.
  - "No transfers yet" only once the list has arrived empty
- **Link download rows:**
  - Try Again keeps the row's place and its element key, and shows "Retrying…" until the new attempt passes its start. The attempt gets a new service ID, so a late event from the failed attempt can't touch it.
  - Waits with no percentage show a static dashed track, one painted element, instead of an empty bar, through `motion::Delayed`: starting, processing, verifying, downloading with no known size, and a remote "Starting…" or "Processing…".
  - Failed local, remote, and torrent rows show `circle-alert`.
- **Switch:** a click slides the knob over `motion::SWITCH_SLIDE` (120 ms) with `ease_out`, from a `motion::Fade`, so a second click mid-slide turns back from where the knob is. One track takes its color from the same progress. It never animates when Settings opens, when toggled from the keyboard, or under reduce motion.
- **Buttons:** `button_frame` has an instant `.active()` style for each of the seven styles:
  - a step darker than hover on macOS, GNOME, and the company styles
  - a step away from the label on Windows, with the label kept opaque
  - Lemon UI's face pressed onto its frame on PostHog

Outside this batch's files, in `ui.rs` only: the `Flick` struct's `importing` field became `import`, and a `switch_slide` field was added. In `page_body`'s notices: the import notice reads the new state, and the Downloads notice is derived from `transfer_availability`.

Tested on branch `t3/polish-library-states` from `d36c8dc`, on the Mac mini:

- **Checks**
  - `cargo fmt --all -- --check` passed.
  - `cargo clippy --locked --features runtime-shaders --all-targets -- -D warnings` and `cargo clippy --locked --no-default-features --all-targets -- -D warnings` passed.
  - `cargo test --locked --features runtime-shaders --all-targets` passed: 141 library unit tests and 350 desktop unit tests (17 ignored), plus 18 HLS, 8 pairing, 23 server, 7 transfer-route, and 9 transfer tests.
- **Five new unit tests:**
  - an import's outcome: added, already there, nothing found by folder name, or quiet for errors and torrents
  - overlapping imports
  - Downloads' empty state for checking, ready without a list, ready, and unavailable
  - link-download fractions for each stage
  - a clicked switch's slide reversing and starting per switch

  The remote fetch test now also covers the waits with no percentage.
- **Captures:** a `runtime-shaders` debug build, using IINA's libmpv from `/private/tmp/iina-mpv.bIml/fw`, a throwaway profile, and the temporary screenshot driver, which was removed before committing. Media were APFS clones of `~/Movies/flick-test/Flick Test 1080p.mp4` under worst-case names. Posters were a real frame, a corrupt file, and a 12000×6750 PNG that decodes slowly. Link downloads used a generated yt-dlp stand-in (`FLICK_YTDLP`) that only contacted a Ruby loopback server answering HTTP 500 on `127.0.0.1`; nothing reached the Internet. Seen in captures:
  - **The welcome screen:**
    - idle
    - importing before the delay: the label with no spinner
    - importing after the delay, with the spinner
    - nothing found after a real `import_folder` of a folder with only a text file and a JPEG
    - a real import of a two-clip folder, landing on Home with posters
    - a 75-character folder name at 760×500, kept to one truncated line so the drop area keeps its height
  - **Library pages:**
    - All Videos with an empty library and with nothing found, at 760×500
    - Shows empty, with Add Folder…
    - History empty, with Browse All Videos
    - "No videos match "zzz budapest"" with Show All Videos
    - "Nothing in progress"
  - **Posters:** loading showed the placeholder, never black. The corrupt file showed the placeholder. The huge PNG showed the placeholder, then the image with no colored ring at its edge after the inset fix.
  - **Downloads:**
    - checking, with the spinner
    - unavailable, with the reason and Retry
    - empty, with Paste Link and Share Files…, reached through a real ready list at startup
  - **Link rows:**
    - failed, with `circle-alert`, the reason, and Try Again
    - waiting before the delay (plain track) and after it (dashed), for starting yt-dlp and for processing
    - Try Again: the row stayed third with "Retrying…", first with the plain track, then dashed. Seen at 1100×740 in Mac dark and at 760×500 in Mac light.
  - **The switch:**
    - slowed 25× temporarily: the knob mid-slide over a fading track, at rest after
    - a second toggle mid-slide turned back from where the knob was, with no jump
    - under reduce motion, the knob was at its new place on the first frame
  - **The import notice** in a library with videos: hidden before the delay, then shown.
- **Styles and sizes captured:** Mac dark and light, Windows light, and Cloudflare dark; 1100×740 and 760×500; reduce motion on and off.
- **Driver stand-ins** for clicks:
  - `import_folder` for Add Folder…'s result
  - `download_link_here` for a pasted link
  - the same `retry_fetch` Try Again calls
  - `set_appearance` for the style, reduce motion, and the autoplay switch, plus the click's `SwitchSlide::toggled`
  - `show_page` for navigation

  The driver also forced some states directly:
  - `Import::Running` with a past start time
  - `Import::NothingFound`
  - `TransferAvailability::Checking` and `Unavailable`

  A download folder with no permissions didn't make transfers unavailable, so the unavailable state was forced.
- **Not done:**
  - No real clicks reached the window, because the screen was locked. The `.active()` press styles weren't seen; they come from code only.
  - Motion was seen only in still captures, not felt.
  - The "Added N videos" status can't be seen in the library until batch 2 draws it there.
  - The notice staying up for `LOADING_MIN` after the import ends wasn't seen conclusively: driver timing is ±150 ms. `motion::Delayed`'s own test covers it.
  - The remote card poster wasn't captured; it would need a paired loopback server.
  - No shipping build (full Xcode) and no interactive playback.
  - In these captures, the shared spinner still draws the default icon set's "skip 10 s" glyph; batch 1 (#33) replaces it.

#### Council round 1 fixes

All three council reviewers blocked round 1 (GPT Sol 6/10, Claude Opus 6.5/10, Gemini 6/10). The fixes, on `fix-34` after merging `main` (#29, #30, #32):
1. **Unavailable is said once.** Nothing writes the condition into `self.error` any more: not the availability event, not the pending-open path in `ui.rs`, and not the `Error` events the service also sends for a failed startup and for each command it turns away (`repeats_unavailable`). Downloads shows its own state. Other pages, the welcome screen included, show one notice with the reason and Retry downloads. The advice fits the failure: the reason always, and folder access only for a permissions error.
2. **The local section with machines paired** comes from the same state: blank under the delay, "Checking saved downloads…" after it, nothing while unavailable, and "No transfers on this computer." when there are none.
3. **Imports from other pages.** The notice is left out only where the page draws the import: Home and All Videos with an empty library, and empty Shows, which now shows the running import or "nothing found" instead of "No shows yet". History, Downloads, and Settings get the notice, then "No supported videos in *folder*" with Choose Another Folder….
4. **"Nothing found" clears** when the store's revision moves (the library or recent list changed), when another page is chosen, and when it's seen from a page other than its own.
5. **Timing.** A `Wait` in `library_ui.rs` wraps `motion::Delayed` and asks for one redraw when its answer next changes by time alone, instead of fixed `+20 ms` timers. It drives the import's spinner and notice (fed from `begin_import` and `finish_import` too), Downloads' restore and retry, and link rows. Retry stays in place as "Retrying…" until the retry settles. An import's notice keeps its minimum only where it was already showing, so an import from the welcome screen doesn't flash a notice over the videos it added.
6. **Download bars.** Before the dashes, a bar keeps its last fraction, or is full for processing and verifying; a fresh start is blank, never 0%. A wait that ends while its dashes are held gets a redraw at the hold's end. The dashes are one `canvas` that paints across the real width.
7. **The switch** draws one track whose color, ring, and knob come from the knob's progress, blended with premultiplied alpha so Windows' transparent off track doesn't darken. A keyboard toggle, or a toggle from anywhere other than this switch's click, clears the slide. `SWITCH_SLIDE` moved to `motion.rs`.
8. **Pressed buttons** step away from their label (Windows, macOS, GNOME, Cloudflare, and Linear primaries), keep Geist's direction on Vercel when it stays legible, and back off toward the resting fill where a style's pressed fill would fall under the theme's target. That target is 4.5:1, or 7:1 under high contrast, where some secondary fills used to fall to about 3.7:1.
9. **Search copy** reads the same trimmed `search_words()` as the filters.
10. **Remote card poster** is clipped to the frame's rounded corners.
11. **The welcome drop area** has a tooltip with the full text on its truncated line, vertical padding, and a minimum height that fits its tallest state at the default text size.

Outside this PR's files, a few lines each: `motion.rs` gained only `SWITCH_SLIDE`; `ui.rs` derives `Debug, Eq` on `Page`, clears "nothing found" in `show_page`, and no longer writes the unavailable reason into `self.error` on a pending open; `theme.rs` has a test-only `Fonts::for_tests`. In `page_body`'s notices (#35's area): the downloads notice replaced the bare Retry button, the import notice gained "nothing found", the pending-open wording changed, and the welcome screen shows the downloads notice.

Tested on `fix-34` on the Mac mini:
- **Checks**
  - `cargo fmt --all -- --check` passed.
  - Both clippy configurations (`--features runtime-shaders` and `--no-default-features`, each with `--all-targets -- -D warnings`) passed.
  - `cargo test --locked --features runtime-shaders --all-targets` passed: 141 library unit tests and 361 desktop unit tests (17 ignored), plus 18 HLS, 8 pairing, 23 server, 7 transfer-route, and 9 transfer tests. The merge of `main` alone passed the same checks first.
- **Eleven new unit tests:**
  - Downloads' states with machines paired
  - a failed startup reported once
  - imports started from other pages, including the ended import's notice
  - "nothing found" clearing
  - the unavailable wording
  - `Wait` arming one redraw
  - the bar fraction during and after a wait
  - the switch track following the knob
  - a switch reversing mid-slide
  - a keyboard toggle mid-slide
  - every style's pressed button keeping its label's contrast, across schemes, accents, and high contrast

  The Downloads empty-state test now also covers Retry keeping the unavailable state, and the overlapping-imports test lost its spinner checks, which `Wait` replaced.
- **Captures:** a `runtime-shaders` debug build with IINA's libmpv from `/private/tmp/iina-mpv.bIml/fw`, throwaway profiles, and a temporary driver, removed before committing. The driver ran timed steps, captured from inside the app, and synthesized pointer events. Seen in captures:
  - **Unavailable, for real:** the profile's `transfers` folder was `chmod 000`. Home showed one notice ("Downloads are unavailable. Could not establish saved transfer ownership: … Permission denied (os error 13). Check that Flick can read and write its download and data folders, then retry." with Retry downloads), and Downloads showed only its own state with Retry. No error banner was cleared to get there. An earlier capture that cleared it hid the service's duplicate `Error` event, which is why that event is now dropped.
  - **Paired machine:** a loopback `flick-serve` on `127.0.0.1` with `--allow-downloads --local-transfers` and throwaway state, paired through the real `add_pairing`. "This Mac" read "No transfers on this computer." With the folder locked, the section had no line under one notice. With the folder restored, Retry read "Retrying…" in place, then the notice went and the line came back.
  - **An import from empty Shows** of a real folder of about a million entries with no videos: "Adding videos from *folder*…" in place of "No shows yet" at 100 ms with no spinner, the spinner at 350 ms and 600 ms, then "No supported videos in *folder*" with Choose Another Folder…. From empty History: no notice at 100 ms, the notice at 350 ms, then the "nothing found" notice with Choose Another Folder…. Choosing Shows afterward showed "No shows yet" again.
  - **The switch, Windows light, slowed 10×:** forward at about 160 ms and reversed at 120 ms then captured 40 ms later showed the knob at the same place over the same half-blue track. It then settled at on. A keyboard toggle mid-slide showed the result at rest.
  - **Pressed primary, Windows light:** a synthesized mouse-down on Retry. At rest #005FB8, hover #2D7BC4, pressed #00529E, with an opaque white label, about 7.6:1. Released off the button, so no click.
  - **The welcome drop area at 760×500:** at 150% text, "Choose Another Folder…" has about 15 px of padding above the dashed border. At 100%, the "nothing found" state is the minimum 120 px, the same as idle. Hovering the truncated line showed the full folder name in a tooltip.
- **Styles captured:** Mac dark and light, and Windows light; 1100×740 and 760×500; text at 100% and 150%.
- **Driver stand-ins** for clicks:
  - `import_folder` for Add Folder…'s result
  - `retry_transfers` for Retry
  - `add_pairing` for a pasted pairing string
  - `set_appearance` plus the click's `SwitchSlide::after_toggle` for the switch, with `keyboard` set for a key press
  - `show_page` for navigation
  - NSEvent `mouseMoved:`, `mouseDown:`, and `mouseUp:` for hover and press

  No state was forced.
- **Not done:**
  - Nothing was clicked by a person, and motion was seen only in stills.
  - Not captured, only tested: "Checking saved downloads…" with machines paired (restores here finish under the delay), the ended import's notice not flashing over new videos, and the stuck-dash redraw.
  - The remote card poster wasn't captured.
  - The welcome screen at 760×500 and 150% text overflows: its logo slides under the toolbar and the hint line is cut off. That predates this PR.
  - Windows' primary hover fill gives white text about 4.4:1. That predates this PR and is outside these fixes.
  - No shipping build (full Xcode) and no interactive playback.

#### Council round 2 fixes

Round 2: Claude Opus 8.5/10 (Approve), Gemini 7.5/10 (Block), GPT Sol 7/10 (Block). The fixes, on `fix-34b` from `7d7e3f4`; `main` hadn't moved since round 1's merge:
1. **Rejected commands don't repeat "unavailable".** `Resolved(Err)` and `Shared(Err)` now go through the same check as `Error` (`event_banner`). A magnet or share that the failed service turns away comes back with the startup's exact message, which the unavailable state already shows with Retry.
2. **A settled check replaces its indicator at once.** `downloads_view` holds the indicator for `LOADING_MIN` only before an empty answer. A failure shows its current reason with Retry right away. Transfers that come back show with no notice above them. Retry's label returns as soon as a retry settles, so a second retry can't start under "Retrying…".
3. **Retry keeps one width.** Its label sits over zero-height copies of both labels, so the button is as wide as the wider of its label ("Retry" or "Retry downloads") and "Retrying…". The notice beside it doesn't rewrap. While retrying, it takes the frame's resting style with no hover or press style, dimmed to 60%, with no pointer cursor or click handler. It keeps its ID and focus handle.
4. **The last import that finds nothing always says so,** on the page it finished on, whatever the library holds. Home and All Videos with videos get the notice with Choose Another Folder…. Shows with only movies draws it in place of "No shows yet" until the user leaves. `Import::finish_with` holds the rule; it doesn't use `show_status`.
5. **Paired Home.** Home leaves the import to its notice unless it draws the empty library itself (`home_draws_empty`). With a paired server and no local videos it lists the remote libraries, so the notice shows the progress and the result.
6. **Every page change ends "nothing found".** All seven places that set `self.page` now call `Flick::set_page`, which calls `change_page`. Besides `show_page`, they are GNOME's Find shortcut (`focus_search`) and the five places that open Downloads: for a magnet, for a share (while checking and when done), for a link download, and for a remote save. A unit test fails if any `ui` module assigns the page directly.
7. **The welcome screen puts the import notice down.** The notice's frame (`import_notice_frame`) is now worked out before the welcome screen returns, and the welcome screen counts as drawing the import, so `import_notice_up` goes false there.
8. **`Wait`'s clock.** `motion::Delayed::next_change` gives the next change from the delay's own start and shown instants, and `Wait` no longer keeps separate ones. A redraw that's already due waits `REDRAW_SLACK` (4 ms), never zero.
9. **"This Mac" on paired Downloads** is left out when the unavailable notice is all it would head.
10. **The last dash** gets `Corners::all(height / 2.).clamp_radii_for_quad_size(size)`. `dash_quads` lays out the dashes.

Not changed: the remote poster's corners under `ObjectFit::Cover`, which match local posters on `main`.

Outside this PR's files: `motion.rs` gained `Delayed::next_change`, placed between `visible` and `pending`, away from #33's `Delayed` changes. In `ui.rs`, `show_page` and `focus_search` call `set_page`. `remote_library_ui.rs`'s `show_downloads_for_remote` calls it too. In `page_body`'s notice area (#35's), the import notice's computation moved above the welcome screen's return.

Tested on `fix-34b` on the Mac mini:
- **Checks**
  - `cargo fmt --all -- --check` passed.
  - Both clippy configurations (`--features runtime-shaders` and `--no-default-features`, each with `--all-targets -- -D warnings`) passed.
  - `cargo test --locked --features runtime-shaders --all-targets` passed: 141 library unit tests and 369 desktop unit tests (17 ignored), plus 18 HLS, 8 pairing, 23 server, 7 transfer-route, and 9 transfer tests.
- **Eight new unit tests:**
  - `Resolved` and `Shared` errors carrying the startup message raise no banner, while their own errors still do
  - a settled failure or success replacing the indicator during its hold, while an empty answer still waits it out
  - an import that finds nothing in a library with videos, on Home and on Shows with only movies, and one that isn't the last
  - paired Home leaving the import to its notice
  - "nothing found" ending on page changes that bypass `show_page`, plus the check for direct page assignments
  - the welcome screen putting the notice down
  - `Wait` redrawing after the delay's own change, and never with a zero timer
  - the last dash's radii clamped to its own size

  The paired-Downloads and import-page tests use the new `downloads_view` and `draws_import` signatures.
- **Captures:** a `runtime-shaders` debug build with IINA's libmpv from `/private/tmp/iina-mpv.bIml/fw`, a throwaway profile, and a temporary driver, removed before committing.
  - **How unavailability was made real:** the profile's `transfers/explicit-shares.json` was a FIFO, which `TransferSession::start` reads with a blocking read. Writing garbage to it failed startup; writing the saved JSON let startup succeed. The driver wrote each one at a chosen moment, so a failure or a success could land after the indicator came up.
  - **Fixtures:** the saved transfer came from a real share of an APFS clone of the test clip, with `FLICK_LOCAL_TRANSFERS=1`. The failed link row came from a `FLICK_YTDLP` stand-in that exits with an error without touching the network.

  Seen in captures:
  - **A retry failing during the hold:**
    - **Downloads' empty state, 1100×740:** "Retrying…" (busy) with the old reason and the spinner at +350 ms. The failure was written at +518 ms. At +585 ms, with the hold still up, the page showed the new reason ("invalid type: integer `1`…"), the alert icon, and Retry.
    - **The notice above a failed link row, 760×500:** at +451 ms, the new reason and Retry in place of "Retrying…".
  - **A slow successful retry, Downloads:** "Retrying…" with the spinner at +340 ms, and the saved JSON written at +356 ms. At +422 ms, with the hold still up, the restored row ("Checking files… 2%") showed with no notice above it.
  - **An empty import into a library with five videos:**
    - Home showed "No supported videos in empty-folder" with Choose Another Folder… above Recently Added.
    - Shows, with only movies, showed the same in place of "No shows yet".
    - After going to All Videos and back, Shows showed "No shows yet".
  - **Retry's width,** measured in pixels; it was the same at rest, retrying, and failed:
    - Downloads' empty state: x 611–696
    - the Downloads notice at 760×500: x 641–726, with the notice text wrapping the same
    - Home's "Retry downloads" notice at 760×500: x 601–726
- **Styles captured:** Mac dark, at 1100×740 and 760×500.
- **Driver stand-ins** for clicks:
  - `retry_transfers` for Retry
  - `import_folder` for Add Folder…'s result
  - `show_page` for navigation
  - `send(ServiceCommand::Share)` for Share Files…'s result
  - `download_link_here` for a pasted link
  - `poll_services` just before a capture, standing in for the 500 ms library tick that would pick up the event anyway

  The driver logged each capture's time since Retry and whether the indicator's hold was up. No state was forced.
- **Not done:**
  - Nobody clicked. The busy button's missing hover and press styles come from code only.
  - Not captured, only unit tested: paired Home's import notice, "This Mac" with only the notice, the welcome flag, GNOME's Find clearing "nothing found", and the clamped last dash. No `Resolved` or `Shared` rejection was captured.
  - "Nothing found" still lapses when the store's revision moves, and poster and metadata updates move it too. In a library still extracting posters, the notice can go early. This is reasoned from code and not changed here.
  - The spinner still draws the "skip 10 s" glyph, which #33 replaces.
  - No shipping build (full Xcode) and no interactive playback.

#### Council round 3 fixes

GPT Sol blocked round 3 on `2a5669d` at 8/10. Two of its findings are fixed here, on branch `t3/polish-library-states`, with `runtime-shaders`:
- **A retry that worked with nothing to list.** It kept "Downloads are unavailable" and "Retrying…" with the old reason for the rest of the indicator's minimum, including above link or remote rows. `downloads_view` now holds the indicator only for a first check ("Checking saved downloads…"). A retry's indicator is the notice that was already up, so it goes the moment the retry works.
- **A rejection queued before Retry.** A magnet or share sent while Downloads was unavailable is rejected with the startup reason. If Retry was pressed before that event arrived, the state already said Checking, so the rejection came through as a second banner. `event_banner` also drops a repeat of the reason the running retry was chosen for.

After round 3 (Claude Opus approved at 9/10, Gemini at 8.5/10), one more change came from Gemini:
- **Dismiss on "No supported videos in …".** The notice on a page with videos had only Choose Another Folder…, so it stayed until the page changed. It now has a Dismiss button, like the error, which clears the result the same way leaving the page does.

Gemini's other round-3 finding, a retry that worked holding the notice over link or remote rows, is the first fix above.

Not changed:
- **The indicator stays marked as shown after a settled answer skips its hold.** Opus and Gemini both noted this. Clicking Retry again within about 400 ms shows "Retrying…" at once, which is direct feedback to the click.
- **"Adding videos…" carried to another page.** If an import settles during its hold and the user changes page, the import notice can show on the new page for the rest of the hold, under 400 ms. The import isn't tied to a page.
- **Pressing the busy Retry button moves focus to the window.** Every focusable button does that on a pointer press, so the busy one behaves like the rest.

Checks:
- **Static checks:** `cargo fmt --all` passed. `cargo clippy --locked --all-targets -- -D warnings` passed with `--features runtime-shaders` and with `--no-default-features`.
- **Tests:** `cargo test --locked --features runtime-shaders --package flick` passed: 141 library tests, 369 desktop tests (17 ignored), and the integration suites. `a_settled_check_replaces_the_indicator_at_once` now expects a retry that worked with no rows to drop the notice. The `event_banner` test covers a rejection arriving while a retry checks.
- **Not done:** no captures for this pass. Both cases last under 400 ms or depend on event order, and are covered by the tests.

#### CodeRabbit review fixes

CodeRabbit left eight comments on `291f980`. Four are fixed here, on branch `t3/polish-library-states`, with `runtime-shaders`:
- **The switch tests no longer depend on the clock.** `Fade` gained `value_at`, `running_at`, and a public `retarget_at`, and `SwitchSlide::toggled` and `after_toggle` take the instant. The four switch tests pass explicit times, so a runner stalling for 120 ms can't fail them.
- **The import notice's hold stays on its page.** `set_page` clears `import_notice_up` when the page actually changes, so a finished import's "Adding videos…" doesn't carry to the next page for the rest of its minimum. Sol raised this in round 3 too.
- **Picking only `.torrent` files doesn't start a video import.** That import used to replace "No supported videos" on Home and then end quietly. Dropping the same files never started one.
- **Only a Downloads indicator a frame drew is held.** If the check passed its delay between frames (the events advance the clock) and then settled empty, the next frame showed "Checking saved downloads…" for 400 ms after the check had finished. `local_downloads` now records the check only when rendering, so that case shows "No transfers yet" straight away.

CodeRabbit's replies on `b745cfa` found two gaps, fixed next:
- **A torrent-only batch still cleared "No supported videos".** `add_imported` with no videos still bumped the store revision, which ends the result. It now returns early, in the picker and the drop flow alike.
- **A check could be held that no layout drew.** With link rows and no paired machine, `downloads_page` drew no check but still recorded one. `draws_local_check` now decides the `rendering` flag: the empty state, or the line under this computer's name when machines are paired and it has no rows. A unit test covers the four layouts.

On `b745cfa`, GitHub's Ubuntu job failed once in `remote_serve::tests::paired_flicks_download_through_the_window_worker_from_a_loopback_seed`: the `TransferCommand::Remove` at `remote_serve.rs:2184` didn't answer `Done`. This PR doesn't touch `remote_serve.rs` or the transfer crates, the test passed on macOS and Windows in the same run, and it passes locally. It looks like a timing race in that test, alongside the known `remote_serve` storage race.

Not changed:
- **The changeset's import confirmation, and "Already in your library".** Both go through `show_status`, which #35's toast host now draws over the library. The comments predate merging `main`.
- **`single_folder`'s `is_dir()` on a drop.** It runs once per drop on a path the system just handed over, to name the folder in "Adding videos from …".
- **No check status beside link downloads when no machine is paired.** The page lists the link rows meanwhile, and the local rows appear when the check ends. A status line there would be a new layout.

Checks: `cargo fmt --all` passed. `cargo clippy --locked --all-targets -- -D warnings` passed with `runtime-shaders` and with `--no-default-features`. `cargo test --locked --features runtime-shaders --package flick` passed: 141 library tests, 391 desktop tests (17 ignored), and the integration suites. No captures were taken for this pass.

#### Merged with main after #35

`main` gained #35 (overlays and feedback), which also rewrote the notice area above each library page. The merge keeps both:
- #35's pinned, capped error above `page-scroll`, and the fade-ins for the update and transfers notices.
- This PR's import notice, which replaces #35's plain "Adding videos from your folder…", and this PR's unavailable notice with its Retry button. That notice replaces #35's lone "Retry downloads" button and now fades in with #35's `transfers_notice` opacity.
- The transfers notice's presence follows `local_transfers()` instead of `transfer_availability`, so a retry, which sets the availability to Checking, doesn't drop the notice. A retry that fails doesn't fade it in again.

After the merge, `cargo fmt --all -- --check`, clippy with `-D warnings` (with `runtime-shaders` and with `--no-default-features`), and `cargo test --locked --features runtime-shaders --package flick` passed. No captures were taken of the merged result.

### Overlays and feedback on 2026-11-29

The second motion batch, on top of the shared motion foundation:
As of the round-2 council fixes (the first list below describes the branch as it is now):
- **A toast host over every view** (`overlays_ui.rs`) draws `self.status`. It sits at the bottom center of the page in the library and under the title bar over a video, and the pill moved out of `player_ui.rs`. Copy Magnet Link uses it.
  - Over the library, a pointer-started toast fades and rises in.
  - Over a video (volume, seek, speed, tracks), a toast appears at full opacity and only fades out.
  - Its opacity lives in `overlays_ui::Toast`, not an animation ID. A new text while it shows replaces the words; a message during the fade-out turns the fade around from its current opacity, and a keyboard-started one settles at full opacity at once.
- **Player panels** fade in a few pixels from their trigger's side. Each `Menu` is its own appearance, with the input that opened it. Queue, Media Information, and Keyboard Shortcuts hang under the title-bar buttons, placed in prepaint (`overlays_ui::under_trigger`) from the button group's bounds measured earlier in the same frame, and kept 8 px from the window edge. One opened while the controls are hidden (by a key, or from the menu bar) shows them at once, with no fade, so the panel is never drawn at a fallback place first. That holds whether the frame or the controls tick shows them first: `set_controls_shown` marks the change.
- **Card, remote-card, and Downloads menus**, and the search menu, fade in with opacity only.
- **`dialog()`:**
  - The dimmer and panel fade in place, with no rise. Their opacity is a level kept in `overlays_ui::Dialog`, not an animation ID, so a close during the entrance, or a reopen during the fade-out, turns around from the current opacity.
  - After a pointer close, a copy of its last contents fades out and only draws. It has no cover, handlers, tab stops, hover, or cursor: its actions are `chrome_ui::inert_button`s (`button_frame`'s base style without its hover style), and the transfer-delete file list stops scrolling, with its rows where the list was scrolled.
  - Closed from the keyboard or with Reduce Motion on, it goes at once.
  - On every close, however it closed, focus returns to the window while it is still in the dialog (on its buttons, or on the window). Whatever took focus in the meantime, such as the command center opened from the menu bar, keeps it.
- **Animation rules:** anything started by a key press, or with Reduce Motion on, appears and goes at once. Turning on Reduce Motion also settles notices, toasts, menus, panels, and dialogs already moving.
  - A keystroke interceptor (`cx.intercept_keystrokes`) records key presses before GPUI dispatches their actions, so ⌘V into a field counts. Releasing a modifier alone doesn't.
  - Window-level mouse listeners, registered from a canvas, clear it on any press, move, or scroll, wherever the pointer is. An overlay covering the root can't block them. A move or scroll doesn't undo a key press made since the last frame, so a shortcut such as I pressed while the pointer moves still counts as the keyboard in the frame that shows its panel.
  - A click that opens or closes something takes its source from the click event itself (`ClickEvent::is_keyboard`), for the frame that shows the result. That covers the shared buttons (`button`, `tinted_icon_button`, `glass_item`), the card menus' items, and the player's Speed and labeled title-bar buttons. Space released on a focused button after a pointer move still counts as the keyboard.
- **Online search, in the command palette and the menu under the search field,** has one state at a time from the shared `palette_ui::online_state`: offer, searching, results, nothing found, or failed with Try Again. A search that can't reach the services ends as failed with the reason. The palette's spinner (`palette_ui::SearchSpinner`, keyed to the search generation) waits `motion::LOADING_DELAY`, woken by one timer rather than a frame each frame. Once shown, it stays at least `motion::LOADING_MIN`: results that arrive sooner show at once, and the spinner stays beside them, alone in its room, for the rest of the minimum. Its room is kept on the searching and nothing-found lines, so their words don't move.
- **The library's error banner** is pinned above `page-scroll`, and fades in again when a new error replaces it. Its words scroll past 100 px, about five lines, so long details never push the page or Dismiss away. Other words start at their first line.
- **The update and transfers-unavailable notices, and the error,** fade in, timed from when they appeared. They follow their condition in every view, so coming back from a video doesn't replay the fade, and only the library draws it. Their height doesn't animate.
- **A drop target** shows while files are dragged over the window: an accent ring, a tint, and "Drop to add to library" or "Drop to play".
  - It has no hit area. It is painted only where a probe hit area, the root's first child, is hovered. Nothing sits between the probe and the root's own hit area, so that is exactly where the root's `on_drop` takes the drop: not over a dialog, menu, palette, or player panel.
  - The label comes from `drop_adds_to_library`, which `on_drop` also uses.

Round 1 as first submitted (`2da528d`) is recorded next; the round-1 council fixes follow it.

Tested on branch `t3/overlays-and-feedback`, on top of `t3/motion-foundation`, with `runtime-shaders` (this Mac has no full Xcode):

- **Static checks:** `cargo fmt --check` passed, and clippy with `-D warnings` passed with `runtime-shaders` and with `--no-default-features`.
- **Tests:** `cargo test --features runtime-shaders --all-targets` passed: 141 library tests, 352 desktop tests (17 ignored), and the integration suites. Seven of the desktop tests are new:
  - A toast replays its entrance only when it appears; text updates and a run of volume steps keep the same entrance, and a message during the fade-out is a new toast.
  - Keyboard-started and reduced-motion toasts appear and go at once.
  - `Presence` counts appearances by key: a menu at a new position is a new entrance, and a keyboard open has none.
  - A notice fade is timed from its appearance, so a remount never replays it, and new words fade in again.
  - A dialog fades out with its last contents, a reopen replaces the fading copy, and only its own timer ends the closing phase.
  - Title-bar panels open from the top.
  - The palette's online section has exactly one state for each mix of searching, results, unavailable sources, and errors.
- **Captures:** the debug app ran against a throwaway profile, with IINA's libmpv (`/private/tmp/iina-mpv.bIml/fw`) and `~/Movies/flick-test/Flick Test 1080p.mp4`, at 1100×740, in the dark scheme. The screen was locked, so a temporary driver forced frames and called the real methods (see the stand-ins below). What was seen:
  - The macOS library toast at the bottom center, beside the sidebar, and the player toast under the title bar.
  - A card menu at the pointer.
  - The Delete File dialog, from `request_delete_video`, and the window with nothing left after Cancel.
  - The palette searching, with one "Searching online…" line, the spinner, and no "No matches"; nothing found, as one line; and failed, as a Try Again row with the reason.
  - The error banner in view at the top of Settings, scrolled 700 px down.
  - The Queue panel under the macOS title-bar buttons, the Info panel under the Windows-style buttons, 8 px from the edge, and Vercel's Speed panel above the control bar.
  - The Vercel library toast and dialog.
  - The drop target in the library, through GPUI's real `draggingEntered:` and `draggingUpdated:` on `GPUIWindow` with a stand-in `NSDraggingInfo`, and the window cleared after `draggingExited:`.
- **Slow motion,** with the eight overlay durations in `motion.rs` multiplied by 20 temporarily and restored:
  - The toast part-way faded in; after a text update 0.3 s later, it kept fading in rather than restarting.
  - The toast fading out with its last words.
  - A keyboard-started toast at full opacity immediately.
  - The dialog rising and fading in, then fading out at rest after Cancel, then gone when its timer ended.
  - The card menu fading in place, and gone at once after `close_menus`.
  - The Queue panel arriving from the title-bar side.
  - The update notice part-way faded in, then settled.
  - With Reduce Motion on, at the same slowed durations: the panel and toast fully in at once, and the dialog gone at once after Cancel, with no fading copy.
- **Driver stand-ins:**
  - `show_status` and `show_status_for` for the toasts.
  - `open_card_menu`, `close_menus`, and `handle(Control::Queue | Info | Speed)` for the menus and panels.
  - `request_delete_video`, and the Cancel button's own two lines, for the dialog.
  - `toggle_palette` and the palette field's `set_value` for the palette. The online states were set directly on `searching`, `search_results`, and `search_error`, with no network search.
  - `self.error`, `self.update`, and `transfer_availability` set directly for the notices.
  - `set_appearance` for style and motion, `open` for the clip, and `ScrollHandle::set_offset` for scrolling.
  - The last-input flag set directly: `ptr` for pointer, `kbd` for keyboard.
- **Not done:**
  - Nobody clicked, dragged a real file, or typed. The captures show how each state looks, and still frames only show the motion part-way; nobody judged how it feels.
  - The driver re-rendered every 100 ms, so the captures don't prove that the `FileDropEvent::Exited` refresh is needed. That reason comes from GPUI's source.
  - The dialog's inert phase was checked in code and tests, not by clicking through it.
  - No shipping (Xcode) build, and no Windows or Linux run. The Windows and Vercel styles were drawn on macOS.
  - The transfer-delete dialog and the transfers-unavailable notice weren't captured.
- **Seen in passing, not changed:** in the default icon set, `rotate-cw` is a "skip 10 seconds" glyph, so the shared `chrome_ui::spinner` (from the motion foundation) turns a "10" icon. PR #33 fixes it. The library search menu's searching-and-empty overlap is fixed in the round-1 fixes below.

#### Round-1 council fixes

Fixes for the round-1 council findings (GPT Sol, Claude Opus, and Gemini all blocked `2da528d`), on branch `t3/overlays-and-feedback`, with `runtime-shaders` (no full Xcode on this Mac). `main` had not moved since the branch point, `46548cf`.

- **Static checks:** `cargo fmt --all -- --check` passed. `cargo clippy --locked --all-targets -- -D warnings` passed with `--features runtime-shaders` and with `--no-default-features`.
- **Tests:** `cargo test --locked --features runtime-shaders --all-targets` passed: 141 library tests, 362 desktop tests (17 ignored), and the integration suites. New or rewritten desktop tests:
  - `overlays_ui`:
    - A toast over the video has no entrance and only fades out. This replaces the old scroll-volume entrance test.
    - A library toast fades in once across text updates.
    - A toast reverses from its current opacity, and a keyboard-started one settles at once.
    - A keyboard update settles a toast that is entering from the pointer.
    - Reduced-motion toasts appear and go at once, even mid-fade.
    - Each player panel is its own appearance: every `Menu` has its own key, and Info opened during Queue's entrance takes its own input.
    - A dialog closed from the keyboard has no closing phase.
    - Every dialog close is reported, so focus returns: pointer, keyboard, Reduce Motion, and a vanished transfer.
    - Reduce Motion stops a dialog entering or fading out.
    - Each pointer opening keys its own dialog entrance.
    - A presence and a notice fade stop when Reduce Motion turns on.
    - Modifier releases aren't key presses.
  - `library_ui`:
    - The search menu shows one online state at a time, never "No videos found" beside "Still searching…".
    - A failed search submit ends searching and shows as failed in both the palette and the search menu.
- **Captures:** the debug app ran with IINA's libmpv (`/private/tmp/iina-mpv.bIml/fw`) against a throwaway profile with the two `~/Movies/flick-test` clips, in the macOS style and dark scheme. The screen was locked, so a temporary driver forced frames. Overlay durations in `motion.rs` were multiplied by 20 for the run and restored. What was seen:
  - **A dialog fading in place.** After a synthesized pointer move, `request_delete_video` opened Delete File. At 0.5 s it was part-way faded, and at 4 s it had settled. Its title and buttons were at the same y in every frame, with no rise.
  - **The closing copy not taking Tab.** A synthesized `mouseDown:`/`mouseUp:` on Cancel closed the dialog through GPUI's real click path, and the copy faded out. Shift+Tab, sent with `Window::dispatch_keystroke` during the fade, moved focus to the library's last control, the 1080p card's Delete…, with its ring showing. Deferred dialogs register their tab stops last, so a copy with tab stops would have taken focus there instead. The driver's log confirmed focus was on that card control, not `library-delete-close` or `library-delete-confirm`.
  - **A keyboard close.** After the Shift+Tab, `request_delete_video` showed the dialog at full opacity at 0.35 s, with no entrance. Escape removed it by 0.35 s, with no fading copy, and focus was back on the window.
  - **A volume toast at full opacity.** On the paused 1080p clip, a pointer move and then `scroll_video` with a 30 px wheel delta showed "Volume 86%". The pill was pixel-identical at 0.3 s and 0.7 s, so it had no entrance (a slowed entrance would take 3.2 s).
  - **An anchored panel after a resize.** `handle(Control::Queue)` opened Queue under the title-bar buttons at 1100×740. `window.resize` to 860×560 and to 1300×800 each showed it, 0.3 s later, with its right edge under the button group's right edge.
  - **The capped pinned error.** A 40-file "dropped files could not be added" error on Home showed five lines with Dismiss in view, at 1100×740 and at 760×500, with the page right below it.
- **Driver stand-ins:**
  - The real methods: `request_delete_video`, `open`, `handle(Control::Play | Queue)`, `scroll_video`, and `show_page`.
  - `self.error` set directly for the error.
  - Pointer and keys as real input: synthesized `NSEvent`s sent to GPUI's view, and `Window::dispatch_keystroke`, so the keystroke interceptor and the window-level pointer listeners set the last-input flag themselves.
- **Not done:**
  - No person clicked, dragged, or typed. Still frames show the motion part-way; nobody judged how it feels.
  - The drop target over an open Queue panel wasn't captured. That it hides there comes from the code and GPUI's hit testing: the panel occludes, so neither the probe nor the root is hovered.
  - That a resized panel never shows at the old place for one frame comes from the code. Placement reads bounds measured in the same frame's prepaint; the captures only show the settled frame after each resize.
  - The palette's failed-submit and spinner-delay states were checked in tests, not captured.
  - The first app process exited during the Queue step, with no panic in its log and no crash report. Other agents on this Mac were running Flick at the same time. A relaunch from a renamed copy of the binary ran the same steps to the end.
  - No shipping (Xcode) build, and no Windows or Linux run.
- **Outside this PR's files:** `chrome_ui::inert_button` reads `button_frame`'s base style without changing `button_frame` (owned by #34). `motion.rs` (owned by #33) was changed only for the slowed run, and restored.

#### Round-2 council fixes

Fixes for the round-2 council findings on `aa748fe` (Gemini approved at 9/10; Claude Opus blocked at 8/10 and GPT Sol at 6.5/10), on branch `t3/overlays-and-feedback`, with `runtime-shaders` (no full Xcode on this Mac). `main` had not moved since `46548cf`.

- **Static checks:** `cargo fmt --all -- --check` passed. `cargo clippy --locked --all-targets -- -D warnings` passed with `--features runtime-shaders` and with `--no-default-features`.
- **Tests:** `cargo test --locked --features runtime-shaders --all-targets` passed: 141 library tests, 367 desktop tests (17 ignored), and the integration suites. New or rewritten desktop tests:
  - `overlays_ui`:
    - A keyboard click counts as the keyboard after the pointer moved: Space down, a pointer move, then a `ClickEvent::Keyboard`, and another move before the frame. A mouse click is the pointer, and a key press after a click wins.
    - A dialog closing on its own leaves focus where the palette took it: focus on a dialog button, on the window, or nowhere returns to the window; focus on the palette's field stays there.
    - A dialog reverses from its current opacity: a pointer close a third of the way into the entrance starts the fade-out from that opacity, and a reopen during the fade-out rises from where it got to.
    - The error details start at the top for other words, and for the same error shown again after a dismissal. The same words keep their scroll position.
    - The dialog tests from round 1, rewritten for opacity levels: the fading copy keeps its last contents and only its own timer ends it, a keyboard close has no closing phase, every close is reported, and Reduce Motion stops a dialog already moving.
  - `palette_ui`: the search spinner waits, then stays its minimum. It schedules one wake for the end of the wait, appears then, stays `LOADING_MIN` when the results arrive a frame later, never shows for a fast answer, and starts over for each request.
- **Captures:** the debug app ran with IINA's libmpv (`/private/tmp/iina-mpv.bIml/fw`) against a throwaway profile, in the Windows style and dark scheme, at 1100×740. The screen was locked, so GPUI drew only the frames the temporary driver forced. What was seen:
  - **Info opened with I while the controls were hidden.** The 1080p clip played until the controls had hidden; the capture shows no title bar. With automatic frames off, the driver sent a real `keyDown:`/`keyUp:` for I to GPUI's view, forced exactly one frame, and captured it 300 ms later. That first frame already had the title bar at full opacity and the Info panel under its buttons (panel top at y 46, its right edge under the buttons' measured bounds, x 984–1100, y 4–40). The second forced frame, and one 0.6 s later, had the panel at the same place; only the video had moved on. The driver's log showed `controls_shown` set and the controls change marked at once in that first frame.
  - **A dialog reversed mid-fade,** with `DIALOG_IN` and `DIALOG_OUT` multiplied by 40 for the run and restored. After a pointer move, `request_delete_video` opened Delete File for a symlinked library entry (which Flick refuses to trash, so only Close shows). The driver logged the drawn opacity, and the captures show the dialog part-faded at each step:
    - It was entering at 0.41 when a synthesized `mouseDown:`/`mouseUp:` clicked Close.
    - The closing copy was at 0.36 a frame later, and fell to 0.16.
    - A pointer move and `request_delete_video` reopened it: 0.23 a frame later ("Checking this file…"), then 0.55, then 1.0.
    - Escape then closed it at once, with no fading copy.
- **Driver stand-ins:** `open` for the clip; `pointer_moved_at` set 10 s back so the controls hid on their own; `request_delete_video` for the dialog. Keys, pointer moves and clicks were synthesized `NSEvent`s sent to GPUI's view, so the keystroke interceptor, the window-level pointer listeners, and the buttons' click handlers all ran.
- **Not done:**
  - No person clicked or typed. Still frames show the motion part-way; nobody judged how it feels.
  - Not captured, only checked in tests and code: the keyboard click after a pointer move, focus left with the command center after an async close, the closing transfer-delete list keeping its scroll offset, a replacement error starting at its first line, and the spinner's minimum.
  - The GNOME style, where the jump was also reported, wasn't captured.
  - No shipping (Xcode) build, and no Windows or Linux run. The Windows style was drawn on macOS.
- **Outside this PR's files:**
  - `player_ui.rs` (#33) changed in three places. `fade` returns the element unwrapped for the controls change a title-bar panel made, as it already does with Reduce Motion (one condition). The Speed button and `overlay_label_button` pass their click event to `Overlays::clicked`.
  - The title bar's own show condition wasn't changed: `follow_overlays` shows the controls before the frame is built.
  - `motion.rs` (#33) was changed only for the slowed run, and restored.

#### Round-3 council fixes

Round 3 on `b56e04a`: Claude Opus and Gemini approved at 9/10, and GPT Sol blocked at 7/10 on four races of one frame or less. Gemini also raised the first one below. These are fixed here, on branch `t3/overlays-and-feedback`, with `runtime-shaders`:
- **The instant controls show.** The controls tick could show the controls with their normal fade between a title-bar panel's shortcut and the next frame, so the panel's buttons faded in under it. `set_controls_shown` now marks the change at once whenever it shows the controls for an open title-bar panel, whichever path calls it.
- **A shortcut pressed while the pointer moves.** A pointer move between pressing I and the next frame made the panel animate. A key press now counts for the next frame like a keyboard click does, and only a pointer press undoes it.
- **A palette timer that fires early** (Gemini). A frame woken slightly before the spinner's wait ended found that instant already scheduled and set no new timer, so the spinner waited for the next redraw. The timer now clears its own wake, so that frame schedules again. GPUI's Windows dispatcher can round a timer down; macOS and Linux don't fire early.

Not changed:
- **Results pushing the spinner out of view.** Results that arrive show at once and replace the wait, which is the intended order.
- **A wheel delta not yet applied when a remote deletion closes the dialog.** This needs the deletion to finish inside the same frame as a scroll, and the copy is fading out anyway.

Checks:
- **Static checks:** `cargo fmt --all` made no changes. `cargo clippy --locked --all-targets -- -D warnings` passed with `--features runtime-shaders` and with `--no-default-features`.
- **Tests:** `cargo test --locked --features runtime-shaders --package flick` passed: 141 library tests, 367 desktop tests (17 ignored), and the integration suites. The input-source test now also covers a key press followed by a pointer move before the frame, and the spinner test covers a timer that fires early.
- **Not done:** no captures for this pass. Both races are one frame wide, and the change is covered by the test and by reading the code.

### Shorter README with a dark macOS screenshot on 2026-11-29

Requested by the user: show the new macOS look in dark mode and cut the README's text.
- **The README:** cut from 181 lines to 67. It is now a tagline, links, six one-line features, install, build from source, a line of docs links, and the license. The shortcut table, platform status, and the 15-row docs table now live only in the linked documents.
- **The screenshot:** `docs/screenshots/release/mac-dark-home.png` is the new hero image. The earlier `mac-home.png`, `windows-player.png`, and `gnome-home.png` stay, because the website builds its images from them.

The capture:

- **Build:** the `runtime-shaders` debug build of `main` at `d8c0df8`, which includes #23's Liquid Glass macOS style. It ran on the Mac mini with IINA's libmpv and an isolated profile: macOS style, dark scheme, update checks off.
- **Films:** four Blender open movies from download.blender.org: Big Buck Bunny 640×360, Sintel 720p, Elephants Dream 480p, and Tears of Steel 720p. The Internet Archive copies came down at about 8 KB/s and were abandoned.
- **Profile:** the library listed all four films. Sintel, Tears of Steel, and Elephants Dream had saved positions, and Big Buck Bunny was marked watched.
- **What the capture shows:** the thumbnail worker made all four posters. Home showed Continue Watching with progress and time left, Recently Added, and the 720p and SD badges. The capture is at 1040×640, at 1×.
- **How it was driven:** the screen was locked, so a temporary, uncommitted driver in `ui.rs` resized the window, switched pages, and forced frames. One capture right after a resize showed the previous layout stretched, so the final capture follows a page switch that forces a fresh layout.
- **Not done:** no input was sent and nothing was played. The films and the profile were deleted afterward.

### Shared motion foundation on 2026-11-29

`apps/desktop/src/motion.rs` adds what the three motion batches (player, overlays, library states) build on, so they don't each make their own:
- the easing curves `ease_out`, `ease_in_out`, and `ease`, from `cubic_bezier`
- duration constants
- `Fade`, which reverses from its current value instead of restarting at zero
- `Shift`, a paint-only fade and slide that uses `window.with_element_offset` and leaves layout alone
- the `enter` and `exit` helpers
- `Delayed`, which waits before showing a loading state, keeps it up for a minimum time, and provides buffering hysteresis

The discovery spinner moved to `chrome_ui::spinner` with an ID parameter, turning every 900 ms instead of 1000 ms. Nothing else uses the new code yet; a module-level `allow(dead_code)` says so, and the batches remove it.

Tested on branch `t3/motion-foundation`, on top of `t3/monorepo-layout`:

- `cargo fmt` passed, and clippy passed with `runtime-shaders` and with `--no-default-features`.
- The desktop unit tests passed: 345, 17 ignored. Three of them are new:
  - The curves start at 0, end at 1, rise steadily, and send NaN to 0. CSS `ease` at 0.5 is 0.8024.
  - A `Fade` reversed halfway continues from its current value, ignores a retarget to the target it already has, and jumps under reduce motion.
  - `Delayed` hides work shorter than 250 ms, shows longer work, and keeps it up for 400 ms.
- **Not done:** `Shift`, `enter`, and `exit` haven't run in the app; no capture used them. The first batch to use them checks them in captures.

### Workspace layout, step 1 of 2, on 2026-11-29

Requested by the user: a monorepo layout now that the repository holds a website as well as the app. This step moves files and changes no code.
- **The workspace:** the root `Cargo.toml` is now a Cargo workspace, with the version and shared metadata in `[workspace.package]` and the build profiles at the root.
- **The app:** the `flick` package, with its `src/`, `tests/`, and interface icons, is now `apps/desktop/`.
- **The website** is now `apps/website/`.
- **Shared brand files:**
  - `docs/brand/*.svg`, the fonts, and the macOS icon SVG are now in `packages/brand/`.
  - The app compiles the fonts and the app icon from there.
  - The website keeps committed copies of the brand files. `npm run sync-brand` refreshes them, and `npm run check-brand` compares them, so it still deploys from its own folder.
- **Version readers:** `knope.toml`, `scripts/package-macos.sh`, its test, and the release workflows read the version from `[workspace.package]`. CI's path filters follow the new folders.

Tested on branch `t3/monorepo-layout` from `85fd42c`, on the Mac mini:

- **Rust checks**
  - `cargo fmt --all -- --check` passed.
  - `cargo clippy --locked --features runtime-shaders --all-targets -- -D warnings` and `cargo clippy --locked --no-default-features --all-targets -- -D warnings` passed.
  - Both test runs passed with the same counts as before the move: 141 library unit tests, 342 desktop unit tests, 18 HLS, 8 pairing, 23 server, 7 transfer-route, and 9 transfer tests.
- **Knope 0.24.0:** `knope --validate` passed. `prepare-release --dry-run` with a throwaway patch changeset would set `Cargo.toml` and the `flick` entry in `Cargo.lock` to 0.1.2.
- **Packaging script**
  - `scripts/package-macos.sh --dry-run` reads version 0.1.1 and plans `cargo build --locked --release --package flick`.
  - `packaging/macos/test-package-script.sh` failed 3 checks before this change: two because it expected `Flick-0.1.0-arm64.dmg` after the 0.1.1 release, and "embedded prefix strings are reported". It now reads the version from `Cargo.toml` and fails only that third check. That check also fails on `4aeb860`, before the release, so it predates this change. CI doesn't run this test.
- **Website:** `npm run check-brand` reports the website's copies identical to `packages/brand`. The website wasn't rebuilt or deployed from its new folder.
- **Lint:** ShellCheck 0.11.0 and actionlint 1.7.12 passed on the changed scripts and workflows.

### GPUI versions of the UI skills on 2026-11-29

Requested by the user: port Emil Kowalski's UI skills to Rust and GPUI for Flick's animation and state work. Six project skills were added to `.claude/skills/`:
- **`gpui-motion`:** from `animate`, `choreograph`, `animation-performance`, and `emil-design-eng`.
- **`gpui-review-motion`:** from `review-animations` and its standards.
- **`gpui-states`:** new, built on Emil's rules and the state bugs the council found.
- **`flick-break-ui`:** from `break-ui` and its catalog.
- **`flick-ui-check`:** the capture harness from earlier sessions.
- **`learn-taste`:** copied unchanged.

They are Markdown for agents and change nothing in the build.

Checks:

- **GPUI claims checked against `gpui-0.2.2` source:**
  - **`elements/animation.rs`:** the start time is kept in element state keyed by the element ID. A one-shot animation stops requesting frames when it finishes. A `debug_assert!` requires eased values within `0..=1`. The built-in easings are the ones listed.
  - **`window.rs`:**
    - `request_animation_frame` notifies the current view.
    - `with_element_offset` exists and is used during prepaint.
    - Opacity multiplies down the tree and is applied to shadows.
  - **`img.rs`:** `LOADING_DELAY` is 200 ms, and `with_loading` and `with_fallback` work as described.
  - **`div.rs`:** `TOOLTIP_SHOW_DELAY` is 500 ms, and `.hover()`, `.active()`, and `.focus()` have no transitions.
  - **`view.rs`:** `AnyView::cached` exists.
  - **`styled.rs`:** `truncate`, `line_clamp`, `whitespace_nowrap`, and `flex_shrink_0` exist; there is no `min_w_0`.
- **Flick claims checked against the source:**
  - `t.reduce_motion` in `theme.rs`
  - `FADE` (180 ms) and `STATUS_TIMEOUT` (1.5 s) in `ui.rs`
  - the `Root view rendered` trace
  - `cx.observe(&flick, …)` in `pip_ui.rs`
  - `library_file_unavailable` showing "Unavailable"
  - the lowercase `appearance.style` names
- **`cubic_bezier`** in `gpui-motion` compiled with Rust 1.99.0 and matched CSS reference points: `ease` at 0.5 gives 0.8024, and the strong ease-out gives 0.966. The strong ease-in-out increased steadily over 10,001 samples.
- **Not checked:**
  - The `Fade`, closing-phase, and offset-element snippets haven't been compiled in Flick. They are patterns for the first animation change, which must add them to `motion.rs` with tests.
  - The driver and fixture-server snippets in `flick-ui-check` come from the update notice checks above. In `flick-ui-check` they are written out generically and weren't run again in that form.

### Update notice on 2026-11-29

Requested by the user after 0.1.0 shipped: a "new version available" notice in the app, with a Download button. Before this change, Flick never looked for releases.

Tested on branch `t3/update-banner` from `53ef82b`, on the Mac mini (macOS 27.2).

- **What it does:**
  - `src/updates.rs` runs a worker thread that asks `api.github.com/repos/MohtashamMurshid/flick/releases/latest` at launch and every 12 hours.
  - It reports a release only when its tag is a higher `major.minor.patch` than the build. It skips drafts and pre-releases, and accepts only `http` and `https` links.
  - On Apple silicon Macs it picks the `Flick-macOS-arm64.dmg` asset.
  - The library shows a notice with **Download**, **What's New**, and a close button that saves the version as `updates.dismissed`. The notice appears on every library page, including the first-run Home.
  - **Settings → Updates → Check for updates** saves `updates.check`, defaults to on, and shows the running version.
- **Rust checks.**
  - `cargo fmt --all -- --check` passed.
  - `cargo clippy --locked --features runtime-shaders --all-targets -- -D warnings` and `cargo clippy --locked --no-default-features --all-targets -- -D warnings` passed.
  - The `runtime-shaders` test run passed: 141 library unit tests (1 ignored), 342 desktop unit tests (17 ignored), 18 HLS, 8 pairing, 23 server, 7 transfer-route, and 9 transfer tests. The `--no-default-features` run passed the same library and integration tests.
  - The new tests:
    - five in `updates::tests`: version comparison; reading a newer release and this platform's file; ignoring the same or older versions, drafts, pre-releases, and non-web links; and a loopback server answering 200, 200 with an older version, 404, and 403
    - `store::tests::update_checks_default_on_and_keep_a_dismissed_version`
- **Rendered UI.** The `runtime-shaders` debug build ran with IINA's libmpv, a temporary profile holding the two test clips, and `FLICK_UPDATE_URL` pointing at a loopback server that returned a made-up `v0.2.0` listing. The screen was locked, so a temporary, uncommitted driver in `ui.rs` forced frames and called the same methods the buttons and switch call. Captures showed:
  - "Flick 0.2.0 is available. You have 0.1.0." on Home, with Download, What's New, and the close button, at 1100×740.
  - The same notice at the 760×500 minimum window, with the text wrapping to two lines and nothing overflowing.
  - The new **Updates** section at the end of Settings, with its switch on.
- **Dismiss and the switch.** The driver dismissed the notice, turned checks off, then on again. After each step `settings.json` held:
  - `{"check":true,"dismissed":"0.2.0"}` after the dismissal
  - `{"check":false,"dismissed":"0.2.0"}` with checks off
  - `{"check":true,"dismissed":"0.2.0"}` with checks back on
  
  Turning checks on started a new check, which found 0.2.0 again, and the notice stayed hidden.
- **The first loopback server misled the test.** It was an `nc` loop that answered before reading the request, so reqwest reported "Canceled" and no update arrived. The first dismissal therefore ran with no notice on screen. The rerun above used a small server that reads the request first.
- **GitHub itself.** One launch without `FLICK_UPDATE_URL` asked GitHub and got `403 Forbidden`, because this machine's unauthenticated API quota was used up (`x-ratelimit-remaining: 0`, mostly from the website's builds). Flick logged "Could not check for a newer Flick", showed nothing, and would try again 12 hours later. A successful answer from the real API was not observed. `checks_a_loopback_server` covers 200, 404, and 403 answers.
- **Not done:**
  - Nobody clicked Download or What's New. Both call GPUI's `open_url` with the release's links.
  - Light mode, other styles, Windows, and Linux were not captured. The notice is the shared `notice()` used by the other library notices.
  - No shipping build was made.

### CI runs only when the build changes on 2026-11-29

Requested by the user: stop spending CI time on builds that nothing changed, cache better, and build releases only when releasing.

Measured on run `46255917788` (PR #18 at `861f487`, a typical push before this change):

- **Per push:** the seven jobs took about 46 job-minutes. Every commit on a pull request ran twice, once for `push` and once for `pull_request`, so about 92 job-minutes.
- **Release builds:** in the three Rust jobs, `cargo build --release` took 216 s on Linux, 288 s on macOS, and 342 s on Windows, about half of each job. The redundant `cargo check` took 10 s, 32 s, and 45 s.
- **Packaging:** the macOS package job took 11 minutes, 525 s of it the release build.
- **Caches:** the repository held 18 caches, 15.7 GB in total, which is over GitHub's 10 GB allowance. Most were copies of main's caches saved by branches and pull requests, about 1.3 GB per Rust job.

What changed:

- **`ci.yml` (Native builds)**
  - Runs on pull requests, and on pushes to main only. Branch pushes no longer run it a second time.
  - Starts only when `src/`, `tests/`, `assets/`, `docs/brand/` (the icon is compiled in), `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, or the workflow change.
  - The `cargo check` step is gone, because clippy type-checks every target.
  - The release build runs only when the workflow is started by hand.
  - Only main saves caches.
- **`package-macos.yml`:** the macOS package job moved here. It runs only when `scripts/package-macos.sh`, `scripts/make-test-video.sh`, `packaging/macos/`, `src/playback.rs`, `src/smoke.rs`, or the workflow change, or when started by hand. `release.yml` still packages and smoke-tests every release before publishing.
- **Estimate (from the timings above, not measured):** about 19 job-minutes per pull request commit that changes code, and none for documentation, website, or changeset changes.

Checks:

- actionlint 1.7.12 with ShellCheck 0.11.0 passed on all four workflows. Ruby's YAML parser loads them with the expected triggers and jobs.
- Not yet run on GitHub. This pull request changes both workflow files, so both run on it once. Path filtering is only proven when a later documentation-only pull request starts no Native builds run.

### Website at flick.mohtasham.dev on 2026-11-29

Requested by the user: a website for Flick, hosted on Vercel at flick.mohtasham.dev, with a download section that matches the release setup above. The site lives in `website/`: an Astro 7.4.12 static site with one landing page and a 404 page. It is the Vercel project `flick` in the `mohtashams-projects` team, deployed with `vercel deploy --prod` from `website/`. [website/README.md](../website/README.md) describes it.

Tested on branch `t3/flick-website` from `a54cd8b`, on the Mac mini. Nothing outside `website/` changed except a row in the README and this entry. Nothing here touches the app, so no Rust checks were run.

Checks:

- **Build.** `npm ci` and `npm run build` passed with Node 24.21. The output has no inline scripts or styles, which the Content-Security-Policy forbids. TypeScript 5.9.3 (`tsc --noEmit --strict`) passed on `src/scripts/*.ts` and `src/consts.ts`.
- **Rendering.** Playwright drove Chrome for Testing 159, at device scale 2, against the local build and then the live site. Pages were captured in light mode at 1920×1080, 1440×900, 1280×800, 1024×768, 820×1180, 390×844, and 360×740, and in dark mode at 1440×900 and 390×844. At every size:
  - The page did not scroll sideways (`scrollWidth` equal to the viewport).
  - Geist loaded from the site.
  - The only cross-origin request was `api.github.com/repos/MohtashamMurshid/flick/releases/latest`.
  - The screenshots were read by eye. In the hero, the app screenshot bleeds off the panel's right and bottom edges, and the headline stays on two lines from 1024 px up.
- **Download states, with GitHub's answer mocked:**
  - A release with `Flick-macOS-arm64.dmg`: the section showed "Flick 0.2.0 · November 30, 2026", the size, and the digest. The button linked to `releases/latest/download/Flick-macOS-arm64.dmg`, and the hero badge changed to "Flick 0.2.0 for Mac is out".
  - A release without the DMG, a 403, a failed request, and a request that never answers (after the 8-second timeout) all fell back to "Build from source", linked to the README's Getting started. They also showed the note that the macOS steps apply once a release exists.
  - A reload within ten minutes reused the `sessionStorage` answer and made no API request.
- **Controls.**
  - The copy button put `curl -fsSL https://flick.mohtasham.dev/install.sh | bash` on the clipboard.
  - The screenshot tabs switched on click and with the arrow keys, and focus followed.
- **Live site, from this Mac, after the last deploy:**
  - `vercel domains verify` reported flick.mohtasham.dev configured correctly, by A records on Vercel's nameservers.
  - `https://flick.mohtasham.dev/` answered 200 over valid TLS, with the CSP, `Referrer-Policy`, `X-Content-Type-Options`, and `Permissions-Policy` headers.
  - `/install.sh` answered 307 to `raw.githubusercontent.com/MohtashamMurshid/flick/main/scripts/install-macos.sh`, which answered 200 with the script #20 merged.
  - An unknown path answered 404 with the site's 404 page.
  - GitHub's latest-release API answered 404, since nothing is released yet, and the page showed the build-from-source state. The browser console showed that 404 and no CSP violations.
- **Vercel setup.** `vercel link` connected the GitHub repository to the new project on its own. Git-triggered builds would have started from the repository root and failed, so the connection was removed with `vercel git disconnect`. The project deploys only from the CLI.

Not done:

- The site was not opened in Safari or Firefox, or on a real phone; phone widths were emulated in Chromium.
- No screen reader was used. Headings, landmarks, tab roles, and alt text were written for one, but were not checked with one.
- The "available" download state has only run against a mocked GitHub answer. Nobody has downloaded a DMG from the site, because no release exists.
- `curl -fsSL https://flick.mohtasham.dev/install.sh | bash` was not run. Without a release it can only stop at the download step.
- No Lighthouse or other performance audit was run. Page weight was measured instead, with the DevTools protocol in the same browser against the live site, scrolled to the bottom. It came to 187 KB in 10 requests at 1440 px and at 390 px: 99 KB for the hero screenshot, 67 KB for the two fonts, and 8 KB of HTML. The other two screenshots load only when their tab is chosen.

**Later the same day: the install command and GitHub numbers.** Requested by the user: the `curl` install command up front, and the GitHub star count and other numbers.

- **What changed.**
  - The hero has the install command with a copy button.
  - The nav's GitHub button shows the star count.
  - A new "Built in the open" panel shows stars, forks, commits, the latest release, the license, and the last push.
- **Where the numbers come from.** The build fetches them from GitHub's API, and the browser refreshes them, as `website/README.md` describes. The build renders the download section from the release it sees, so v0.1.0 shows as a download without waiting for the browser.
- **Release.** By then, v0.1.0 was published with `Flick-macOS-arm64.dmg` (41,573,410 bytes). The asset's API digest matched the `.sha256` file. The stable `releases/latest/download/` links for the DMG and the checksum both answered.

Checks:

- **Build.** `npm run build` passed. Built with `GITHUB_TOKEN=$(gh auth token)`, the token appeared nowhere in `dist/`. TypeScript 5.9.3 strict passed on `src/lib/github.ts`, `src/scripts/*.ts`, and `src/consts.ts`. The output still has no inline scripts or styles.
- **Mocked GitHub.** In Chromium:
  - A newer release (v0.2.0) and new counts replaced the built ones everywhere. That included the commit count read from the `Link` header (345).
  - A 404 and a release without the DMG switched the download section back to build from source.
  - A 403 and a failed request kept the built values and the built download state.
  - A reload within ten minutes made no API requests.
  - The hero's copy button put the command on the clipboard.
- **Commit count.** The first run showed a bug: a `Link` header the browser can't read gave a count of 1. That came from the mock, which didn't expose the header. GitHub sends `Access-Control-Expose-Headers: … Link …`, checked with `curl`. The code now treats a missing header as unknown, so the built count stays.
- **Rendering.**
  - The page was captured at 1440, 1280, 820, 390, and 360 px, and in dark mode at 1440 and 390 px. None of them scrolled sideways.
  - The hero logo had been shrinking at 1280 px, because the GitHub button grew with the star count. The nav widths were then measured at 14 widths from 721 to 1920 px. All four nav links now show from 1366 px up; Features and Download show from 1200 to 1365 px; the links hide from 1024 to 1199 px, as before.
  - On phones, the command stays on one line and scrolls sideways.
- **Live site, after the deploy.**
  - Vercel's build reached GitHub without a token. The served HTML has 76 stars, 5 forks, 112 commits, release 0.1.0, and the download section in its available state.
  - This Mac had used up its 60 unauthenticated API requests for the hour, so the browser's refresh got 403s. The page kept the built numbers, which shows the fallback working on the real site. The console showed no CSP violations.

CodeRabbit raised two points on the pull request, and both held. Each was fixed and checked in Chromium:

- **Download links.** The links pointed at `releases/latest` while the version and digest shown could come from the build or the ten-minute cache, so a release published in between would pair one release's file with another's checksum. The DMG and checksum links now point at the shown release's own files.
  - The built page links to `releases/download/v0.1.0/`, and both files there answered.
  - A mocked v0.2.0 moved both links to v0.2.0.
  - A `browser_download_url` outside the repository was ignored for the address built from the tag.
  - A release without the checksum file linked its release page instead.
- **Screenshot panels.** The panels can now be focused, as the WAI-ARIA tabs pattern asks when a panel holds nothing focusable. After ArrowRight on the tabs, Tab moved to the Windows panel.

Not done:

- Nothing more was checked in Safari, Firefox, on a phone, or with a screen reader.
- No `GITHUB_TOKEN` is set on Vercel. If its build is ever rate-limited, the page shows dashes until a visitor's browser fills in the numbers.

### macOS style follows macOS 27 Liquid Glass on 2026-11-29

Requested by a user: make the macOS style look like macOS 27's Liquid Glass. The style had followed macOS 26, with a sidebar floating inside the window.

Tested on branch `t3/macos-27-liquid-glass` from `2d20328`, then rebased onto `35b2a6f` (release 0.1.0). Format, both clippy runs, and both test runs were repeated after the rebase. The rendered captures were made before it, apart from one launch after it, noted below.

Sources:

- Apple's macOS page and its "What's new" support article for macOS 27 list uniform toolbars, edge-to-edge sidebars, updated window shapes, more uniform glass, and improved contrast. Coverage by 9to5Mac and MacRumors adds colored sidebar icons, one window radius for all apps, and a darkened edge on glass. None of these give sizes.
- Sizes and colors were measured on this Mac mini, which runs macOS 27.2 (26B123). A temporary AppKit program, not committed, drew:
  - a source-list sidebar and a unified toolbar
  - push, large, and extra-large buttons
  - a switch, a checkbox, a pop-up, a slider, and a segmented control
  - search and text fields
  - a grouped SwiftUI form and an `NSMenu`

  `screencapture -l` captured it in light and dark mode, and raw sRGB pixels were read. The window was inactive because the screen was locked. Accent colors for active controls come from the existing theme, not from the capture. Desktop tinting had warmed the measured grays, so neutral grays of the same lightness are used.

What changed in the macOS style:

- **Sidebar:** it now runs edge to edge, with no float, border, or shadow. Rows are 24 pt and inset 10 pt, with 8 pt corners. The current page is semibold. Icons keep the accent color.
- **Toolbar:** a 52 pt uniform toolbar over the page, with a hairline below it. Page actions sit on one 38 pt glass capsule, and the search field is another capsule. They are 6 pt apart and 8 pt from the window edge. Glass is an opaque fill inside a darker 1 pt edge, because GPUI 0.2.2 cannot blur what lies behind an element. With "Show button labels" on, the capsule holds labeled items.
- **Controls:**
  - Buttons and segmented controls are 24 pt with 6 pt corners. Buttons have no shadow.
  - Segments fill the control's height. The chosen segment is darker, and a short line divides two unselected segments.
  - The switch is 54×24 with a 32×20 capsule knob. The slider has a 6 pt track and a 20×16 capsule knob.
  - Checkboxes are 16 pt with 5 pt corners. Text fields are 24 pt on white, or `#181818` in dark mode.
  - Grouped lists are a borderless fill with 12 pt corners, and their dividers are inset 10 pt.
  - Menus have 14 pt corners, a glass edge, a 5 pt inset, and 24 pt rows. Dialogs use the 20 pt window radius.
  - Icon buttons round fully on hover.
- **Player:** the floating HUD has 24 pt corners. Its glass has a bright inner rim and a dark 1 pt outer ring, at the previous HUD's 78% opacity. The Back button and the right-hand titlebar buttons sit on glass over the video.
- **Colors:**

  | | Window | Toolbar | Sidebar | Buttons |
  |---|---|---|---|---|
  | Light | `#ffffff` | `#ffffff` | `#f3f3f3` | black at 7.5% |
  | Dark | `#232323` | `#2b2b2b` | `#282828` | white at 8% |

- **Shared code:**
  - Posters now pass their corner radius to the image. GPUI does not clip an image to its container's rounded corners, so posters were square in every style. They now round at each style's card radius.
  - Context menus, the search menu, and the player menu no longer replace the popover's radius with `card_radius`. Those two values were equal for Windows and GNOME.

Checks:

- `cargo fmt --all -- --check` passed.
- `cargo clippy --locked --features runtime-shaders --all-targets -- -D warnings` and `cargo clippy --locked --no-default-features --all-targets -- -D warnings` passed.
- The `runtime-shaders` test run passed: 141 library unit tests (1 ignored), 336 desktop unit tests (17 ignored), 18 HLS, 7 pairing, 23 server, 7 transfer-route, and 9 transfer tests. The `--no-default-features` run passed the same library and integration tests. `platform_specs_are_unchanged` now checks the macOS 27 sizes and radii. `palettes_meet_wcag_aa` passed with the new colors.
- Rendered UI: the `runtime-shaders` debug build ran on the Mac mini with IINA's libmpv. The library held six APFS clones of `Flick Test 1080p.mp4`, and settings were in a temporary folder. The screen was locked, so a temporary, uncommitted driver in `ui.rs` set state and forced frames. It was removed before the final checks above. Captures showed:
  - Home, All Videos, Settings, and the card menu in light and dark mode at 1100×740
  - toolbar items with labels
  - Settings with high contrast
  - Home and the player at the 760×500 minimum, with nothing overflowing
  - the player paused on a frame, with the HUD and titlebar glass

  Windows and Vercel were captured on Home, and Vercel with its card menu. Their only visible change is rounded posters.
- After the rebase, the rebased `runtime-shaders` build was launched once without the driver. Its first frame showed the new Home page in dark mode. The posters were still loading, and the locked screen stops later frames.
- Two problems were found in these captures and fixed:
  - Section titles indented to line up with form rows no longer lined up with descriptions and card grids, so they keep their previous 4 pt indent.
  - At 72% opacity, video colors showed too strongly through the unblurred HUD, so the HUD is back to 78%.
- Not done:
  - Nobody clicked, hovered, or pressed Tab in the real window.
  - Tooltips, the delete dialog, the onboarding flow, and the Shows, History, Downloads, and Shortcuts pages were not captured.
  - The window was never active, so the accent colors of active controls were checked only in Flick's captures, not against macOS.
  - Nothing ran on a Retina display, where a 1 pt edge is 2 pixels.
  - Nothing was checked on Windows or Linux.
  - No shipping build was made.
  - The README screenshot `docs/screenshots/release/mac-home.png` still shows the macOS 26 style.

### Versions, changesets, and macOS release downloads on 2026-11-29

Requested by the user: a versioning system with changesets, and a way to ship the macOS app without notarizing it, since they have no Apple Developer account. Before this change, Flick had never been released or tagged. `Cargo.toml` said 0.1.0, nothing recorded changes, and the binaries had no `--version`.

Tested on branch `t3/chain-sets-versioning-website` from `2d20328`, on the Mac mini (macOS 27.2). The change adds:

- `knope.toml`, `.changeset/`, and `CHANGELOG.md`, for Knope 0.24.0.
- `.github/workflows/prepare-release.yml` and `release.yml`.
- `scripts/install-macos.sh`.
- `--version` on all four binaries.
- `docs/RELEASING.md`.

Checks:

- **Knope 0.24.0** (its `aarch64-apple-darwin` release binary), run on a scratch clone:
  - `knope --validate` passed with this `knope.toml` once a changeset existed.
  - A `minor` changeset on 0.1.0 previews 0.1.1. Knope applies the 0.x rule, which `docs/RELEASING.md` explains.
  - Two release cycles, run under `/bin/bash` with the workflow's own version-choosing shell code:
    - In cycle 1, `CHANGELOG.md` had no 0.1.0 section, so the code chose `--override-version 0.1.0`. `knope prepare-release` then committed `chore: prepare release 0.1.0` on `release`. That commit bumped `Cargo.toml` and `Cargo.lock`, added the changelog section, and deleted both changesets. The push step failed as expected, since the clone had no remote by then.
    - After `release` was merged into `main` and a `patch` changeset added, cycle 2 used no override and previewed 0.1.1.
  - `knope release --dry-run` on a detached HEAD with stand-in files in `artifacts/` would tag `v0.1.0` at that commit. It would name the release "0.1.0 (2026-11-29)", use the changelog section as the body, and upload both files.
- **Scratch mishap.** An earlier test ran `knope prepare-release` without `--dry-run` while the scratch clone's `origin` was this worktree. It pushed a `release` branch into the local repository. That branch was deleted at once. Nothing reached GitHub: `gh` showed no `release` branch there and no new pull request.
- **Workflow lint.** actionlint 1.7.12 with ShellCheck 0.11.0, both downloaded to a temp folder, passed on `prepare-release.yml` and `release.yml`. On `ci.yml` it reports SC2046 on the keychain line, which this change does not touch. Ruby's YAML parser loads all three workflows.
- **Script lint.** ShellCheck 0.11.0 passed on `scripts/install-macos.sh`, `scripts/package-macos.sh`, and `packaging/macos/test-package-script.sh`. `/bin/bash -n` (3.2) passed on the installer. CI's `macos-package` job now runs ShellCheck and `bash -n` on the installer too.
- **The installer, against a stand-in release.** The stand-in was a `file://` folder holding a dummy C program, signed ad hoc as `Flick.app`, in a UDZO DMG with its `.sha256`. Each run used `FLICK_RELEASE_URL` and a temporary `FLICK_INSTALL_DIR`:
  - A fresh install passed the checksum and signature checks. The installed app had no extended attributes, so no quarantine, and it ran.
  - A reinstall moved the previous copy to `~/.Trash`. That dummy was then deleted.
  - A wrong checksum exited 1 and installed nothing.
  - A missing release exited 1 with the build-from-source hint.
  - Piping the script through `curl -fsSL file://… | /bin/bash` installed the app.
- **Rust checks.**
  - `cargo fmt --all -- --check` passed.
  - `cargo clippy --locked --features runtime-shaders --all-targets -- -D warnings` and `cargo clippy --locked --no-default-features --all-targets -- -D warnings` passed.
  - The `runtime-shaders` test run passed: 141 library unit tests (1 ignored), 336 desktop unit tests (17 ignored), 18 HLS, 7 pairing, 23 server, 7 transfer-route, and 9 transfer tests. The `--no-default-features` run passed the same library and integration tests.
  - After the tests, the three helper binaries were given their own `name`. Format and both clippy runs passed again.
  - In the `runtime-shaders` debug build, `--version` and `-V` print `Flick 0.1.0`, `flick-serve 0.1.0`, `flick-transfer 0.1.0`, and `flick-fetch 0.1.0`. `flick --help` lists `flick --version`. No shipping build was made.

Not done:

- Neither workflow has run on GitHub. `prepare-release.yml` first runs when this pull request merges, and `release.yml` when the release pull request merges. On 2026-11-29 the repository's Actions setting for creating pull requests was off (`can_approve_pull_request_reviews: false`). `prepare-release.yml` needs it on.
- No real Flick DMG was built or installed. This Mac has no full Xcode and no libmpv, so the installer was tested with a dummy app only.
- Nobody downloaded a DMG in a browser to see Gatekeeper's prompt or try **Open Anyway**. The statements about Gatekeeper in [Packaging](PACKAGING.md#distributing-without-a-developer-id) come from Apple's announced behavior and press reports, not from a test here. That includes permission prompts repeating after an update.
- The website, and the `flick.mohtasham.dev/install.sh` redirect it serves, are built in a separate thread and pull request.

### Screenshot button in the player on 2026-11-29

Requested by a user: a screenshot button in the player, with a setting to show or hide it. Before this change, a screenshot could only be saved with the S shortcut, the menu bar, or the command center. The player controls had no button for it.

Tested on branch `feat/player-screenshot-button` from `e3425d6`. The player controls now have a camera button that saves the frame through the existing Screenshot shortcut, `Control::Shortcut(Shortcut::Screenshot)`. It uses the same folder, name, format, and subtitle settings. **Settings → Screenshots → Show screenshot button** turns it off. The setting is saved as `player.screenshot_button` and defaults to on; settings saved before it existed load as on. In the macOS HUD, the button sits after the volume slider. The right column has no room for it at the 760 px minimum window width. In the other styles it sits after Video adjustments.

Checks:

- `cargo fmt --all -- --check` passed.
- `cargo clippy --locked --features runtime-shaders --all-targets -- -D warnings` and `cargo clippy --locked --no-default-features --all-targets -- -D warnings` passed.
- The `runtime-shaders` test run passed: 141 library unit tests (1 ignored), 336 desktop unit tests (17 ignored), 18 HLS, 7 pairing, 23 server, 7 transfer-route, and 9 transfer tests. The desktop unit tests were run again on the final tree after the temporary driver was removed. The `--no-default-features` run passed the same library and integration tests. `defaults_match_flicks_earlier_behavior` now checks that the button defaults to on and that a saved `false` loads.
- Rendered UI: the `runtime-shaders` debug build ran on the Mac mini with IINA's libmpv, playing the 90 s `Flick Test 1080p.mp4` clip and then paused. The screen was locked, so a temporary, uncommitted driver in `ui.rs` forced frames and set state. Captures showed:
  - The camera button in all seven styles at the 760×500 minimum window, with nothing overflowing.
  - The macOS HUD at 1100×740, with the button on and off.
  - The new Settings row with its switch off and on.
- The driver called the same control the button's click calls. That saved `Flick Test 1080p at 0.07.png`, a 1920×1080 PNG, in the configured folder. The settings file then held `"screenshot_button": false` and later `true`, written through `set_player`, which the switch also uses.
- Not done:
  - Nobody clicked the button or the switch, or pressed Tab to the button, in the real window.
  - Tooltips were not captured.
  - Nothing was checked on Windows or Linux.
  - No shipping build was made.

### CI failures after billing was restored on 2026-11-29

GitHub Actions had not started a job since 2026-11-10, when the account was locked for billing. Once it ran again, on `9572f84` and then `e3425d6`, the macOS jobs mostly passed, but every Windows and Linux job failed. There were four causes, none from the design work:

- **Lint on Linux and Windows:** CI treats warnings as errors.
  - `src/notify.rs` had its AppleScript helpers on every platform, but only macOS uses them. Its text cleanup and length limits were also built on Windows, which shows no notifications.
  - `RemoteCommand::TogglePlayPause` is never sent on Windows, which reports Play and Pause separately.
  - `tests/remote_transfers.rs` imported `FetchPhase` and `FetchRow` for a test that only runs on Unix.
  - Each now has a matching `#[cfg]`.
- **`remote_serve::tests::an_opened_code_pairs_through_v1_pair_once` failed on macOS CI** with "Connection reset by peer".
  - `POST /v1/pair` answered 404, when no code was open, before reading the request body. The rate limiter's 429 did the same.
  - Closing a connection with unread bytes resets it, and on macOS the reset can discard the reply before the client reads it. A real Flick pairing at that moment would also see a reset instead of the server's message.
  - The server now reads the body first, at most 4096 bytes and for at most 10 seconds, so a stalled client cannot hold the connection.
- **`remote::transcode::tests::output_is_read_through_a_bound` failed once on Linux CI**, ending in "y" instead of "last line".
  - Its script killed `yes` and printed the last line at once. The killed `yes` could still write once more.
  - The script now waits for it.

Tested on branch `t3/fix-ci-failures` from `e3425d6`, on the Mac mini:

- **Lint for Linux and Windows:** the whole crate cannot be cross-linted here, because `aws-lc-sys` needs those platforms' C toolchains.
  - Instead, `src/notify.rs` and `src/now_playing.rs` were linted alone in a temporary crate that uses them as the app does. The command was `cargo +1.99.0 clippy --offline --target x86_64-unknown-linux-gnu` and `--target x86_64-pc-windows-msvc`, with `--all-targets -- -D warnings`.
  - On `e3425d6`'s files it reported exactly CI's errors. With the fixes it passed for both targets.
  - The `remote_transfers.rs` import was checked by reading: the two types are used only inside the `#[cfg(unix)]` test.
- **Pairing reset:** a new integration test, `a_refused_pair_request_is_answered_when_its_body_arrives_late`, sends the headers, waits 200 ms, then sends the body.
  - On `e3425d6` it failed every time with "Connection reset by peer (os error 54)".
  - With the fix it passes, and it checks both the 404 message and the limiter's 429.
  - With only the limiter fix reverted, it failed at the 429.
  - The original test passed 60 times in a row here before the fix, so CI's timing was needed to show the reset without the new test.
- **Transcode race:** 48 runs of the old script line, 8 at a time, ended in something other than "last line" 6 times. The new line, with `wait`, never did.
- **Local checks:** `cargo fmt --all -- --check` and both clippy configurations passed. Both test runs passed: 141 library unit tests, 336 desktop unit tests, 18 HLS, 8 pairing (one new), 23 server, 7 transfer-route, and 9 transfer tests.
- **CI on the first push, `08518c9`:** lint passed on all three systems. The Linux and macOS tests passed, and Windows passed its 333 desktop and 120 library unit tests.
  - `remote_server::caches_are_pruned_oldest_first` failed on Windows with "Access is denied. (os error 5)". The test opened a folder with `File::open` to set its time, which Windows refuses.
  - On Windows the test now opens the folder with `FILE_FLAG_BACKUP_SEMANTICS` and `FILE_WRITE_ATTRIBUTES`, the flags the `filetime` crate uses, and closes it before pruning. That code passed `cargo +1.99.0 clippy --target x86_64-pc-windows-msvc` in a scratch crate.
  - The app's own `touch` only changes the time of files, which Windows allows.
  - `cargo test` stopped at that failure, so the Windows `remote_transfers` and `transfers` tests had not run yet.
- **CI on `182c747`, PR run 46241889019:** all eight jobs passed, the first fully green run since 2026-10-31.
  - Every job ran its format, check, lint, test, and release build steps for its platform. The only steps skipped were other platforms' setup and the Developer ID signing, which needs secrets that pull-request runs do not get.
  - Linux: 141 library and 339 desktop unit tests, 18 HLS, 8 pairing, 23 server, 7 transfer-route, and 9 transfer tests.
  - Windows: 120 library and 333 desktop unit tests, 8 pairing, 21 server, 6 transfer-route, and 8 transfer tests. The HLS tests and some others are Unix-only.
  - The macOS jobs also built and checked the ad hoc signed app and DMG. These are desktop builds and backend tests: nothing played interactively on Windows or Linux.

### Vercel and Cloudflare follow their published design rules on 2026-11-29

Reported after #16: the Vercel and Cloudflare styles did not look like either product, Vercel's sidebar showed a "Local" pill, and in fullscreen both sidebars kept a gap on the left where the traffic lights would be.

Tested on branch `t3/vercel-cloudflare-design-rules` from `9572f84`. Sources, read on 2026-11-29:

- **Vercel:** `vercel.com/design.md`, Vercel's own design guide for agents, published 2026-08-31. Also the token values in the `vercel.com/geist/vercel-brand.css` stylesheet it links, and the Markdown versions of the Geist pages (`vercel.com/geist/<page>.md`): colors, typography, materials, button, entity, menu, switch, toggle, and empty state.
- **Cloudflare:** the `cloudflare/kumo` repository, last commit 2026-11-24:
  - `skills/kumo-design/SKILL.md`, Cloudflare's design rules
  - `packages/kumo/ai/USAGE.md`
  - `theme-kumo.css`
  - the Sidebar, LayerCard, Button, and Text components
  - the PageHeader and ResourceList blocks

The colors from #16 already matched these files: every Kumo token converted from OKLCH gave the same sRGB value. One exception was Kumo's default text, which is `#18181b`, not `#171717`. The published rules had not been applied, and those are what changed:

- **Sentence case:** this is Kumo's `heading-case` rule, and design.md asks for it for headings. Vercel and Cloudflare now use it for page titles, sidebar links, breadcrumbs, section titles, buttons, segmented controls, menu items, dialog titles, tooltips, and the style picker. Examples: "Recently added", "All videos", "Add folder…", "Delete file…". Flick, Mac, Trash, Tailscale, Picture in Picture, Now Playing, and acronyms keep their capitals. The platform styles, Linear, and PostHog are unchanged.
- **No pill or chevron in Vercel's sidebar:** design.md rejects "a badge, pill, or rounded capsule for ordinary metadata". The chevron suggested a switcher with nothing to switch to.
- **Flat placeholders:** a video without a poster now shows a flat `gray-100` or `kumo-recessed` tile with a gray icon, not a colored gradient. design.md rejects decorative gradients, and Kumo's first rule is semantic tokens only.
- **A More button on cards and rows:** each card's Remove and Delete buttons became one "⋯" button beside the title. It opens the card's existing context menu, as actions sit behind menus on Geist entities and Kumo resource lists. Tab reaches it once per card. The All videos grid reserves less height per row to match, since cards lose their button row.
- **Kumo type sizes:** page titles are 30 px semibold, the `heading` size of Kumo's PageHeader and ResourceList blocks, up from 24 px. Page descriptions are 16 px (`text-lg`), and card details are 14 px, Kumo's content size. Geist card details are 13 px (`label-13`).
- **Fullscreen:** the room kept for the macOS traffic lights is now 0 in fullscreen, in every style's sidebar and player titlebar. `Flick::render` records `window.is_fullscreen()` for that frame.

Checks:

- `cargo fmt --all -- --check` passed.
- `cargo clippy --locked --no-default-features --all-targets -- -D warnings` and `cargo clippy --locked --features runtime-shaders --all-targets -- -D warnings` passed.
- The `runtime-shaders` test run passed: 141 library unit tests (1 ignored), 336 desktop unit tests (17 ignored), 18 HLS, 7 pairing, 23 server, 7 transfer-route, and 9 transfer tests. The `--no-default-features` run passed the same library and integration tests.
- New tests:
  - `sentence_case_keeps_names_and_acronyms` checks the case rules and that only Vercel and Cloudflare change case.
  - `tab_moves_through_a_more_button_as_one_action` checks Tab and Shift+Tab around the More button.
  - The Cloudflare token test now expects 30 px titles.
- Screenshots: the `runtime-shaders` debug build on the Mac mini, whose screen was locked, driven by a temporary, uncommitted driver in `ui.rs`.
  - Vercel and Cloudflare, light and dark, on Home and Settings, with real posters drawn through IINA 1.5.1's libmpv and with placeholders.
  - Vercel History, All videos in both styles, and the card menu opened through `open_card_menu` in each style.
  - The macOS style on Home and All Videos, to confirm it keeps Title Case, gradients, and its Remove and Delete buttons.
  - Two problems were found in these captures and fixed: the segmented filter and sort labels kept Title Case, and the All videos grid left the old button row's height empty under each card.
- Fullscreen in the screenshots was simulated. The driver forced the new flag on instead of switching the window to fullscreen, which was not tried with the screen locked. The sidebar header moved to the window edge.
- Not done:
  - Nobody clicked the More button or pressed Tab through it in the real window.
  - The window never entered real fullscreen.
  - The Shows, Downloads, and Shortcuts pages were not captured in these two styles.
  - Nothing was checked on Windows or Linux.

### Company design systems on 2026-11-29

Tested branch `t3/add-tech-company-themes`, based on `ebd325f` and then rebased onto `5260f9b` (the picture-in-picture fix). After the rebase, `cargo fmt --all -- --check`, both clippy configurations with `-D warnings`, and both test runs passed again with the same counts as below; nothing was captured or played again after the rebase. It adds four interface styles beside macOS, Windows 11, and GNOME. Each follows a company's product, not just its colors.

| Style | Shell | Controls | Type and icons |
|---|---|---|---|
| Cloudflare (Kumo) | 260 px sidebar with a 58 px header, labeled groups, and a footer; breadcrumb bar with search; page title with a description | Gradient blue primary buttons, squircle switches, recessed segmented tabs, raised-range slider, top-anchored dialogs over a gray scrim | Inter, Phosphor |
| Vercel (Geist) | Sidebar with a scope switcher; slash breadcrumbs; 32 px page titles on a background-200 canvas | Black and white buttons, Geist's segmented Switch, blue toggles, a modal with a footer bar, inverted tooltips | Geist, Geist Mono, Lucide |
| Linear | Sidebar on the window background with a workspace switcher; the page as an inset, bordered, rounded panel | 28 px controls, indigo accents, a compact view switcher | Inter at 13 px, Lucide |
| PostHog (Lemon UI) | 215 px navigation bar with a project switcher; scene header with breadcrumbs; title section with a divider | Framed Lemon buttons, LemonSwitch, joined segmented buttons, LemonModal, LemonBanner | System font or RoundHog, PostHog's icons |

Each style also has its own player bar:
- Cloudflare: a floating Kumo bar with a Meter-style timeline.
- Vercel: a Geist panel with Geist Mono times.
- Linear: one compact bar.
- PostHog: a docked bar modeled on its session replay controller, with the seekbar across the top.

Menus, the search menu, the command palette, cards' small buttons, checkboxes, notices, onboarding, and the Settings previews follow each style too. In every style, the app now draws its real icon, the firefly from `docs/brand/flick-app-icon.svg`, where it used to draw a gradient square with a play triangle.

Sizes that differ between styles moved into `theme::Spec`, and a test keeps the platform styles' values unchanged. Sources, read on 2026-11-29:
- Kumo: `theme-kumo.css` and components in `cloudflare/kumo`.
- Geist: the `--ds-*` tokens and component markup on vercel.com/geist.
- Linear: the tokens in linear.app's stylesheets.
- PostHog: `base.scss`, the navigation bar, button primitives, Lemon UI, and session replay controller in `PostHog/posthog`.

Vercel's changelog says its dashboard moved to a sidebar in February 2026 but gives no visual specs, so that layout is built from Geist's components. Same Mac mini as the entries below: no Xcode, no installed libmpv, and the screen was locked.

- `cargo fmt --all -- --check`, `cargo clippy --locked --features runtime-shaders --all-targets -- -D warnings`, and `cargo clippy --locked --no-default-features --all-targets -- -D warnings`: passed.
- `cargo test --locked --features runtime-shaders --all-targets`: 141 library unit tests (1 ignored), 334 desktop unit tests (17 ignored), 18 HLS, 7 pairing, 23 server, 7 transfer-route, and 9 transfer tests, all passed. `cargo test --locked --no-default-features --all-targets` also passed. Earlier on this branch, `remote_serve::tests::an_opened_code_pairs_through_v1_pair_once` failed once in a full run. It passed five times alone and in every later run, and this branch does not change `src/remote_serve.rs`. New or extended tests:
  - `palettes_meet_wcag_aa` covers all seven styles, light and dark, every accent, and high contrast, including PostHog's framed button labels.
  - Each company style keeps its own tokens, fonts, and icon set.
  - The platform styles' sizes are unchanged.
  - Every icon loads in every icon set, falling back where PostHog has none.
  - The app icon's colors are swapped for GPUI's SVG path (see below).
- `packaging/macos/test-package-script.sh`: 34 checks passed and 1 failed. The passing checks include the license check, which now also expects `Geist-OFL.txt` and the four icon licenses. The failing check is "embedded prefix strings are reported", and it fails the same way on an unmodified copy of `ebd325f`.
- Desktop build and playback: `cargo build --features runtime-shaders --bin flick` ran with temporary `FLICK_SETTINGS_PATH` and `FLICK_DATA_DIR`. A temporary, uncommitted hook in `ui.rs` set the style, scheme, and page from a command file, opened videos, and forced frames while the screen was locked. The hook has been removed and the tree rebuilt.
  - libmpv came from IINA 1.5.1's DMG (SHA-256 `f414507e…598cd`, Developer ID signature verified, team `67CQ77V27R`). It was copied to a temporary folder and used through `FLICK_MPV_LIBRARY` and `DYLD_LIBRARY_PATH`. Launching through `/usr/bin/nohup` strips `DYLD_*`, so libmpv failed to load that way; starting Flick directly worked.
  - Seven local clips came from `scripts/make-test-video.sh`. Posters were drawn from them, and the player played them with null audio.
  - Captured in every company style: Home and Settings in light and dark, the player bar in light and dark while a clip played, All Videos, the Delete File dialog, and the first onboarding step.
- Found and fixed while checking:
  - Linear's page panel sat in a block wrapper, so rows did not span its width and their controls hugged the labels. It is now a flex row.
  - The small Remove and Delete buttons on cards were full height in the company styles. They now use each system's small button size.
  - PostHog's seek buttons mixed icon families, and its fullscreen button showed an expand icon. They now use PostHog's own `IconSkipBackward` (mirrored for forward) and `IconFullScreen`.
  - The converted PostHog checkmark drew its clip rectangle as a filled square. The converter now drops clip paths.
  - Geist Mono was bundled but never registered, so Vercel's times fell back to another font. It is now registered, and a later capture of the Vercel player shows its times in Geist Mono.
  - GPUI 0.2.2 converts PNG and JPEG frames to BGRA but not SVG ones, so the app icon first drew with red and blue exchanged: a blue play button and pink wings. The icon's colors are now exchanged before drawing, and the welcome page shows the amber and lavender of the Dock icon.
- Not done:
  - Nothing was clicked, hovered, or typed. Hover, pressed, and keyboard focus states were not seen.
  - Not captured in the company styles: the search menu, the card menu, the command palette, and the Downloads, History, Shows, and Keyboard Shortcuts pages.
  - The PostHog player icons were captured again after their fixes, but the PostHog checkmark was not.
  - Windows and Linux are unverified, including the drawn window controls these styles use there and whether those platforms' text systems pick the bundled static weights.

### Picture in picture stayed open after Back to Flick on 2026-11-29

Reported on the MacBook Pro: after Back to Flick in the picture-in-picture window, the main window played the video, but the small window stayed open and kept drawing frames. That window's Back to Flick button and Escape run inside GPUI's update of that same window, so `close_pip`'s `handle.update(...remove_window())` failed silently. GPUI takes a window out of its map while updating it. Flick had already cleared `pip`. The window is now removed in an `App::defer` callback, after the event is handled.

Tested on branch `t3/fix-pip-stays-open` from `ebd325f`, on the Mac mini, whose screen was locked.

- Reproduction:
  - Setup: a temporary, uncommitted hook in the `runtime-shaders` debug build opened the picture-in-picture window without a video, since there is no libmpv here.
  - Action: the hook ran Back to Flick's handler inside that window's update, as a click does. On-screen windows for the process were counted with `CGWindowListCopyWindowInfo`.
  - Old code: two windows before, and still two after; the 480×270 window at layer 101 stayed open while `pip` was `None`.
  - Fix: two windows before, and one after.
- After the hook was removed:
  - `cargo fmt --all -- --check` passed.
  - `cargo clippy --locked --no-default-features --all-targets -- -D warnings` and `cargo clippy --locked --features runtime-shaders --all-targets -- -D warnings` passed.
  - The `--no-default-features` and `runtime-shaders` test runs passed: 141 library unit tests (1 ignored), 329 desktop unit tests (17 ignored), 18 HLS, 7 pairing, 23 server, 7 transfer-route, and 9 transfer tests. No test covers this window; GPUI's test support is not enabled in this crate.
- Not done: nobody clicked the real window, and nothing played. The MacBook Pro was in use, so the fix was not installed there.

### Search menu, delete dialog, and Downloads rows on 2026-11-28

Tested branch `t3/fix-delete-search-download-ux`, rebased onto `2e266b2` after the IINA parity work merged. It fixes four reported problems:

- "Remove and Delete Files…" now opens a centered dialog (deferred above menus) instead of expanding inside the row.
- Downloads rows keep Play and Pause, and move Export, Remove, and Delete into a More menu.
- Search results open in a menu under the field, so Home is never filtered or replaced.
- The search field ignores an empty platform insert or mark that names no range while nothing is being composed. This is the suspected cause of double- and triple-click clearing the field.

Three council reviewers (Claude Opus 5.5, Gemini 4 Neon, Grok 4.7) reviewed it read-only for three rounds. They scored 6, 6, 6, then 8, 8, 7, then 9, 9, 9, and the third round found nothing that must be fixed. Two small items from the third round were applied after it and were not re-reviewed: a failed remote open from the search menu off Home now always reaches the page banner, and a More menu whose row has gone no longer takes an Escape. Same Mac mini as the entries below. Its screen was locked, so the app could not be driven. The checks below ran on the rebased tree unless noted.

- `cargo fmt --all -- --check`, `cargo clippy --locked --no-default-features --all-targets -- -D warnings`, `cargo clippy --locked --features runtime-shaders --all-targets -- -D warnings`: passed.
- `cargo test --locked --no-default-features --all-targets` and `cargo test --locked --features runtime-shaders --all-targets`: 141 library unit tests (1 ignored), 329 desktop unit tests (17 ignored), 18 HLS, 7 pairing, 23 server, 7 transfer-route, and 9 transfer tests, all passed. The desktop run is the `runtime-shaders` typecheck and unit-test configuration, not a shipping build. New tests cover the empty-edit guard and the search menu's arrow keys.
- Desktop build: `cargo build --features runtime-shaders --bin flick` launched with a temporary `FLICK_SETTINGS_PATH` and `FLICK_DATA_DIR`. The first screen rendered, with no panic in the log.
- Rendered states, before the rebase (on `12b5cb7`): a temporary, uncommitted hook in `ui.rs` set state from a command file and forced a frame while the screen was locked. The final tree was then restored and rebuilt. The library held six generated clips, and one was shared with `FLICK_LOCAL_TRANSFERS=1`, so it used only localhost with no trackers or DHT. Screenshots show these states rendering as intended:
  - the search menu on Home, with Home unfiltered;
  - the search menu on All Videos, with only the Online section;
  - a magnet link's Download row;
  - a Downloads row with Play, Pause, and More;
  - the More menu;
  - the Delete Files dialog;
  - the Move to Trash dialog.

  The hook set this state directly, so the screenshots do not cover input handling. Without libmpv, the libmpv error banner was dismissed and the posters are placeholders.
- Not done:
  - Nothing was clicked or typed in the app. The double-click fix, Escape in the search field, and the arrow keys in the menus have not been used interactively.
  - To confirm the double-click cause on a Mac, run with `RUST_LOG=flick=debug`, then double- and triple-click a word in the search field. The `Text input: platform insert` and `platform mark` lines show what macOS sent. That log includes the typed search text.
  - No playback. Windows and Linux are unverified.

### IINA parity review fixes on 2026-11-28

A code review of the merged IINA parity work (`0ded892`) found ten problems, fixed on `t3/iina-parity-review-fixes`. Same machine and the same temporary IINA 1.5.1 libmpv as the entry below.

- Reproduced, then fixed: the subtitle **Shadow** switch drew a transparent shadow. The new `playback::tests::real_subtitle_shadow_is_visible` holds one subtitled frame and compares screenshots with the shadow off and on: 0 pixels changed with the old `sub-back-color` of `#00000000`, and 5,731 with `#99000000`.
- Reproduced, then fixed: `flick --help` (and `--smoke-test` and `--benchmark`) moved a running Flick's `flick.log` to `flick.previous.log` and emptied it. With the merged `main.rs`, a temporary `FLICK_DATA_DIR` holding a `flick.log` was left with an empty `flick.log` and a `flick.previous.log`; with the fix, the file was untouched and no previous log was made.
- Reproduced, then fixed: a key a user chose before this work, such as Mute on `s`, was unset when a new shortcut took that key as its default. `shortcuts::tests::keys_chosen_before_a_shortcut_existed_stay_the_users` fails on the merged rule and passes now: shortcuts added in this work take their defaults after the user's own keys.
- Fixed with unit tests: extra mpv options keep semicolons inside double quotes and brackets; a hand-edited maximum volume rounds to an offered value; the dropped-frames row reads "at output" and "in decoding".
- Fixed, checked by the typecheck only: floating is not retried after it fails, and Float on top while playing is not offered on Linux; a streamed link cancels opens still in progress; extra mpv options go to libmpv only when their field changes; scroll seeking follows Exact seeking.
- `cargo fmt --all -- --check` and both `cargo clippy` configurations passed. `cargo test --locked --no-default-features --all-targets` and `--features runtime-shaders --all-targets` passed: 141 library and 327 desktop unit tests (17 ignored), and the integration tests as below. All 12 real libmpv tests passed. The Linux and Windows harness lints passed again.

### IINA parity player features on 2026-11-28

Tested the `t3/iina-feature-parity` branch, based on `12b5cb7`: plan items 38–43, described in [IINA parity](IINA_PARITY.md). Same Mac mini as the entries below: Apple Silicon, macOS 27.2, Command Line Tools only (no Xcode), no installed mpv. For playback, the libmpv bundled in IINA 1.5.1 (`IINA.v1.5.1.dmg`, SHA-256 `f414507e…598cd`, signature verified as Developer ID Application: Hechen Li) was copied to a temporary folder and used through `FLICK_MPV_LIBRARY` and `DYLD_LIBRARY_PATH`, without installing anything. The test clip came from `scripts/make-test-video.sh --with-subtitles`, and a rotated copy from `ffmpeg -display_rotation:v:0 90 -i clip.mp4 -c copy rotated.mp4`.

- `cargo fmt --all -- --check`, `cargo clippy --locked --no-default-features --all-targets -- -D warnings`, and `cargo clippy --locked --features runtime-shaders --all-targets -- -D warnings`: passed.
- `cargo test --locked --no-default-features --all-targets`: 141 library unit tests (1 ignored), 18 HLS, 7 pairing, 23 server, 7 transfer-route, and 9 transfer tests, all passed. In one of two runs, `fetch::http::tests::checksum_free_legacy_or_invalid_validator_parts_restart_without_a_range` failed once; it passed six times alone and in the other full runs, and this branch does not change `src/fetch`.
- `cargo test --locked --features runtime-shaders --all-targets`: 326 desktop unit tests (16 ignored) and the same library and integration tests, all passed. New tests cover the picture filter chains with crop and file rotation, the player preferences and equalizer chain, mpv option parsing, the queue (order, repeat, Play Next, moving, shuffle, natural name order), screenshot names and PNG completeness, typed times and scroll accumulation, media information rows and audio devices, keymaps, `flick://` links, window sizes, Now Playing updates, and the subtitle style properties. This is the `runtime-shaders` typecheck and unit-test configuration, not a shipping build.
- Real libmpv, all 11 `playback::tests::real_*` tests with IINA's libmpv: passed, including the new `real_picture_adjustments_repeat_and_screenshot` (every filter chain and crop accepted; a quarter turn writes a 720×1280 screenshot of the 1280×720 clip; subtitle delay and repeat set), `real_rotated_files_render_upright`, and `real_live_text_reads_the_frame` (Vision read `00:00:02.900` and the auto-loaded subtitle line).
- Crash reproduced and fixed: before the change, rendering the rotated clip aborted the test process with `Assertion failed: (x1 <= img->w && y1 <= img->h), function mp_image_crop` (SIGABRT). With `video-rotate=no`, mpv still reports `demux-rotation` 270, and the same render succeeds.
- macOS integrations, executed in process: an IOKit `PreventUserIdleDisplaySleep` assertion appears in `pmset -g assertions` and goes on release; MediaPlayer's `MPNowPlayingInfoCenter` holds the four Now Playing values Flick sets and the playing, paused, and stopped states.
- The running app: a debug `runtime-shaders` build in a temporary ad hoc `.app` bundle, with temporary settings and data folders and null audio, opened `clip.mp4` from the command line. While it played, `pmset -g assertions` listed `PreventUserIdleDisplaySleep named: "Flick is playing a video"` for Flick's process, and the assertion was gone after the last video ended. With Float on top while playing set, the window sat at window level 3. libmpv's log showed `clip.srt` loaded as an external subtitle on its own. When the clip ended, the queue opened `rotated.mp4`, the next video in the folder, which played without the abort, with libmpv's log showing Flick's `transpose` turning 1280×720 into 720×1280. `flick.log`, `flick.previous.log`, and `mpv.log` were written under `FLICK_DATA_DIR/logs`.
- Cross-target lint of `src/awake.rs`, `src/now_playing.rs`, and `src/window_ext.rs` in harness crates with a stand-in for GPUI's `Window`: `cargo +1.99.0 clippy --offline --target <target> --tests -- -D warnings` passed for `x86_64-pc-windows-msvc` (with `windows` 0.61.3 and the `Media` and `Win32_System_WinRT` features) and `x86_64-unknown-linux-gnu` (with `zbus` 5.19). The Windows media controls, topmost window, and execution state, and the Linux MPRIS service and screensaver inhibitor, compile; none of them ran.
- Not done: the app's window could not be driven or seen past its first screen. GPUI does not repaint a window of an app that was never activated, macOS kept another app frontmost, and synthetic clicks from a new helper were not delivered. So the new panels, buttons, menus, and settings rows, scrolling, the command center rows, and the controls layouts were not seen on screen; media keys were not pressed; and streaming a web link, Spatial Audio, and output switching were not tried. GitHub Actions is still locked on the account, so Windows and Linux were not built.

### Loopback speed measurements on 2026-11-26

Tested commit `12b5cb7` on the Mac mini: Apple M6, 12 cores, 24 GB, macOS 27.2, Command Line Tools only, no libmpv, FFmpeg 7.0 in `~/.local/bin` with `h264_videotoolbox`. Everything ran on 127.0.0.1, so these numbers measure Flick's server and torrent engine, not a network. Other work was running on the machine (one-minute load about 1.3 before and 6.5 after). No video was played, and no desktop app was built or launched.

Builds: `cargo build --locked --release --no-default-features --bin flick-serve` passed (49 s), then `--bin flick-transfer` passed (10 s). These are the backend binaries, not the desktop app.

Fixtures, generated locally and deleted afterwards: 90-second `testsrc2` clips with a 440 Hz AAC tone, H.264 by `h264_videotoolbox`, `+faststart`. The 1920×1080 clip is 12 Mbit/s (136,740,956 bytes) and the 3840×2160 clip is 45 Mbit/s (508,794,207 bytes).

Server: `flick-serve --folder <fixtures> --bind 127.0.0.1:47199 --state-dir <temp> --ffmpeg ~/.local/bin/ffmpeg --no-wake-info`, separate from the launchd agent on the Tailscale address, which kept running. The server log had no warnings or errors.

| Measurement, `curl` with the token | Result |
| --- | --- |
| `GET /v1/library`, 20 requests | 0.40–0.54 ms for 18; 0.81 and 2.13 ms for the other two |
| 4K original, first 1 MiB by range, 20 requests | all 206; time to first byte 0.29–0.48 ms, total 0.54–1.40 ms; one outlier at 52 ms |
| 4K original, last 1 MiB by range, 20 requests | all 206; total 0.56–0.73 ms |
| 4K original, whole 509 MB file, 3 requests | 0.17, 0.27, 0.18 s (1.9–3.0 GB/s) |

HLS cold start: before every run a fresh server was started with an empty transcode folder. Each run requested the playlist, `init.mp4`, and `0.m4s` in turn, then `15.m4s` (60 s in, which restarts FFmpeg there). Three runs per video and tier:

| Source | Tier | Playlist + init + segment 0 | Seek to segment 15 |
| --- | --- | --- | --- |
| 1080p | 1080p High | 0.73 s each run | 0.71 s |
| 1080p | 1080p | 0.64–0.74 s | 0.70–0.71 s |
| 1080p | 720p | 0.44–0.55 s | 0.40–0.41 s |
| 1080p | 480p | 0.34–0.47 s | 0.31–0.40 s |
| 4K | 1080p High | 0.74–0.85 s | 0.71–0.75 s |
| 4K | 1080p | 0.74–0.77 s | 0.70–0.81 s |
| 4K | 720p | 0.74–0.75 s | 0.61–0.71 s |
| 4K | 480p | 0.53–0.67 s | 0.50–0.61 s |

Almost all of each cold start is waiting on `init.mp4`, which arrives with FFmpeg's first output (0.30–0.80 s). The playlist answered in under 0.5 ms in 22 of 24 runs, and in 9 and 25 ms in the other two. Segment 0 was then already finished, and served in 0.5–7.5 ms. The times fall in steps of about 0.1 s, which matches how often a run checks its folder for finished segments.

Torrent transfer: `flick-transfer --listen 127.0.0.1:47231 share` seeded the 4K clip, without `--public`, so no trackers, DHT, or UPnP. Three fresh sessions ran `flick-transfer download <torrent> --peer 127.0.0.1:47231`, each with new state and download folders. From process start to all pieces verified: 2.25, 2.16, and 1.84 s for 508,794,207 bytes (226, 236, and 277 MB/s). Each downloaded file was byte-identical to the source by `cmp`.

Not measured: anything over Tailscale or Wi-Fi (the 2026-11-10 MacBook entry below has those), first frame in the desktop app, CPU or memory while playing, and public swarms.

### Remote library polish: review fixes and final checks on 2026-11-11

Tested commit `eeb7237`, after the entry below. Two review passes ran on the polish: an independent Claude review (one medium-high finding: a tailnet peer could answer a pairing code with a pairing string for a different host and overwrite an already paired server's token; one medium: two kept copies with the same file name shared one part file, reproduced; and eight smaller items) and a four-round GPT Sol loop (a blocker: the asleep-machine queue was unreachable because offline machines could not be chosen and torrents needed a remote resolve first; three shoulds: the Continue Watching merge ignored server progress newer by up to a minute, a transfer that finished between polls never notified, and the server timestamp used as a merge guard is not monotonic; two nits). Every finding was fixed with a test, and Sol's final verdict was approve. The in-flight fixes also replaced macOS's placeholder MAC with the real Ethernet and Wi-Fi addresses from `networksetup`, capped the hardware lists, bounded the pairing rate limiter's memory, and added a per-video revision to progress saves so a server clock far ahead cannot keep re-applying one stale position.

- `cargo fmt --all -- --check`, `cargo clippy --locked --no-default-features --all-targets -- -D warnings`, `cargo clippy --locked --features runtime-shaders --all-targets -- -D warnings`: passed.
- `cargo test --locked --no-default-features --all-targets` and `cargo test --locked --features runtime-shaders --all-targets`: 141 library unit tests (1 ignored), 295 desktop unit tests (13 ignored), 18 HLS, 7 pairing, 23 server, 7 transfer-route, 9 transfer tests, all passed. The desktop run is the `runtime-shaders` typecheck and unit-test configuration, not a shipping build and not playback.
- Live, on the Mac mini's launchd server (`com.flick.serve`, reinstalled from this commit's release build): `GET /v1/hello` answers without a token; a wrong pairing code answers 403 with the attempts left, the right one 200 with the pairing string, the same code again 404, and `flick-serve pair-code` opens a new one; the listing's `hardware` now lists `c8:80:6d:56:7f:b1` (the unplugged Ethernet port) first and the Wi-Fi port second with the LAN address; a 720p HLS playlist with `?audio=0` carries the query on `init.mp4` and every segment, `?audio=7` answers 404, and segment 0 with the query answers 200; the listing's `resume` carries a `revision`.
- Not done: nothing played in libmpv; discovery, pairing by code, Keep on this Mac, Wake, auto quality, audio switching, the asleep-machine queue, and notifications were not used in the app's own screens; the MacBook was offline all day, so no second-machine session. GitHub Actions is still locked on the account, so Windows and Linux are unverified for this change set.

### Remote library polish on 2026-11-11

Tested commit `981d26a`, the merged polish work from [the remote library polish plan](REMOTE_POLISH_PLAN.md): `hello` and pairing codes, wake info, `resume` and `audio_tracks` in the listing, `?audio=` tiers, cache pruning, and `flick-serve status` and `pair-code` on the server; discovery, pairing by code, kept copies, automatic quality, notifications, Wake, the queue for a sleeping machine, and Continue Watching across machines on the desktop; the in-app server's pairing code and "Keep this Mac awake while sharing"; and the launchd agent. An independent review found problems on both sides. The fixes land after this commit: on the client, pairing-host validation, kept-copy part files, queueing on a timeout, wake address limits, automatic quality drift, and clock tolerance when merging positions; on the server, real MAC addresses on macOS, list caps, and the rate limiter's map. The server fixes were merged as `74e5117` (in `0b47629`) while this entry's checks ran; see the launchd section below. Same Mac mini as the entries below: Apple Silicon, macOS 27.2, Command Line Tools only (no Xcode), no libmpv, FFmpeg in `~/.local/bin`, Tailscale address 100.98.200.69.

#### Backend tests (passing)

- `cargo fmt --all -- --check`: passed.
- `cargo clippy --locked --no-default-features --all-targets -- -D warnings`: passed.
- `cargo test --locked --no-default-features --all-targets`: 133 library unit tests (1 ignored opt-in), 18 `tests/remote_hls.rs` (1 ignored), 7 `tests/remote_pairing.rs`, 23 `tests/remote_server.rs` (1 ignored), 7 `tests/remote_transfers.rs`, 9 `tests/transfers.rs`; the `flick-fetch`, `flick-serve`, and `flick-transfer` binaries have no unit tests. All passed. `tests/remote_pairing.rs` is new: `hello` and `pair` without a token, and the `flick-serve` code and status commands, on loopback with generated fixtures.

#### Desktop typecheck and unit tests under `runtime-shaders` (not a shipping build)

- `cargo clippy --locked --features runtime-shaders --all-targets -- -D warnings`: passed.
- `cargo test --locked --features runtime-shaders --all-targets`: 133 library, 278 desktop (13 ignored opt-ins, the native libmpv tests among them), 18 HLS, 7 pairing, 23 server, 7 remote transfer, and 9 transfer tests passed. The desktop count includes the discovery parser and pairing by code against a loopback server, a Wake-on-LAN packet to a loopback listener, kept copies with resume by range, the automatic quality state machine, the Continue Watching merge, queue replay, and notification text.

This compiles and unit-tests the desktop code with shaders compiled at run time. It is not a shipping build, and says nothing about drawing or playback.

#### The launchd server on the real Tailscale address

Against the agent `com.flick.serve` already running on this Mac mini (state folder `~/Library/Application Support/app.Flick.Flick/remote`, `100.98.200.69:47117`, serving `~/Movies/flick-test` with downloads, links, and shares allowed). It was not stopped from here. Two binaries served during these checks. The pairing sequence and the first listing ran against the binary the installing agent built before committing `981d26a`; that commit changes no file the `flick-serve` binary compiles. At 01:21:42 (+08:00) the agent was reinstalled from the main checkout at `0b47629`, which adds the server fixes (`launchctl print` then showed a new pid with `runs = 1`). The progress and HLS checks ran only against the new binary. `hello`, `status`, the pairing sequence, and the listing were repeated against it, with the same answers except `hardware`. Tokens and codes are redacted.

| Request | Answer |
| --- | --- |
| `GET /v1/hello`, no token | 200 `{"protocol":1,"server_name":"Mohtasham’s Mac Mini","pairing_open":false}` |
| `flick-serve status --state-dir <dir>` | exit 0, `{"capabilities":["downloads","stream-incomplete","links","shares"],"download_folder_name":"downloads","free_bytes":…,"incomplete_videos":0,"listen":"100.98.200.69:47117","pairing_open":false,"protocol":1,"qualities":["original","1080p-high","1080p","720p","480p"],"running":true,"server_name":"Mohtasham’s Mac Mini",…,"transfers":{…"total":0…},"videos":3}` |
| `flick-serve pair-code --state-dir <dir>` | exit 0, `{"expires_in":599,"listen":"100.98.200.69:47117","pair_code":"<code>"}`; `hello` then said `"pairing_open":true` |
| `POST /v1/pair` with a wrong code | 403 "That code is not the one shown on the server. 4 attempts left before the code is closed." |
| `POST /v1/pair` with the right code | 200 `{"pairing":"flick-remote://100.98.200.69:47117/#<token>"}`; the token matched `<dir>/token` |
| The same again | 404 "No pairing code is open on that Flick. Open one from its Settings → Remote Libraries or run `flick-serve --pair-code`."; `hello` said `"pairing_open":false` |
| `GET /v1/library` with the token: `hardware` | before the reinstall `{"mac":["02:00:00:00:00:00"],"lan_ips":["192.168.0.47"]}`, macOS's placeholder and no use for Wake; after it, two addresses beginning `c8:80:6d`, the Ethernet (`en0`) and then the Wi-Fi (`en1`) hardware addresses from `networksetup -listallhardwareports`, and `lan_ips` `["192.168.0.47"]` |
| `GET /v1/library`: `audio_tracks` | `Flick Test 1080p.mp4` and `Flick Test 4K.mp4` `[{"track":0,"language":null,"title":null,"channels":1}]`; `Sintel.mp4` `[{"track":0,"language":"eng","title":null,"channels":6}]` |
| `GET /v1/library`: `resume` | `null` for all three; `GET /v1/progress/{id}` for the 1080p clip answered 404 "No progress saved for this video". After `PUT /v1/progress/{id}` `{"position":30.0,"duration":90.0,"finished":false,"updated":0}` (200, `updated` set to now), that video's `resume` was `{"position":30.0,"duration":90.0,"finished":false,"updated":1794331306}` and the others stayed `null` |
| `GET /v1/hls/{1080p clip}/720p/index.m3u8?audio=0` | 200 `application/vnd.apple.mpegurl`; `#EXT-X-MAP:URI="init.mp4?audio=0"`, then `0.m4s?audio=0` to `22.m4s?audio=0` (23 segments, 4 s each, the last 2 s), `#EXT-X-ENDLIST`. Without `?audio` the same playlist names `init.mp4` and `0.m4s` with no query |
| `init.mp4?audio=0`, `0.m4s?audio=0` | 200, 1,332 bytes in 0.41 s and 1,112,157 bytes in 0.01 s |
| `index.m3u8?audio=7`, `?audio=x` | 404 "This video has no audio track with this index. Refresh the library."; 400 "The audio track must be a number from the listing's audio_tracks." |
| `GET /v1/library` without the token | 401 |

The server's log recorded opening and matching each code without the code, and never contained the token or either code. The 30-second position written to the 1080p test clip was left on the server, so paired Flicks show it in Continue Watching. The orchestrator ran the same pairing sequence earlier today against a manually started `flick-serve`, with the same results. The launchd install itself, with restarts after `kickstart`, SIGTERM, and `kill -9` and an uninstall and reinstall, was verified by the installing agent as recorded in [Checked on the Mac mini on 2026-11-11](REMOTE.md#checked-on-the-mac-mini-on-2026-11-11); it was not repeated here.

#### Not performed

- Nothing was played in libmpv; this Mac has no libmpv, and no desktop app was built into a bundle or launched.
- None of the new screens was used: discovery in onboarding and Add Server, pairing by code, Show Pairing Code in Settings, Keep on this Mac and its Downloads rows, Wake, the automatic quality switch and its message, the player's audio menu for a transcode, queued rows, notifications, and Continue Watching across machines. Their unit tests are the only evidence.
- No session ran from a second machine; the MacBook was offline today. No Wake-on-LAN packet was sent to a sleeping machine.
- The client and server review fixes are not covered by this entry; they land after `981d26a`, apart from the server binary noted above.

### Remote downloads review fixes and the Settings rename on 2026-11-10

Tested commit `5a98467`. An independent review of the "download to another machine" change set found one critical problem and fixed it with the rest: a paired Flick could delete the owner's original files through a share (both servers now answer 403 for Remove and Delete Files on a share, and on any transfer that no paired Flick started whose files are not under the server's download folder; the client hides the action for shares). Also fixed: the in-app listing froze and kept advertising capabilities after the owner turned downloads off (capabilities are now live, published empty while off); the deletion list differed between the client, the route, and the two backends (one shared rule, `will_delete` per file, echoed exactly); cancelling a resolve never reached the server (the client aborts the request and the server answers 204 on `DELETE /v1/transfers/resolve`); unfinished-file streams were unlimited (8 at once, then 503 with `Retry-After`); every 409 on a delete read as a changed list (only a real mismatch carries one); the in-app server advertised `shares` without roots and never re-checked `links`; fetch errors carried server paths; paired Flicks could fill the owner's command queue (own cap of 8); the two backends disagreed on status codes, limits, and helpers (aligned on the shared ones); and the long-standing intermittent `services` shutdown test (the worker no longer publishes after shutdown began; 25 of 25 isolated runs passed). The Appearance page was renamed Settings, with Appearance as its first group, at the owner's request.

- `cargo fmt --all -- --check`, `cargo clippy --locked --no-default-features --all-targets -- -D warnings`, `cargo clippy --locked --features runtime-shaders --all-targets -- -D warnings`: passed.
- `cargo test --locked --features runtime-shaders --all-targets`: 122 library unit tests (1 ignored), 217 desktop unit tests (12 ignored), 17 HLS, 18 server, 7 transfer-route, 9 transfer tests, all passed. The fix agents also ran the remote test files five times each and a full suite with logging `ffmpeg`, `ffprobe`, and `yt-dlp` shims first on `PATH`, which recorded no calls.
- Interactive use from the MacBook of the Save to picker, Downloads by machine, Watch Now before completion, and the Settings page after the rename has not been performed at this commit; the public download started from the MacBook and run on the Mac mini is recorded below.


| Platform | Native compilation and tests | Desktop playback | Native GPU video path |
| --- | --- | --- | --- |
| Linux | Native debug build, formatting, strict Clippy, 244 ordinary tests and expanded native backend tests pass on 2026-10-25 | Xvfb/Openbox session exercised for the review backlog and in all three interface styles; null audio | Deferred; hardware decoding unverified without a GPU |
| Windows | Historical PR #5 snapshot at `8bec302`: core/transfers pass, desktop compiles/lints but five tests fail. Final application `e16c4e7`: native CI compilation, strict lint and tests pass; [record](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/ci-e16c4e7.json) | Final PR interactive playback unverified | Deferred |
| macOS | Historical PR #5 snapshot at `8bec302`: core/transfers pass, desktop has nine test failures. Final application `e16c4e7`: native CI compilation, strict lint, tests and packaging pass; [record](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/ci-e16c4e7.json) | Earlier pre-PR native sessions observed playback/CoreAudio; final PR interactive playback unverified | Deferred |

The earlier macOS build/playback entries later in this log describe pre-PR revisions and remain historical evidence. They do not validate the final performance/deletion changes. Linux counts likewise name their tested revision below. Native CI unit/build results are recorded separately from actual interactive playback.

The presentation adapter transfers decoded BGRA frames through CPU memory into GPUI images. It sizes frames to physical video bounds without a fixed resolution, axis, or pixel-budget cap. Checked native dimensions and allocation failures produce explicit errors. GPU rendering of those images does not establish hardware video decoding or zero-copy presentation. Treat this as a functional prototype. Hardware decoding, efficient GPU surface sharing, HDR correctness, battery use, and claims of being faster than VLC remain unverified.

### Appearance page renamed to Settings on 2026-11-10

The sidebar page that held style, Transfers, Remote Libraries, the downloads switch, and "Set up Flick again" is now **Settings**, with **Appearance** (style, color scheme, accent color) as its first group. `Page::Appearance` became `Page::Settings`; the command center entry, the ⌘, / Ctrl+, shortcut row, the `--help` text, onboarding text, subtitle messages, and the docs now say Settings. The key binding is unchanged. The server's 403 wording in `src/remote/transfers.rs` still says "Appearance → Remote Libraries" at this commit and is renamed separately. Same Mac mini as the entries below: no Xcode, no libmpv.

- `cargo fmt --all -- --check`: passed.
- `cargo clippy --locked --features runtime-shaders --all-targets -- -D warnings`: passed.
- `cargo test --locked --features runtime-shaders --all-targets`: 118 library unit tests (1 ignored), 215 desktop unit tests (12 ignored, the native libmpv tests among them), 17 `tests/remote_hls.rs` (1 ignored), 18 `tests/remote_server.rs` (1 ignored), 6 `tests/remote_transfers.rs`, 9 `tests/transfers.rs`. All passed.
- `cargo clippy --locked --no-default-features --all-targets -- -D warnings`: passed.
- Not done: no desktop app was built into a bundle or launched, and nothing was played; this machine has no libmpv. The renamed page, sidebar item, and command center entry have not been seen on screen.

### Download to another machine and onboarding on 2026-11-10

#### Public download started from the MacBook, run on the Mac mini (added by the orchestrator)

With `flick-serve --folder ~/Movies/flick-test --allow-downloads --download-dir ~/Movies/flick-test/downloads --share-root ~/Movies/flick-test --links` on the Mac mini's Tailscale address (public discovery on, as is the default without `--local-transfers`), `curl` from the MacBook Pro with the token: the listing advertised `downloads`, `stream-incomplete`, `links`, `shares` and the free space; `POST /v1/transfers/resolve` with the Sintel magnet (`08ada5a7…`, the Blender open movie used in earlier records) answered in 1 s with its eight files; `POST /v1/transfers` answered 201; the 129 MB download completed on the Mac mini within about 70 s and `GET /v1/transfers` then showed `seeding` at 100%; the listing gained `Sintel.mp4` as a complete video with its own id. A range read of the file while unfinished was not possible because it completed before the first read; the loopback test above covers that path. The desktop app on the MacBook was then relaunched with empty settings into onboarding for a hands-on session, whose outcome is recorded separately when it is done.

Tested commit `d8cc148`, the merged `remote-downloads` branch: the server's command routes and the headless backend, the in-app backend over `Services`, Save to and Downloads by machine, Seed from, and the four onboarding screens. Same Mac mini as the entries below: Apple Silicon, Command Line Tools only (no Xcode, no Metal compiler), no libmpv, FFmpeg in `~/.local/bin`, Tailscale address 100.98.200.69. The design is in [the remote downloads plan](REMOTE_DOWNLOADS_PLAN.md).

#### Backend tests (passing)

- `cargo fmt --all -- --check`: passed.
- `cargo clippy --locked --no-default-features --all-targets -- -D warnings`: passed.
- `cargo test --locked --no-default-features --all-targets`: 118 library unit tests (1 ignored opt-in), 17 `tests/remote_hls.rs` (1 ignored), 18 `tests/remote_server.rs` (1 ignored), 6 `tests/remote_transfers.rs`, 9 `tests/transfers.rs`; the three binaries have no unit tests. All passed.
- `tests/remote_transfers.rs` runs on 127.0.0.1 with generated files, a seed `TransferSession`, and that seed as an explicit peer; no trackers, no DHT. It covers: every route answering 403 without a backend or without its capability; resolve, start, progress, pause, resume, completion, and removal with a wrong and then a right file list; `--library` mode listing completed downloads from `remote-downloads.json`; browse and share staying inside the allowed roots; an unfinished download serving verified ranges, answering 504 for a range the stopped seed cannot supply, and releasing the stream when the client goes away; and `flick-serve` as a separate process with its download flags, a generated yt-dlp stand-in for link downloads, and shares.

#### Desktop typecheck and unit tests under `runtime-shaders` (not a shipping build)

- `cargo clippy --locked --features runtime-shaders --all-targets -- -D warnings`: passed.
- `cargo test --locked --features runtime-shaders --all-targets`: 118 library, 209 desktop (12 ignored opt-ins), 17 HLS, 18 server, 6 remote transfer, and 9 transfer tests passed. The desktop count includes the Save to destinations and choice, the remote Downloads rows, polling and the listing refresh after a remote download completes (against a loopback server), the in-app backend's capabilities and gate, and the onboarding step rules (Next, Skip, Back, the summary, and when a launch starts in setup).

This compiles and unit-tests the desktop code with shaders compiled at run time. It is not a shipping build, and says nothing about drawing or playback.

#### Headless `flick-serve` on the real Tailscale address

`cargo build --locked --release --no-default-features --bin flick-serve` (53 s). In a temporary folder: a 4,900,410-byte clip from `scripts/make-test-video.sh` in `share/Films`, seeded by `flick-transfer share` on `127.0.0.1:45931`. Then:

```sh
flick-serve --bind 100.98.200.69:47118 --state-dir <tmp>/state --name e2e --folder <tmp>/media \
  --allow-downloads --download-dir <tmp>/downloads --share-root <tmp>/share \
  --local-transfers --peer 127.0.0.1:45931 --download-limit 1024
```

`--peer` is hidden from `--help`; it exists for tests with `--local-transfers`. Port 47118 was used because another `flick-serve` already listened on 47117 and was left alone. The `curl` transcript, with the token redacted:

| Request | Answer |
| --- | --- |
| `GET /v1/library` | 200; `capabilities` `downloads`, `stream-incomplete`, `shares` (no `links`: `--links` not given); `storage` `free_bytes` 166965473280, `download_folder_name` `downloads`; 0 videos |
| `POST /v1/transfers/resolve` with `base64:` and the `.torrent` | 200; infohash `095bdae2…`, one file `clip.mp4`, 4900410 bytes |
| `POST /v1/transfers/resolve` with `/etc/passwd` | 400 "Paste a magnet link, an infohash, an https:// link to a .torrent file, or the file itself" |
| `POST /v1/transfers` `{files: [0]}` | 201 `{"id": "095bdae2…"}` |
| The same again | 409 "This torrent is already on this server. See it in Downloads." |
| `GET /v1/transfers`, once a second | 0, 2097152, 2803258, 2803258, then `seeding` 4900410 of 4900410 after 4 s |
| `GET /v1/library` at 2 MiB | the clip with `complete: false`, `progress: 0.428` |
| `GET /v1/media/{id}`, `Range: bytes=0-65535`, while downloading | 206, 65536 bytes, identical to the source |
| `GET /v1/library` after completion | the clip, `video/mp4`, `complete: true`, `progress: 1` |
| `GET /v1/media/{id}`, `Range: bytes=0-99` | 206, `Content-Range: bytes 0-99/4900410`, 100 bytes identical to the source |
| `DELETE /v1/transfers/{id}` `{delete_files: true, confirm: ["wrong.mp4"]}` | 409 with `"files": ["clip.mp4"]` and "The files to delete have changed. Check the list and confirm again."; the downloaded file was byte-identical afterward |
| The same with `confirm: ["clip.mp4"]` | 204; the file was gone; `GET /v1/transfers` answered `[]` |
| `GET /v1/browse?dir=` | 200, one entry `share` (a folder) |
| `GET /v1/browse?dir=share/Films` | 200, `clip.mp4`, 4900410 bytes |
| `GET /v1/browse?dir=../`, `dir=share/../../etc` | 404 "No such folder on this server." |
| `POST /v1/shares` `{dir: "share/Films"}` | 201 with an infohash and its magnet |
| `POST /v1/shares` `{dir: "../tmp"}` | 404 "No such folder on this server." |
| `GET /v1/fetches` | 403, link downloads not allowed |
| Each of the routes above, and the media route, without the token | 401 |

Restarted with the same state folder and without `--allow-downloads`: the listing had empty `capabilities` and no `storage`; `GET /v1/transfers`, resolve, `pause-all`, `DELETE /v1/transfers/{id}`, browse, shares, and fetches each answered 403 naming what is not allowed; without the token, 401. `--share-root` without `--allow-downloads` is refused at startup. The server's log had no warnings or errors and never contained the token. Both processes were stopped, nothing was left listening on 47118 or 45931, and the temporary folder was deleted. The table is from the third of three identical runs: the first ran without `--download-limit` and finished before the first poll, and in the first two the script's own byte comparison used macOS `cmp -n`, which reports EOF when the first file is shorter; the comparison was redone with `head -c`.

One wording problem showed here: a headless server's 403 says "Its owner can allow it in Appearance → Remote Libraries", which is the desktop setting; `flick-serve` needs `--allow-downloads`, `--links`, or `--share-root`.

#### The in-app server on the real Tailscale address

Run by the orchestrator earlier the same day at commit `eb094a2`. The desktop app was launched under `runtime-shaders` with "Share my library on Tailscale" and `allow_downloads` saved on. Over `http://100.98.200.69:47117` with the token: the listing advertised `downloads`, `shares`, `stream-incomplete`, and `links`, with `free_bytes`; `GET /v1/transfers` and `GET /v1/fetches` answered `[]`; `browse?dir=` listed the root and `dir=share/Films` its file; `dir=../` answered 404 "No such folder on this server."; a resolve with an input that is not a torrent answered 400; a request without the token answered 401. No download was started through the in-app server.

#### Interactive use from a second machine: not performed

Nothing in this entry was done from a second machine or through the desktop interface. Not yet observed: the Save to picker in the torrent, link, and Share sheets and in the command center; a download started from the MacBook running on the Mac mini; the Mac mini's section in Downloads with live rows, Pause, Resume, Remove · Keep Files, and Remove and Delete Files…; the offline status line; Watch Now on an unfinished remote download, including a seek into missing pieces showing Buffering; a completed download appearing in the server's library section; Seed from; a link download on the server; and the four onboarding screens and Set Up Again….

It takes: the Mac mini running `flick-serve --allow-downloads` (or the desktop app with both switches on) on its Tailscale address; Flick built on the MacBook with libmpv, as in the [first remote session](#remote-playback-from-the-macbook-pro-on-2026-11-10); a legal torrent with live seeders; yt-dlp on the Mac mini for links; a fresh `FLICK_SETTINGS_PATH` for onboarding; and a person at the MacBook. That session is the acceptance test of the plan.

### Pull request #7 merged without CI on 2026-11-10

GitHub Actions did not run for the `remote-library` branch: every job of the "Native builds" workflow failed in under five seconds with the annotation "The job was not started because your account is locked due to a billing issue." No Windows or Linux build, lint, or test ran for this change set anywhere. The macOS evidence is the local runs recorded in the entries below, under the dev-only `runtime-shaders` feature rather than the shipping configuration. The pull request was merged on the owner's instruction with that gap known; re-run the workflow on `main` once the account is unlocked and record the result here.

### Remote playback from the MacBook Pro on 2026-11-10

The first check from a second machine, at commit `3fe67b6`. Server: Mohtasham's Mac Mini on Wi-Fi (`en1`, 192.168.0.47; its Ethernet port `en0` was inactive), Tailscale 1.104.5, `flick-serve --folder ~/Movies/flick-test` with FFmpeg 7.0 and `h264_videotoolbox`, serving two generated clips: a 3840×2160 H.264 clip at 49 Mbit/s and a 1920×1080 clip at 12 Mbit/s, 90 s each, plus an SRT sidecar. Client: Mohtasham's MacBook Pro, macOS 27.0, Apple Silicon, Command Line Tools only (no Metal compiler), on the same Wi-Fi (192.168.0.49). `tailscale ping` from the MacBook: direct, 6 ms. Homebrew mpv 0.40 with libmpv and FFmpeg was installed on the MacBook for this check; Flick was built there with `cargo build --locked --release --features runtime-shaders --bin flick` (2 min 2 s), the dev-only shader configuration, not a shipping bundle.

#### Transport (curl on the MacBook)

| Measurement | Result |
| --- | --- |
| 553 MB 4K original over Tailscale | 112.3 s, 4.93 MB/s (39 Mbit/s) |
| Same file over plain LAN HTTP, no Tailscale (control) | 93.1 s, 5.94 MB/s (47 Mbit/s) |
| 137 MB 1080p original over Tailscale | 30.4 s, 4.50 MB/s (36 Mbit/s) |
| Range request for the last 1 MiB | 206 in 0.30 s |
| 720p HLS playlist, init, segment 0, segment 1 (cold start) | 200; init 0.53 s, segment 0 0.13 s, segment 1 0.30 s |
| 720p HLS segment 20 (a seek to 80 s; FFmpeg restarts there) | 200 in 0.66 s |

The Wi-Fi hop is the limit, not Tailscale: the tunnel costs about a fifth of a link that is already below the 4K clip's bit rate. Without the token every route answered 401.

#### Stock mpv on the MacBook, headless (`--vo=null --ao=null`, Flick's cache settings)

| Run | Wall time |
| --- | --- |
| 1080p Original, first 20 s | 24.7 s on the first attempt, 20.6 s on the second |
| 1080p Original, seek to 60 s then play 10 s | 10.6 s |
| 1080p Original, from 75 s to the natural end (15 s) | 15.5 s |
| 4K Original, first 20 s | 28.4 s (bandwidth-bound; 20 s of video is 125 MB) |
| 4K through the 1080p High tier, first 20 s | 21.6 s |
| 4K through the 720p tier, seek to 60 s then play 10 s | 12.0 s |
| 4K through the 480p tier, all 90 s | 91.2 s |
| Control: the 1080p file from a plain Python HTTP server, first 20 s | 20.4 s |

Runs cut off with `--end` print two FFmpeg "Invalid NAL unit size / missing picture" lines; the control run from the plain server prints the same, so they come from mpv stopping mid-packet and not from the Flick server. Runs that play to the end or seek print nothing. After the runs the server's transcode folder was empty and its log had no warnings.

#### Flick on the MacBook

Flick was launched on the MacBook over SSH with `FLICK_SETTINGS_PATH` pointing at a settings file containing the Mac mini pairing, `FLICK_DATA_DIR` at a temporary folder, and `FLICK_MPV_LIBRARY=/opt/homebrew/lib/libmpv.2.dylib`. It came up as the foreground app with an empty log. Interactive playback inside Flick (clicking a remote card, seeking, switching tiers, subtitles) needs a person at the MacBook; its result is recorded separately below when it is done. `screencapture` over SSH is refused on this macOS, so no capture was taken from the MacBook.

### Remote library review fixes on 2026-11-10

Tested commit `3905fac`. An independent review of the whole remote-library change set (auth and exposure, id and path handling, byte ranges, the HLS job manager, the desktop client, protocol drift, and test isolation) found one high-severity problem and ten smaller ones; all were fixed except the subtitle cache having no pruning. The review confirmed, with `curl` against a running `flick-serve`, that every route including HLS, `HEAD`, `PUT`, `DELETE`, `OPTIONS`, unknown paths, and the fallbacks answers 401 without a token; that `0.0.0.0`, `::`, LAN, public, and IPv4-mapped addresses are refused; that the token appears in no log, URL, or error; and that ids, HLS file names, and sidecar lookups accept nothing outside the expected shapes.

Fixed, each with a loopback test: two segment requests for the same video and tier at far-apart positions restarted FFmpeg thousands of times a second until the wait timed out (now a request starts at most one run and a replaced request gets 409; the test allows at most 3 runs where the reproduction reached 9,416); embedded-subtitle extraction was unbounded and uncached (now 2 at a time, cached under the state folder, stdout read through a bound); switching tiers twice within a minute hit the transcode cap (an abandoned tier of the same video now frees its slot); the `flick-serve` and in-app server tests probed the machine's FFmpeg (a logging shim first on `PATH` now records 0 calls across the full suite and 5 repeats of each remote test file); HLS answered 404 instead of 409 for a video still downloading; the constant-time token compare ignored length differences that were multiples of 256; `Pairing`, `ServerConfig`, `RemoteServer`, and `ServeStatus` printed the token through `Debug`; sidecar subtitles were read whole and could follow a symlink swapped in after listing (now at most 16 MiB, `O_NOFOLLOW`, 413 beyond); a client clock in the future pinned progress (clamped to now + 60 s); the previous file's end event could clear the bearer header during a remote-to-remote load; server error messages for 400, 415, and 422 were discarded and HLS refusals never reached the player (transcode tiers now check the playlist first and show the server's message); `settings.json`, which holds pairing tokens, was written with the default umask (now 0600 on Unix); the client worker could restart after quit.

- `cargo fmt --all -- --check`, `cargo clippy --locked --no-default-features --all-targets -- -D warnings`, `cargo clippy --locked --features runtime-shaders --all-targets -- -D warnings`: passed.
- `cargo test --locked --no-default-features --all-targets` and `cargo test --locked --features runtime-shaders --all-targets`: 112 library unit tests (1 ignored), 180 desktop unit tests (12 ignored opt-ins), 17 `tests/remote_hls.rs` (1 ignored), 18 `tests/remote_server.rs` (1 ignored), 9 `tests/transfers.rs`, all passed. The desktop run is the `runtime-shaders` typecheck and unit-test configuration, not a shipping build.
- The ignored real-FFmpeg tests in both remote test files passed again on this Mac with a freshly generated clip.

Interactive playback from a second machine remains not performed; see the two entries below.

### Remote library integration and quality tiers on 2026-11-10

Tested commit `7148f60`, which adds to the entry below: the transcode and HLS modules, the server's media inspection cache and embedded WebVTT route, the library section per server, Continue Watching for remote videos, the player's quality picker and server subtitles, Picture in Picture and the palette for remote sources, and the in-app "Share my library on Tailscale" switch. Same machine and versions as below.

#### Backend tests (passing)

- `cargo fmt --all -- --check`, `cargo clippy --locked --no-default-features --all-targets -- -D warnings`: passed.
- `cargo test --locked --no-default-features --all-targets`: 110 library unit tests (1 ignored opt-in), 13 `tests/remote_hls.rs` (1 ignored), 15 `tests/remote_server.rs` (1 ignored), 9 `tests/transfers.rs`. The HLS tests drive a generated stand-in `ffmpeg`/`ffprobe` script on loopback: playlist shape, segment waits, restart on seek, the job cap (503), idle cleanup, 404s, and a client that disconnects during a wait. The new server test pins that without FFmpeg the listing offers only `original` and every tier route answers 503 naming FFmpeg.
- Real FFmpeg, opted in: `FLICK_TEST_VIDEO=/tmp/flick-hls-test.mp4 cargo test --locked --no-default-features --test remote_hls -- --ignored` passed with `h264_videotoolbox`: a 480p init segment and first segment in 305 ms, a seek-started segment with the right start time, FFmpeg's own HLS demuxer decoding the playlist from 0 s and 9 s, 206 bytes of WebVTT from an embedded track, and an x265 HDR clip tone-mapped to BT.709. The same for `tests/remote_server.rs` (`with_ffmpeg_tiers_probed_details_and_embedded_subtitles_are_served`): the listing advertised all five tiers, ffprobe filled in the duration and size of a `--folder` video, and a 480p playlist and first segment were served. The generated clip has no embedded text subtitle track, so extraction over the server route was not exercised there; the HLS test above covers `extract_webvtt` directly.

#### Desktop typecheck and unit tests under `runtime-shaders` (not a shipping build)

- `cargo clippy --locked --features runtime-shaders --all-targets -- -D warnings`: passed.
- `cargo test --locked --features runtime-shaders --all-targets`: 110 library, 174 desktop (12 ignored opt-ins), 13 HLS, 15 server, 9 transfer tests passed. The desktop count includes loopback tests for the in-app server (it serves `settings.json`, New Token revokes the old token, a LAN bind is refused) and for remote card grouping, search, and details.

#### The in-app server on the real Tailscale address

With `FLICK_SETTINGS_PATH` and `FLICK_DATA_DIR` pointed at temporary paths, the desktop app was launched here under `runtime-shaders` (its window opens; libmpv fails to load, as expected on this Mac). With the "Share my library on Tailscale" switch saved on, the app started the server on launch; `curl -H "Authorization: Bearer <token>" http://100.98.200.69:47117/v1/library` returned 200 with the three fixture videos, the same request without the token returned 401, `127.0.0.1:47117` refused the connection, and after quitting nothing answered. The app paired with its own server showed the remote section and a remote Continue Watching card (see the integration agent's window capture); the Remote Libraries settings group itself was not captured because this display stopped repainting after the first frame and does not accept synthetic input.

#### Interactive playback in Flick on the MacBook (first session)

With the server above running, a person at the MacBook opened both remote clips from the Mac mini section several times at Original: first frame between 0.2 s and 1.0 s each time, VideoToolbox decoding, resume from Continue Watching, no errors in Flick's log. Switching the 1080p clip to 480p started an FFmpeg job on the Mac mini that finished all 23 segments within seconds and played. Switching the 4K clip to 1080p High froze at 7.7 s with the timeline at 0:00 and the player paused.

Cause, reproduced with stock mpv 0.40 on the MacBook: the client cleared `http-header-fields` as soon as the file loaded, and this libmpv opens a new HTTP stream for every HLS segment and reads that option each time, so segment 2 (8 s onward) answered 401 and playback stopped at the end of segment 1. With the header left in place the same load, seek to 6 s, and 25 s of playback ran cleanly with the cache filling to 70 s. Fixed in `aa3eb39`: the header stays for the whole remote session and the next load replaces or clears it. After that fix, in the same session, the 4K clip switched to 1080p High in Flick (first frame 2.2 s, VideoToolbox), played on past 8 s while the Mac mini encoded the rest of the clip, and a second tier switch followed; the person at the MacBook reported it looked good. That is the first interactive confirmation of a transcode tier inside Flick. Two smaller findings from the same session were fixed first: the Quality picker sat below the fold of the scrolling Audio & subtitles menu and moved to its top (`4f408a5`). Wi-Fi throughput, measured separately, bounds Original quality for the 4K clip; see the transport table.

#### Interactive playback from a second machine: not performed

Unchanged from the entry below. Nothing has been played through libmpv at any tier, no quality switch, remote subtitle, hash search, or progress upload has run against a real player, and the MacBook has not been used. The `launchd` agent and its install script were linted and dry-run only.

### Remote library over Tailscale on 2026-11-10

Tested commit `c17bbd6` on the `remote-library` work (server core, `flick-serve`, the desktop client, and its settings page). Machine: Mohtasham's Mac Mini, Apple Silicon macOS 27.2 (26B123), Rust 1.99.0 (`rustc 1.99.0 (b940084d7 2026-09-28)`, clippy 0.1.99, rustfmt 1.10.0), Tailscale 1.104.5, FFmpeg 7.0. No Xcode and no libmpv on this Mac.

Not covered at this commit: the transcode and HLS modules (`src/remote/transcode.rs` and `src/remote/hls.rs` are placeholders, so the listing offers only `original`), embedded WebVTT subtitles, and the library section that lists remote videos and plays them (`open_remote` is not called from the library yet). Nothing below tests those.

#### Backend tests (passing)

- `cargo fmt --all -- --check` passed.
- `cargo clippy --locked --no-default-features --all-targets -- -D warnings` passed.
- CI's dependency-isolation check (`cargo tree --locked --no-default-features --edges normal`, no `gpui`, `blade-graphics`, `cocoa`, `metal`, or `winit`), run locally with the same Python, passed; `axum` is in that tree.
- `cargo test --locked --no-default-features --all-targets` passed: 96 library unit tests (17 of them in `remote::`) with 1 ignored (`installed_ytdlp…`, opt-in), 14 `tests/remote_server.rs`, 9 `tests/transfers.rs`. The `flick-fetch`, `flick-serve`, and `flick-transfer` binaries have no tests. The remote-server tests run on loopback with generated fixtures: 401 without a token, 404 for unknown ids, single ranges, 416 for multi-range and out-of-bounds, `HEAD`, `If-Range` with a stale ETag, 409 for an unverified torrent file, concurrent readers, refused binds, progress across restarts, subtitles, posters, and hash, shutdown during a stream, and the `flick-serve` binary's pairing line.

#### Desktop typecheck and unit tests under `runtime-shaders` (not a shipping build)

The desktop target cannot build in its shipping configuration on this Mac, because GPUI's Metal shaders need full Xcode. The dev-only `runtime-shaders` feature type-checks and tests it instead. This is not a desktop build that could ship, and it is not playback.

- `cargo clippy --locked --features runtime-shaders --all-targets -- -D warnings` passed, with Cargo's existing future-compatibility notice for `block` 0.1.6 and `proc-macro-error2` 2.0.1.
- `cargo test --locked --features runtime-shaders --all-targets`: the first run failed one desktop unit test, `services::tests::begin_shutdown_is_nonblocking_and_finalization_cleans_http_and_session_lock` (`assertion failed: !services.drain().any(|e| matches!(e, Event::Error(_)))` at `src/services.rs:2460`), and stopped before the integration tests. The remote work does not touch that file. Run alone three times, the test passed each time. A full rerun with `--no-fail-fast` passed: 96 library unit tests (1 ignored), 167 desktop unit tests with 12 ignored opt-ins, 14 remote-server tests, and 9 transfer tests. Fifteen of the desktop unit tests cover the client: `remote_client` (10, including listing, caching, and posters from a loopback server) and `source` (5, including that the token never appears in the URL or `Debug` output). The intermittent `services` failure was not investigated further.

#### `flick-serve` on the real Tailscale address (server only, no client)

`bash scripts/make-test-video.sh /tmp/flick-remote-check/Check.S01E01.mp4 --with-subtitles` made a 4,900,410-byte MP4 and an SRT sidecar. `cargo build --locked --release --no-default-features --bin flick-serve` passed in 36.64 s. `target/release/flick-serve --folder /tmp/flick-remote-check --state-dir /tmp/flick-remote-state --name "Validation"` found the Tailscale address on its own, printed `{"listen":"100.98.200.69:47117","pairing":"flick-remote://100.98.200.69:47117/#<token>"}`, and logged `Remote library server listening addr=100.98.200.69:47117 videos=1`. It made `token` and `salt` with mode 0600, and `serve.lock`. Results with `curl` against `http://100.98.200.69:47117` (token redacted):

- `GET /v1/library` without a token, and with the wrong token: 401, `www-authenticate: Bearer`, JSON message.
- With the token: protocol 1, server name `Validation`, `qualities: ["original"]`, one video with a 40-hex id, size 4,900,410, MIME `video/mp4`, episode Check S01E01, `complete: true`, `poster: false`, one sidecar subtitle. Duration and size in pixels are 0 for `--folder` sources.
- `HEAD /v1/media/{id}`: 200, `accept-ranges: bytes`, `etag: "4ac63a-18e69a331d98e79f"`, `content-type: video/mp4`, `content-length: 4900410`, no body.
- `Range: bytes=-6`: 206, `content-range: bytes 4900404-4900409/4900410`, `content-length: 6`; the bytes (`f1f1 f1f1 f1c0`) matched `tail -c 6` of the file.
- Full `GET` piped to `shasum -a 256`: `52c9cb04…2372f5d`, the same as the file.
- `Range: bytes=0-1,5-6` and `Range: bytes=4900410-`: 416, `content-range: bytes */4900410`.
- `GET /v1/hash/{id}`: `{"hash":"b5e2c92d7c3e8858"}`, the same as an independent Python computation of the OpenSubtitles hash.
- `GET /v1/subtitles/{id}` listed `Check.S01E01.srt`; `GET /v1/subtitles/{id}/0` returned 200 `application/x-subrip`, byte-identical to the sidecar (`cmp`).
- Unknown id: 404. Poster: 404 (no desktop poster cache for a folder source).
- `curl http://127.0.0.1:47117/…` and `curl http://192.168.0.47:47117/…` (the LAN address on `en1`; `en0` has none): connection refused (curl exit 7). `lsof` showed the only listener on `100.98.200.69:47117`.
- `--bind 0.0.0.0:47118`: exit 1, "Flick serves only on its Tailscale address, never on every interface…". `--bind 192.168.0.47:47118`: exit 1, "192.168.0.47 is not a Tailscale address…".
- A second server with the same `--state-dir`: "Another Flick server is already using /tmp/flick-remote-state".
- `flick-serve --state-dir … --print-pairing` while the server ran printed the same token.
- `kill -TERM`: logged "Stopping the remote library server" and exited within a second; the port then refused connections. The token did not appear in stderr.

`tailscale status` listed this Mac (`mohtashams-mac-mini`, 100.98.200.69), the MacBook Pro (`mohtashams-macbook-pro`, active, direct), a MacBook Air (offline), two Linux machines (one offline), an iPhone, and one macOS node owned by another login. `tailscale ping -c 5 mohtashams-macbook-pro` answered `pong … via 192.168.0.49:41641 in 5ms`: a direct LAN path, not relayed. No data was sent to the MacBook.

The refused `--bind` runs had already written a `token` file into their new state folder before refusing. The temporary folders, the fixture, and the server's state were deleted afterward.

#### Interactive playback from a second machine: not performed

No video was played over the tailnet, by Flick or by stock mpv, and nothing was observed on the MacBook. Bit rate, seeking, resume, subtitles over HTTP, and the quality picker are unverified. The library section that would start remote playback is not wired at this commit. To record it: run Flick on the MacBook Pro (which needs a desktop build there), pair it in Appearance → Remote Libraries with the server's pairing string, play a video from the server, seek, switch quality once tiers exist, note the observed bit rate from libmpv, and record `tailscale ping` from the MacBook. Until the library section lands, `mpv --http-header-fields="Authorization: Bearer …" http://100.98.200.69:47117/v1/media/<id>` on the MacBook would check the transport alone.

### README screenshots with Blender open movies on 2026-11-01

On Apple Silicon macOS 27.2, the debug build of `907e5ee` (`cargo build --locked --bin flick` reported it current; no Rust source changed) ran with an isolated profile: `FLICK_SETTINGS_PATH`, `FLICK_DATA_DIR`, and `FLICK_DOWNLOAD_DIR` pointed into a temporary folder, with `FLICK_AUDIO=null`. Six Blender open movies from the Internet Archive (five H.264 MP4 files and one MKV, 720p to 2048×872, 7:44 to 14:48 long) were listed in a seeded `settings.json`, with three saved positions and one film marked watched. Observed:

- The thumbnail worker wrote a poster for all six films and recorded their durations and display sizes. Home showed resolution badges, progress bars, and time left.
- The macOS, Windows 11, and GNOME styles each drew Home in dark mode.
- Opening Sintel from the command line resumed at its saved 5:44 and played. The window showed 5:45 five seconds after launch, with null audio.
- Seeded paths under `/tmp` did not match the canonical `/private/tmp` path Flick records when it opens a file, so a first player run added a second library entry for the same file and started from 0:00. The final captures use canonical paths.

No pointer or keyboard input was sent; each window was captured with `screencapture -l` while it sat on another desktop Space. Audible playback, torrent transfers, and link downloads were not exercised. The films, the temporary profile, and its posters were deleted afterward. Captures: [macOS Home](screenshots/release/mac-home.png), [Windows 11 player](screenshots/release/windows-player.png), and [GNOME Home](screenshots/release/gnome-home.png).

### Open-source release preparation on 2026-11-01

Added the MIT `LICENSE`, declared it in `Cargo.toml` with repository metadata, rewrote the README, moved its detailed content into `docs/USER_GUIDE.md` and `CONTRIBUTING.md`, moved `PLAN.md` into `docs/`, and removed the 2026-10-25 artifact folders (see the note at the top). `scripts/package-macos.sh` now also copies `LICENSE` into the bundle as `Licenses/Flick-LICENSE.txt`.

Checks on macOS 27.2: `cargo metadata --locked --no-deps` parsed the new manifest metadata. ShellCheck and `bash -n` passed for `scripts/package-macos.sh` and `packaging/macos/test-package-script.sh`. The stand-in packaging test passed 34 of 35 checks, including the new "Flick's own license and notices are copied" check. The failing check, "embedded prefix strings are reported", also fails on an unmodified `907e5ee` checkout on this Mac, so it predates these changes; it was not investigated. A script checked all 74 relative links, images, and heading anchors in the Markdown files and found none broken after fixing two (one stale `../PLAN.md` link and one existing broken anchor in `docs/TRANSFERS.md`). `git diff --check` passed. No Rust source changed, so no cargo build, tests, desktop build, or playback checks were run.

### App icon replacement on 2026-11-01

Replaced the macOS app icon in `packaging/macos/` with the new firefly logo. `Flick-icon-1024.png` was rendered from the new SVG with `rsvg-convert -w 1024 -h 1024` (librsvg 2.62.1). On macOS 27.2, the packaging script's `sips` and `iconutil` loop, run by hand in a temporary folder, built a 238,480-byte `Flick.icns`, and converting it back produced all ten iconset sizes. `scripts/package-macos.sh` itself was not run, so no `Flick.app` or DMG carries the new icon yet, and it has not been seen in Finder or the Dock. The icon that `src/library_ui.rs` draws inside the app is unchanged. No Rust source changed, so no cargo checks, desktop build, or playback checks were run.

### macOS fetch and launch on 2026-10-26

Fetched `origin`, switched to `main`, and fast-forwarded it to `907e5ee`, the pull request #5 merge. All three existing local validation additions were preserved. On Apple Silicon macOS 27.2 with pinned Rust 1.99.0 and full Xcode, `cargo build --locked --bin flick` passed in 19.05 seconds. Cargo reported future-compatibility notices for upstream `block` 0.1.6 and `proc-macro-error2` 2.0.1. Formatting, Clippy, backend tests, and opt-in libmpv tests were not run.

Copied the debug binary into the existing ignored development `Flick Preview.app` bundle and launched it with the user's existing settings and `RUST_LOG=flick=debug`. The process was still running after 44 seconds, and its captured stdout and stderr logs were empty. A native window screenshot showed the macOS-style All Videos page with rendered online search results. No UI input was sent. Interactive playback, audio, and torrent transfers were not tested. Logs are in the ignored `.flick-test/launch-20261026/` directory. `git diff --check` passed.

Later on 2026-10-26, the user requested a restart. Flick was no longer running, so the same development bundle was reopened without rebuilding. The native accessibility state confirmed a Flick window. The new process remained running, and its stdout and stderr logs were empty. Logs are in the ignored `.flick-test/restart-20261026-XN6YOJ/` directory. No backend tests or interactive playback checks were run for this restart.

### Performance and deletion implementation on 2026-10-25

The approved audit was implemented using delegated Codex workers for state/persistence, library UI, native playback/thumbnails, filesystem reconciliation/deletion, services/torrents, playback actor validation, and HTTP resume correctness. The application keeps libmpv on its owning worker, keeps transfer verification separate from playback, retains native physical render dimensions, and uses OS Trash after confirmation. Implementation evidence and reproducible library measurements are in [the implementation report](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/report.md).

Executed checks so far (final review/reruns are recorded below):

- **Integrated ordinary tests:** `cargo test --locked --all-targets` passed twice after integration: **51 library + 118 desktop unit + 9 generated-local transfer integration = 178 passing; 13 opt-ins ignored**. The final recorded pass took 2.89 s / 4.83 s / 17.55 s for those suites. These are backend/unit tests, including desktop-binary units, not interactive playback. Subsequent HTTP/actor refinements require the final rerun below.
- **Desktop compilation:** `cargo build --locked --bin flick` passed in the debug profile, including the real deletion and service release hooks. Multiple earlier checks failed on missing hooks/event match arms during concurrent implementation; those were resolved. One intermediate test build exposed a main-owned path borrow typo from a lint cleanup; fixed before the integrated pass. No release desktop build is claimed here.
- **Strict lint:** `cargo clippy --locked --all-targets -- -D warnings` passed after the first integration. Earlier lint identified unused synchronous diagnostic APIs, UI borrows/conditionals, actor unwrap and test-initializer issues; corrected. A later `--no-default-features --all-targets` run was blocked by concurrent HTTP `needless_return`; an intermediate no-default test run also failed a cancellation assertion during that HTTP rewrite. Final results supersede these intermediate attempts below.
- **State/persistence:** actual-source standalone harness `/tmp/flick-state-checks-be5xewgx` passed **23** state tests; `cargo test --offline --lib library::tests -- --test-threads=1` passed **5**. Covers indexed semantics at 100/1k/5k/10k, identity tombstones/restores, ordered/coalesced durable saves, atomic replacement, stalled writer, latest-write wins, shutdown/flush/error paths. Integrated state tests are included in the desktop unit suite.
- **Library UI:** exact-source pure harness `/tmp/flick-library-ui-focused-check` passed **11** tests, including virtual ranges through 10k, filtering/cache invalidation, stable focus IDs, arrow/Tab targets, scroll restoration, bounded poster LRU and generated import validation. It extracts unchanged app-independent code and imports actual state/model/theme/shortcuts plus pinned GPUI. It does not prove GUI focus or image presentation.
- **Native frame/thumbnail backend:** actual-source harness `/tmp/flick-playback-checks-3elf9lk1` passed **20** ordinary tests and strict Clippy. A generated 12-second 1280×720 H.264/AAC fixture with subtitles was made with `scripts/make-test-video.sh`. With `FLICK_AUDIO=null FLICK_TEST_VIDEO=/tmp/flick-playback-implementation-20261025.mp4`, **11 native opt-ins passed** (143.06 s); after refinements the ordered-controls test and three real thumbnail/preview tests passed again. Covers bounded atomic latest-frame delivery/invalidation/drop, native operation order/errors/paused exact seek, protocol streams, replacement/subtitles/EOF, generation/idle teardown, preview cancellation/reopen, disk quotas/ownership and eviction notifications. Direct/aligned BGRA bytes matched at 1080p, nonaligned rows and 4K; exact 10000×2 and 7680×4320 output dimensions passed using the generated 720p source. This does not establish decoding an 8K source, a native GPU surface, hardware acceleration, audible playback or desktop scanout.
- **Filesystem backend:** actual-source harness `/tmp/flick-files-checks-jfky6ciu` passed **22** tests (3.38 s). Includes real notify delivery after unlink, stable readable parent/two probes, absent/remounted/network/offline roots, actual permission denial, replacement/cache changes, bounded mailboxes/backpressure, per-path incarnation and stale-result guards, asynchronous prepare/focus reconciliation, and isolated XDG Trash preserving a sibling fixture. Focused Clippy passed with harness-only `-A dead_code`; no owned-source suppression. Temporary UI API checks passed; they were not a desktop build/playback result.
- **Transfer/service backend:** final worker checks passed **9 services + 6 torrent metadata + 9 integration = 24** tests. Commands: actual-source service harness `/tmp/flick-services-checks-qfsibg68` with `--no-default-features --bin flick-services-checks services:: -- --test-threads=1`; `cargo test --offline --no-default-features --lib torrent:: -- --test-threads=1`; `cargo test --offline --no-default-features --test transfers -- --test-threads=1`. A separate exact-source torrent harness repeated **6 + 9** to avoid concurrently unfinished HTTP edits. Uses generated fixtures and explicit loopback peers, no trackers/DHT. Exercises startup roots/partial restore rejection, queue bounds/typed failure replies, delayed readiness with search/fetch/cancel independent, release keeping every file, progress/completion gates, nonblocking shutdown/HTTP cleanup and state-lock release despite retained player Arc. No interactive transfer/playback combination was used in this performance pass.
- **HTTP/discovery initial backend checks:** `cargo test --locked --lib fetch::http::tests -- --test-threads=1` passed **10** and `cargo test --locked --lib catalog::tests -- --test-threads=1` passed **4**; strict library Clippy passed. Includes a 16 GiB sparse partial file opened without scanning its bytes, cancellable hashing and bounded expiring successful search results. Persistent resume identity refinements are covered by final checks below.
- **Release source-helper measurement:** `python3 docs/performance-implementation-2026-10-25/measure-library.py` passed with three invocations and 100/1k/5k/20k generated records. It builds actual indexed Store APIs at release opt-level 3 with bin LTO disabled; it does not build the release desktop. At 1k, metadata batch medians were **0.852–1.829 ms**, sort/filter **0.326–0.677 ms**, Continue Watching **0.315–0.726 ms**, changed-settings queue work **0.718–0.819 ms**. At 5k metadata was **4.53–7.58 ms**; at 20k **29.2–45.3 ms**. See raw JSON and the audit's separately retained baseline. Synchronous unchanged saves now deduplicate; do not compare their timings to old durable changed writes. Queue timing excludes background serialization/fsync.
- **Actual desktop sessions:** task-owned Xvfb/Openbox, Mesa Lavapipe, debug app, GNOME dark, null audio, generated local 12-second fixture, isolated settings/data/downloads and `FLICK_LOCAL_TRANSFERS=1`. An initial launch failed with `NoSupportedDeviceFound` because the test script pointed at a nonexistent `lvp_icd.x86_64.json`; corrected to installed `lvp_icd.json`. Successful sessions showed actual moving colored frames. Preserved pre-change debug binary and implemented binary used the same 1100×740 window and 1k hard-linked local videos/history. XTest Back-click to X11 sidebar pixel transition (roughly 2 ms polling) measured **15.79 / 8.73 / 20.74 s before** for All Videos and **341 / 259 / 349 ms after**. A separate baseline Home return took 7.12 s and is excluded from that All Videos comparison. CPU contention was uncontrolled; this is an X11 software-display diagnostic, not physical display scanout, typical user latency, release acceptance or a whole-app 10× guarantee. After-only GPUI callback spans corroborate tree/render latency; old binary lacks those spans.
- **Interactive deletion:** external unlink of the selected generated file removed its entry and history, persisted a tombstone, and updated count 1000→999 within **1.24 s**. Visible Remove removed another entry and kept its disk file (999→998). Visible Delete opened a confirmation identifying the selected file; Move to Trash removed only that file/entry in about **347 ms**, preserving a neighboring file (998→997). Restart with the resulting settings retained **997 entries and three tombstones**, with no resurrection. The filesystem unit's real Trash test uses isolated XDG state; the first interactive selected fixture used system Trash. Only generated task fixtures were deleted. No real user media was touched.
- **Interactive PiP/idle:** PiP displayed moving frames while All Videos remained visible. During a five-second trace window, the small video surface rendered **150 times and the root/library rendered zero times**. After returning and pausing in the library, a ten-second interval had **zero root renders, unchanged settings mtime and 0.25 process CPU seconds**. This is a short diagnostic, not ten-minute idle/power acceptance. Captures and raw measurements are linked from the report.

Additional executed checks:

- **Actor backend:** retained actual-source harness `tests/playback_actor_backend/Cargo.toml` passed **8 actor units + 7 deterministic worker tests + 5 native actor tests + 1 native benchmark smoke**. Native command: `FLICK_AUDIO=null FLICK_TEST_VIDEO=/tmp/flick-playback-implementation-20261025.mp4 CARGO_TARGET_DIR=/tmp/flick-actor-target cargo test --offline --locked --manifest-path tests/playback_actor_backend/Cargo.toml --bin flick-actor-checks actor_ -- --ignored --test-threads=1 --nocapture`. Five native checks took 5.78 s. Tests cover 10k coalesced paused scrubs/final exact 8.25 s position/pixels, stale load/errors/generations, protocol stream release before deletion acknowledgments, EOF preservation/stop reset, optional property compatibility versus required failures. Both real and mock harnesses pass strict Clippy; native smoke submitted 59 320×180 software frames over two seconds. These are backend checks, not desktop playback or release throughput. Native teardown remains cooperative with no hard deadline for a stalled call.
- **HTTP final focused checks:** `cargo test --offline --no-default-features --lib fetch::http::tests -- --nocapture` passed **21**; `cargo clippy --offline --no-default-features --lib --tests -- -D warnings` passed. Tests include persisted first-request If-Range, changed same-size objects and complete leftovers, eligible Last-Modified, validators/resource mismatch and unexpected 206/416, foreign/malformed metadata bounds, symlink/hard-link/replacement ownership, per-part lock, cancellation/checksum cleanup and sparse metadata-only opening. Non-Unix checksum-free persisted partials restart conservatively. Unix identity checks are not an adversarial filesystem security boundary or a full power-loss guarantee.
- **5k interactive library:** All Videos rendered, scrolled to additional virtual rows, switched to List and showed keyboard focus. Back to this 5k grid measured **411 ms** in one diagnostic X11-pixel trial, with the after-only GPUI callback at 389 ms. This is an after-only scale check, not a matched 5k baseline comparison or exhaustive keyboard navigation acceptance.
- **Dependency isolation:** `cargo tree --locked --no-default-features -e normal --prefix none`, checked for absence of GPUI/image/notify/trash, passed.

**Pre-review integrated check sequence:** all seven checks passed: root `cargo fmt --all -- --check`; retained actor-harness formatting; `cargo clippy --locked --all-targets -- -D warnings`; `cargo test --locked --all-targets` (**62 library + 119 desktop units + 9 generated-local transfer integration = 190 passed**, 13 ignored); the same strict Clippy with `--no-default-features`; `cargo test --locked --no-default-features --all-targets` (**62 + 9 = 71 passed**, one ignored); `cargo build --locked --bin flick` (debug desktop). Raw command/exit results: [final checks](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/final-checks.json). The existing upstream `proc-macro-error2` future-compatibility notice remains. No successful native macOS/Windows execution is inferred from these Linux checks.

Further interactive validation with the final built actor and the 5k List: Escape canceled Delete and kept the selected file; reopening Delete and pressing Tab then Enter confirmed Trash. The previously opened/paused file was released, moved to isolated XDG Trash, removed from the library (5000→4999), and its sibling remained. Completion/persistence was observed in about 930 ms. An automated scrub attempt ran before the first loaded frame and is **not** counted as interactive scrubbing acceptance; exact scrubbing is covered by the native actor test. That loading capture exposed a layout regression: the retained empty video surface occupied the placeholder's flex row and pushed its label right. The surface was put in an absolute wrapper; targeted strict lint/build and visual recheck are recorded below.

Claude independent design/code review round 1 returned changes requested; [the full review](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/claude-review.md) is preserved. Subsequent reviews, fixes and their evidence are recorded below.

### Performance review fixes and final checks on 2026-10-25

Claude round 1 reviewed design and code and requested B1 (startup failure), H1 (filesystem startup backlog), H2 (visible poster thrash), H3 (unverified torrent siblings), H4 (Trash backends), and smaller lifecycle/correctness fixes. Responses are in [review-responses.md](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/review-responses.md). Unknown transfer ownership still cannot justify raw reads. Missing parent folders remain visibly Unavailable; Remove is available. HTTP reconnects without trustworthy validators restart conservatively. Main-player chrome still renders per frame; the measured PiP library isolation remains the narrower claim.

Executed after follow-up integration:

- **Integrated tests:** `cargo test --offline --all-targets -- --test-threads=1` passed **66 library + 147 desktop-binary units + 9 local transfer integration = 222 tests**, 13 opt-ins ignored (5.72 / 30.39 / 33.37 s suite execution). The final UI guard refinements (disable raw previews of active streams, reject direct reads of unselected/incomplete owners, discard old roots on Checking) were followed by `cargo test --offline --bin flick -- --test-threads=1`: **147 passed**, 12 ignored, 29.84 s. An earlier integrated run compiled before the worker updated two shutdown fixtures and failed those two deadline assumptions; the passing reruns supersede it. The tests now explicitly start local Share rather than relying on readiness-only Load to create a session.
- **Without desktop:** `cargo test --offline --no-default-features --all-targets -- --test-threads=1`: **66 + 9 = 75 passed**, one ignored (7.44 / 33.68 s). Strict `cargo clippy --offline --all-targets -- -D warnings` and the same command with `--no-default-features` both passed. Root and retained actor harness `cargo fmt --all -- --check` passed. `cargo build --offline --bin flick` passed on final sources (debug). `cargo tree --offline --no-default-features` contains no GPUI/image/notify/trash; `git diff --check` passed. An intermediate Clippy compile caught a concurrently edited service HashSet tuple-reference type, corrected before final checks. [Commands and exit results](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/review-final-checks.json).
- **Durable quarantine/state:** `CARGO_TARGET_DIR="$PWD/target" cargo test --offline --manifest-path /tmp/flick-state-checks-be5xewgx/Cargo.toml --bin flick-state-checks store:: -- --test-threads=1`. **27 focused tests** passed, including positive-location roundtrip, quarantine across reload/Open/import/removal, exact verified clearing, tombstones versus accepted admission and generated multi-file sibling protection. Strict focused Clippy passed. Final integrated Store/Writer tests additionally cover a background-owned durability fence waiting for actual disk completion and waking after worker exit.
- **Filesystem:** actual-source harness `/tmp/flick-files-review-checks`, real core dependency (no FileLocation shim), passed **34** tests, then strict Clippy with harness-only `-A dead_code`, formatting and whitespace checks. Command: `CARGO_TARGET_DIR="$PWD/target" cargo test --offline --manifest-path /tmp/flick-files-review-checks/Cargo.toml library_files::tests -- --test-threads=1 --nocapture`. A generated 10k startup delivered Missing in **1.654 s with all 9,999 initial positive proofs undrained**. Includes proof/delta coalescing, metadata-only versus inode replacement, injected watcher recovery/focus throttling, real permission denial, stable missing proofs, isolated native Linux Trash, no-overwrite/raw-path metadata, and actual /tmp→/dev/shm cross-device refusal preserving the source. Mac NSFileManager selection was checked against pinned API only; no macOS/Windows native execution. Missing-parent fallback intentionally remains Unavailable.
- **Startup/services:** final private-target actual-source service harness command `CARGO_TARGET_DIR=/tmp/flick-services-checks-qfsibg68/target cargo test --offline --manifest-path /tmp/flick-services-checks-qfsibg68/Cargo.toml --no-default-features --bin flick-services-checks services:: -- --test-threads=1` passed **16**, 18.28 s. Same harness `--lib torrent::` passed **10**, 0.02 s. Strict Clippy with `--lib --bin flick-services-checks --tests -- -D warnings`, formatting and whitespace passed. Covers malformed saved state, deleted output conservative boundaries, held locks/Retry, unknown state never sending false empty ownership, valid absent release without starting an engine, selected admission ordering/re-download and finalizer/HTTP cleanup. All generated local fixtures; transfers explicit loopback, no public trackers/DHT.
- **Seek backend:** retained `tests/playback_actor_backend/Cargo.toml` in `/tmp/flick-actor-target` passed **28 mock tests**, **22 ordinary native-module units**, and **5 actual libmpv actor opt-ins** (33.65 s). Native command: `FLICK_AUDIO=null FLICK_TEST_VIDEO=/tmp/flick-playback-implementation-20261025.mp4 CARGO_TARGET_DIR=/tmp/flick-actor-target cargo test --manifest-path tests/playback_actor_backend/Cargo.toml --bin flick-actor-checks native_actor_ -- --ignored --test-threads=1 --nocapture`. Actual paused drag held six seconds, exact release, 10k scrub flood, **30 repeated exact seeks** sampled every 2ms after native command reply and for at least500ms after a changed native frame, no-op retirement/unpause, failure recovery, generation/EOF/stop/custom-stream release. New deterministic fence tests include silent rejection recovery, live/nonseekable bypass and delayed properties. An initial new test assertion was corrected to wait for native state instead of optimistic admission. These are backend playback checks with generated local media/null audio, separate from transfers and GPUI interaction.
- **Shutdown:** ordinary quit retains a coalesced async finalizer before cx.quit; OS quit uses a final synchronous first-poll barrier after GPUI windows.clear/flush_effects. Service finalization uses separate registration/join locks and serializes overlapping finalizers. Eleven focused checks passed before the later 16-test service suite; actual debug build and strict lint passed. Native termination can exceed GPUI's 100ms future budget deliberately after UI teardown. prepare_quit now queues pause/idle immediately. No hard native-call or cleanup deadline, macOS execution, or app.run-return assumption is claimed.
- **Search/layout:** 12 focused library tests and 18 native GPUI mock-layout cases passed for bounded notices/search and independent virtual grid scrolling, keyboard paging/HomeEnd, full link/chooser scrolling and pending-open Cancel. These are layout/backend evidence, not actual online results received. No public search/transfer was run.
- **Fresh GUI measurements:** final review-integrated debug desktop at 1,000 entries gave **298 / 317 / 481 ms Back→All Videos**, [raw samples](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/final-back-measurements.json). Median baseline 15.79 s / final 0.317 s ≈ 50× for this diagnostic; the earlier after-trials were 259 / 341 / 349 ms. Ubuntu Xvfb/Openbox/Lavapipe, null audio, uncontrolled CPU contention, X11 pixel detection; no physical-scanout or whole-app 10× claim.
- **Fresh GUI deletion/startup:** at relaunch with three generated records and persisted positive parent/volume proof, a known missing file was pruned and tombstoned; a missing entry with deliberately mismatched saved volume remained visibly **Unavailable**. Final Linux confirmed Trash moved only the remaining generated local file into isolated XDG Trash in about 41 ms at filesystem polling; the library then updated and retained its removal marker. Screenshots: [startup proof](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/startup-proof.png), [confirmation](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/final-delete-confirm.png), [result](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/final-delete-result.png). Native Trash move timing is not a paint latency.
- **Fresh GUI transfer startup:** syntactically valid but malformed saved records with complete canonical boundary evidence displayed an unavailable message/Retry and still played a generated local video outside those roots. Invalid JSON (unknown coverage) displayed Retry, a waiting notice and Cancel on open. After repairing this isolated fixture to an empty known state, Retry opened the pending local video. No torrent transfer or external request was involved. [Unavailable](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/download-startup-unavailable.png), [safe local playback](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/safe-local-playback-after-startup-failure.png), [unknown-state feedback](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/unknown-startup-pending.png). Normal Ctrl+Q exited every completed supervisor with status 0.

**Large display / 5k idle:** final recorded actual GUI trial used a 3840×2160 client at 1×, 5,000 distinct media and poster paths, 180 visible posters (162 complete/18 clipped). After 60 s settling, 60.001 s had **zero root renders, zero video-surface renders, zero poster opens/accesses**, identical before/after pixels; CPU 2.15% of one core, RSS 577,536 → 576,592 KiB. Ctrl+Q exited 0 and private display :93 was cleaned up. [Raw final data](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/large-display-idle.json), [screenshot](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/large-display-after.png). This tests the pinned viewport working set beyond 96 entries, not playback/physical display. Three 60 s observations are retained; the first measurement had unverified shutdown (supervisor status 143), and the second passed normal quit on an earlier binary; both remain explicitly labeled. The authoritative final running SHA-256 is `f1f4dcc529588c128537635052e104b281605d288e34d6d19fc9818c8921eab9`; later Remove/quit-only changes did not alter the poster cache. No source changes/builds by this GUI worker. IPv4/IPv6 sockets blocked in its app test environment; local X11 only.

**Claude's executed round-1 checks:** source-only review plus actual-source scratch harnesses, not a desktop build/playback acceptance. `/tmp/claude-review-files-FYn164`, `CARGO_TARGET_DIR=/tmp/claude-review-target cargo test --offline review_ -- --test-threads=1 --nocapture`: before FileLocation2 passed (unknown missing pruned; old global revision rule accepted0/dropped21 over6s); after FileLocation2 passed (unknown missing nowUnavailable); after per-file epochs3 passed (Missing accepted1.0s while another path changed). Later harness uses a one-type FileLocation shim. `/tmp/claude-review-actor-hF8Orq`, seven ignored `review_paused_drag` runs against system libmpv0.37/nullaudio/generated fixture: keyframe seek6.0s landed0.0s7/7, pre-seek position briefly returned1/7 drags and1/21 exact seeks, exact release reachedtarget7/7. `ffprobe -skip_frame nokey` found fixturekeyframes0 and8.333s. These observations drove the seek fence. No public network/trackers/DHT or repo Cargo builds by Claude.

### Round 2 follow-ups and frozen final checks on 2026-10-25

[Claude round 2](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/claude-review-r2.md) requested another correction pass. [The response matrix](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/review-responses-r2.md) maps every Blocking/High/Medium finding to a fix or explicit limit. In particular, UI **and backend** now refuse removal while Checking, before new quarantine marks can trap complete siblings; an owner is retained until it can report verified progress. The source was then frozen and hashed for a focused Claude round 3. Source changes since that hash: none as of this check.

Final integrated execution on this frozen source:

- `cargo test --offline --all-targets -- --test-threads=1`: **76 core + 156 desktop-binary units + 9 local transfer integration = 241 passed**, 13 opt-ins ignored. Suite durations88.50 /33.76 /36.82s. This includes new standard v1 SHA-1 construction/cancellation, readiness epoch/admission snapshots, Checking refusal, native Trash compatibility/priority lanes, batched membership removal and retained regression suites. Tests are backend/unit evidence, not GUI playback.
- `cargo test --offline --locked --no-default-features --all-targets -- --test-threads=1`: **76+9=85 passed**, one ignored,88.49 /34.22s. Strict Clippy passed with all targets both with desktop and with `--offline --locked --no-default-features`. Root and retained actor-harness formatting passed. `cargo build --offline --bin flick` passed (debug). `git diff --check` and final dependency isolation passed. [Command/exit record](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/final-checks-r3.json). The upstream proc-macro-error2 future-compatibility notice remains.
- **Native seek/stop backend:** retained and private actual-source harnesses passed **36 deterministic mocks**, **24 nonnative backend units**, and **10 libmpv actor tests** (71.46s native execution), plus strict Clippy and formatting. Command: `FLICK_AUDIO=null FLICK_TEST_VIDEO=/tmp/flick-playback-implementation-20261025.mp4 FLICK_TEST_LOW_FPS=/tmp/flick-seek-review-20261025/low-fps-10.mp4 CARGO_NET_OFFLINE=true CARGO_TARGET_DIR=/tmp/flick-actor-target cargo test --manifest-path /tmp/flick-seek-review-20261025/candidate/tests/playback_actor_backend/Cargo.toml --bin flick-actor-checks native_actor_ -- --ignored --test-threads=1 --nocapture`; retained mocks via `--locked --manifest-path tests/playback_actor_backend/Cargo.toml --bin flick-actor-mock-checks`. Fixtures generated locally at30fps and10fps. Tests include advancing1×/4× seeks, speed/pause changes while waiting, off-frame10fps seek/frame-step/chapter commands, **20 descriptor-close trials**, and a deliberately blocked protocol opener: stop remains pending until accepted END_FILE and actual stream closure. No transfer/network session. Earlier candidate tests deliberately reproduced frozen-source delayed-restart and changed-control failures; initial native deadline was corrected to wait for native progress instead of command reply. Native tests are not GPUI/physical scanout or audible playback.
- **Share/readiness/removal backend:** actual-source private `/tmp/flick-services-final-review` passed **76 core,19 service,9 transfer** tests, plus final strengthened identical-snapshot regression. Commands used `CARGO_TARGET_DIR=/tmp/flick-services-checks-qfsibg68/target cargo test --offline --manifest-path /tmp/flick-services-final-review/Cargo.toml --no-default-features --lib --bin flick-services-checks -- --test-threads=1`, then `--bin flick-services-checks --test transfers`, then the filtered `readiness_and_acceptance_republish_unchanged_snapshots_with_expected_completions`. Includes repeated empty Retry and lazy resolve restoring ownership knowledge, identical accepted snapshots resent with intended completion dedup, deterministic Initializing refusal retaining owner/bytes, standard2MiB cross-file piece hashes/trailing empty files/symlink refusal, and a **64GiB sparse** source paused after a real64KiB read: abort/session shutdown cancels the worker within2s, admits no engine and leaves source/metadata untouched. The helper checks cancellation between <=64KiB reads/walking, holds no engine reference, and cannot forcibly interrupt a kernel call. A new multifile Share sorts entries deterministically and may generate a different infohash from the old unsorted walk; existing saved metainfo is unchanged. Generated local fixtures and explicit loopback peers only; no public discovery.
- **Filesystem priority/Trash backend:** **37** real-source tests passed,10.32s, using `/tmp/flick-files-review-checks` with the actual core (no FileLocation shim); strict focused Clippy used harness-only `-A dead_code`, and owned formatting/whitespace passed. At a real500ms drain, **10k offline entries + one Missing** produced Missing in **1.0288s** and recovery in **0.5070s**; every latest bulk state was eventually delivered. Urgent and bulk mailboxes each cap256, proofs remain separate. Native isolated home Trash at0755/0775 now works without chmod, preserving mode0640 source bytes; ownership, symlink, sticky-directory, no-overwrite and real /tmp→/dev/shm refusal tests pass. No actual FAT/exFAT/NTFS mount was available.
- **Windows recycle backend binding check:** exact optional Windows desktop dependencies windows0.61.3 and windows-core0.61.2; new actual `src/library_files/trash_windows.rs` imported by `/tmp/flick-windows-trash-check`. `cargo clippy --offline --manifest-path /tmp/flick-windows-trash-check/Cargo.toml --target x86_64-pc-windows-gnu --tests -- -D warnings -A dead_code` passed after installing the Rust target. All **three Windows API-contract tests compile but were not run**. Operation mask0x183614 requires recycle, excludes WANTNUKEWARNING; the pre-delete sink vetoes nonrecycle operations and post-delete requires success plus Recycle Bin destination. Python checked exact pinned constants (recycle transfer bit0x80). This is cross-target compile/lint, **not a Windows executable/runtime/desktop/Recycle Bin test**. macOS remains NSFileManager, not executed here.
- **HTTP backend:** private `/tmp/flick-http-review-eo_bs2b3` passed **27** tests (22.34s) and strict Clippy/format/patch checks; the integrated `cargo test --offline --lib fetch::http::tests -- --test-threads=1` repeated **27 passed** (78.69s under concurrent work). Includes bounded repeated-prefix/discard retries, eight useful range recoveries, checksum-safe changing mirrors, checksum-free URL-scoped validator refusal without looping/splicing, cancellation/locks/foreign metadata and16GiB metadata-only resume. Negative control on frozen source exceeded25s as expected; patched repeated-prefix case ends after five requests. Permission child checks at umasks0022/0027 produced0644/0640 final files, with sidecars0600; frozen control remained0600 and failed. No external HTTP; loopback-only generated fixtures, no torrent traffic.
- **Store/UI follow-up:** **30** focused integrated Store tests passed (3.66s), including10k library/1k batch removal with one invalidation and persistent tombstones, alongside prior identity, async writer/barrier and quarantine checks. A missing UI pending-queue field was caught during the first intermediate compile and fixed; final suites pass. Strict lint caught the now-diagnostic single-path compatibility API as unused; it retains an explained non-test allowance. New UI behavior dirties poster candidates on Roots/Ready/known transition, displays Needs verification, uses per-path HTTP removal generations, moves silent deferred opens to a visible waiting library, and freezes controls/open/render target while Closing.
- **Final GUI smoke:** same Ubuntu/Xvfb/Openbox/Lavapipe/nullaudio setup and generated1k library: Back **309.9ms**, retained as one smoke sample, not a new median comparison. Normal Ctrl+Q exit0. A separate one-file GUI fixture began with an externally held local state lock and no poster: poster remained absent while unavailable. Releasing that test lock and clicking Retry generated/persisted a poster in **1.31s**, without scrolling. [Waiting](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/poster-waiting.png), [recovered](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/poster-recovered.png), [raw observation](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/poster-recovery.json). No video was played during the held-lock/poster test, no transfer was started, and all state/cache/Trash paths were isolated.
- **Report checks:** every local Markdown link in the implementation report and this validation log resolves. All 44 files in the final-review SHA-256 manifest still match. T3 `html_preview` explicitly returned an unavailable sandbox error: “This host blocks the sandbox T3's browser runs in (AppArmor on Ubuntu 23.10+).” The installed Chrome headless shell rendered the standalone summary at 728 px and 390 px instead; collapsed and expanded layouts have no horizontal overflow, and the desktop capture was visually inspected. [Layout results](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/report-layout-checks.json). These are report checks, not application browser or playback tests.

**Additional checks executed by Claude round2** (backend harnesses only, no repo Cargo/desktop/interactive playback): services `/tmp/claude-review-r2-services`, `CARGO_TARGET_DIR=/tmp/claude-review-r2-target-services cargo test --offline --no-default-features --bin flick-services-checks claude_review_r2 -- --test-threads=1 --nocapture`: expected **0pass/1fail**, event sequence Checking/Roots/Ready/Progress0/Checking/Roots/Ready/Resolved demonstrated missing second Progress. A local64KiB+768MiB transfer at `/tmp/claude-review-r2-h3` reproduced Checking→release→absent snapshots with retained bytes/quarantine. `/tmp/claude-review-r2-files` ran two review tests: Missing behind Unavailable took10.1s with5k/500ms,20.4s with10k/500ms,1.3s at20ms; home Trash775 safely failed before chmod700. `/tmp/claude-review-r2-http` compared real frozen/HEAD HTTP on a loopback512KiB body cut every64KiB: stable targets completed7.1s; changing targets still looped at14s in frozen code while HEAD completed~7s; alternating ETag looped in both; cancellations cleaned folders; old/new modes664/600. `/tmp/claude-r2-actor-exp` used generated24fps60s and10fps40s clips with libmpv0.37/nullaudio:24fps playing0/30,0/30,0/20 froze at1×/2×/4×;10fps6/15 froze >=1.5s (one10.01s), paused frame steps hidden; stop acknowledged before delayed stream opening and left descriptor open10/20 and2/20 batches; raw idle preceded END_FILE10/10; pause stale-state0/40. These failures drove the fixes above. Exact original commands/results remain in [review §7](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/claude-review-r2.md). No public peers/trackers/DHT, user media or user Trash were touched by those harnesses.

**Explicit remaining limits:** R2-M3 is not fixed: an unavailable Windows volume, or a non-NotFound error on any platform (permission denial, a disconnected network mount, stale NFS or a failing disk), can leave ownership coverage uncertain and gate unrelated local opens. Ordinary Linux missing-path cases already retain a conservative existing ancestor and permit paths outside it. Visible Retry/Cancel preserves byte verification; uncertain roots are not excluded by trusting raw saved aliases. Missing parent directories remain visibly Unavailable with Remove. Native Windows/macOS execution, physical GPU/display/audio and sustained 4K throughput are unverified. The main player root still renders per frame. Existing corrupt-settings fallback, case/normalization aliases, Windows creation-time identity and forced native/kernel I/O cancellation remain follow-ups. Corrupt settings can lose quarantine evidence, so byte safety depends on that evidence surviving. There is no claim that every audit item is eliminated or the whole app is 10× faster.

### Focused Claude round 3 on 2026-10-25

[The complete review](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/claude-review-r3.md) found **no Blocking or High issues**, verified the round-2 fixes, and identified two Medium-Low deletion edge cases plus Windows error wording. These are being corrected before PR creation and a new focused review.

Executed by Claude, using generated files and no network/transfers:

- SHA-256 comparison matched all 44 frozen source/dependency files at the beginning and end. The manifest did not cover tests; the next review manifest will include the retained harness.
- A ctypes probe of system libmpv 0.37.0 (`vo=null`, `ao=null`, `idle=yes`, `keep-open=yes`) used a generated 200 KB broken MP4 and generated 160×90/10 fps H.264 clip. `python3 -I /tmp/claude-review-r3/scripts/mpv_stop_probe.py /tmp/claude-review-r3/fixtures/broken.mp4 /tmp/claude-review-r3/fixtures/ok10.mp4` showed that failed load sends END_FILE before stop and retains a playlist entry, whereas a loaded-file stop emits a fresh END_FILE.
- Private actual-source and round-2-baseline actor harnesses were built with `cargo test --offline --locked --manifest-path /tmp/claude-review-r3/actor/Cargo.toml --bin flick-actor-checks --no-run`, with separate `/tmp/claude-review-r3/actor-target-frozen` and baseline target directories. Running `review_r3 --ignored --test-threads=1 --nocapture` with `REVIEW_BROKEN`/`REVIEW_GOOD` and null audio reproduced the regression: first stop after failed load timed out at 10.005/10.003 seconds; a second succeeded in 5 ms. The round-2 actor succeeded initially in 5.1 ms. Loaded-file controls succeeded in 0.20–0.40 seconds. One shared-target run reused the baseline binary; it was discarded and rebuilt in a separate target, with embedded source paths checked.
- No integrated suite, desktop build, GUI session, FAT mount or native Windows/macOS execution ran in that review. Error-transfer release and Windows wording findings were static source/dependency checks. The subsequent fix checks are recorded separately.

### Round 3 corrections on 2026-10-25

- **Native failed-load stop regression:** `/tmp/flick-stop-r3-20261025/checks/Cargo.toml` imports the actual checkout playback files and retained harnesses, with private targets and `--offline --locked`. **38 mocks passed** (16.12 s); **11 native libmpv tests passed** (53.40 s), using `FLICK_AUDIO=null FLICK_HWDEC=no FLICK_TEST_VIDEO=/tmp/flick-playback-implementation-20261025.mp4 FLICK_TEST_LOW_FPS=/tmp/flick-seek-review-20261025/low-fps-10.mp4` and filter `native_actor_ -- --ignored --test-threads=1 --nocapture`. The new failed replacement-load first stop succeeded in 198.9/203.7/204.0 ms. The native suite retained 20 descriptor-close trials, the blocked protocol opener, stream release/reopen, low-fps/advancing seek, EOF and property-error checks. Strict all-target Clippy and owned formatting passed. The new native test against saved R3 sources deliberately failed at 11.02 s (0 passed/1 failed), confirming it reproduces the prior timeout. The reviewer's ctypes probe was rerun read-only and passed. Generated local media only; no transfers/network, desktop build or GUI playback in these worker checks. Exact pre-edit source/harness files and verified hashes are under `/tmp/flick-stop-r3-20261025/r3-baseline/`.
- **Error-owner refusal/recovery:** private `/tmp/flick-error-owner-r3-ifb2wn_a` passed **15 torrent tests**, including a deterministic actual librqbit storage Error. Repeated retained-file removals preserve owner identity, file bytes, explicit-share marks and state lock; removing the fault and calling public Resume rechecks both siblings and permits safe release. A second fixture confirms explicit whole-transfer Delete Files still works in Error. A private actual-Store extension verifies settings bytes/reload/tombstones/quarantine remain unchanged on refusal and clear only with current full verification after Resume. Exact R3 source fails the new regression with “Error owner was released: ()”, as intended. Commands: `CARGO_TARGET_DIR=/tmp/flick-error-owner-r3-ifb2wn_a/target cargo test --offline --manifest-path /tmp/flick-error-owner-r3-ifb2wn_a/Cargo.toml --no-default-features --lib torrent::tests:: -- --test-threads=1`; the `marks/Cargo.toml` and `negative/Cargo.toml` variants use filter `error_owner_refuses_retained_file_release_and_recovers_after_resume`. Owned formatting/whitespace and source checks for guard-before-quarantine ordering pass. These are backend tests, not GPUI or interactive playback. Generated local fixtures, no supplied peers and local-only configuration; no public discovery. Initial fixture compilation and persistence-factory identity issues were corrected before the passing runs. Baselines under `r3-baseline/` match all three original hashes.
- **Windows/Trash wording:** the generic failure no longer promises file preservation. Windows success without a Recycle Bin destination explicitly reports permanent deletion; unconfirmed outcomes request checking the original folder and Recycle Bin. The initial actual-source cross-target strict Clippy pass preceded the final formatting edit. The final bytes are covered by Claude round 4’s pinned-toolchain rerun below (R4-L2). No Windows native operation was run. An initial root formatting check found two layout differences in these edits; both were corrected, and owned-file rustfmt passed.
- **Verification message:** a quarantined file no longer promises that re-adding into an existing torrent folder will succeed; Resume is suggested conditionally when the owner is still in Downloads.

**Final frozen round-4 integration:** `cargo test --offline --locked --all-targets` passed **77 core + 156 desktop-binary units + 9 loopback transfer integration = 242 tests**, 13 opt-ins ignored; normal test concurrency, suite durations 23.94/9.71/18.23 s. `cargo test --offline --locked --no-default-features --all-targets` passed **77 + 9 = 86 tests**, one ignored, 23.80/18.33 s. Both strict all-target Clippy modes, the debug desktop build, root and retained-harness formatting, dependency isolation and whitespace checks pass. [Executed command record](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/final-checks-r4.json). The new review manifest covers all 49 source/dependency/test/harness files, and all still match. The previous 241/85 pass is retained as history above. Backend tests and the desktop build are separate from the GUI observation below.

**Final failed-load Delete GUI regression:** task-owned Ubuntu Xvfb/Openbox/Lavapipe, debug binary, one generated unsupported MP4, isolated settings/data/XDG Trash, null audio, local-only transfer mode with no transfer started. Open showed “Playback failed: unrecognized file format”; Back returned to All Videos; the visible Delete button opened the selected-file confirmation. Its first Move to Trash succeeded: file absent, library 1→0, one isolated Trash file with identical SHA-256, within **85.8 ms** of confirmation to disk/settings observation. This is not click-to-physical-paint timing. [Failure](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/r4-failed-load.png), [confirmation](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/r4-delete-confirm.png), [empty library](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/r4-delete-result.png), [raw result](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/r4-broken-delete.json). Ctrl+Q exited 0 and the owned display/window manager were cleaned up. The first log-based wait found no UI-only error text and expired after eight seconds; the visible error was confirmed in the screenshot instead. This exercised failed loading and deletion, not moving-video/audio acceptance. No user files or user Trash were touched.

### Final Claude review, round 4, on 2026-10-25

[The focused review](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/claude-review-r4.md) independently verified R3-M1, R3-M2 and R3-L1 and found **no Blocking, High or Medium findings**. It recommended documentation updates only before PR/merge; those are applied. No application/test/dependency bytes changed during or after review: all 49 manifest hashes matched at start, before writing and at 16:31:12 UTC.

Executed by Claude in private `/tmp/claude-review-r4/` manifests/targets, with generated local fixtures and no network/peers/trackers/DHT:

- **Native actor:** `CARGO_NET_OFFLINE=true CARGO_TARGET_DIR=/tmp/claude-review-r4/actor-target cargo test --offline --locked --manifest-path /tmp/claude-review-r4/actor/Cargo.toml --bin flick-actor-checks --no-run`; then the built binary with `FLICK_AUDIO=null FLICK_HWDEC=no REVIEW_BROKEN=…/broken.mp4 REVIEW_GOOD=…/good10.mp4 REVIEW_A=…/a720.mp4 REVIEW_B=…/b720.mp4 REVIEW_TRIALS=20` and `review_r4 --ignored --test-threads=1 --nocapture`. **2 tests passed**, 18.28 s. The failed-load first stop succeeded in 2.54/3.49/2.59 ms with its descriptor closed. Immediate replacement→stop passed **40/40** trials; zero replaced/new descriptors were open at acknowledgement. Logs: `actor-r4.log`.
- **Independent libmpv probe:** `python3 -I /tmp/claude-review-r4/scripts/mpv_replace_probe.py good10.mp4 other10.mp4 broken.mp4 15` used system 0.37.0, null output/audio, idle/keep-open and no config. **7×15 = 105** cases; zero replaced descriptors remained open when the release rule first held; 69 acknowledgements had zero accepted starts, covering the never-started case. Log: `mpv-replace-probe.log`.
- **Transfer backend:** a private copy of all 44 application/dependency files hash-matched the final source. `CARGO_NET_OFFLINE=true CARGO_TARGET_DIR=/tmp/claude-review-r4/torrent-target cargo test --offline --locked --manifest-path /tmp/claude-review-r4/torrent/Cargo.toml --no-default-features --lib torrent::tests:: -- --test-threads=1`: **15 passed**, 8.51 s, local-only configuration and no supplied peers. Log: `torrent-tests.log`.
- **Final-byte Windows cross-target lint (covering R4-L2):** `CARGO_NET_OFFLINE=true CARGO_TARGET_DIR=/tmp/claude-review-r4/wincheck-target cargo +1.99.0 clippy --offline --locked --manifest-path /tmp/claude-review-r4/wincheck/Cargo.toml --target x86_64-pc-windows-gnu --tests -- -D warnings -A dead_code` passed on the final Windows module. The earlier 15:46:55 check preceded its final 15:50:16 formatting edit; this rerun covers those final bytes. A first unpinned attempt used stable without the Windows std target and failed E0463; discarded as setup error. Actor/transfer private runs used rustc 1.99.1 stable; this Windows rerun used the repository-pinned 1.99.0. Cross-lint is not Windows execution.
- **Static review:** all eight changed production files and both harness diffs, Error UI guards before persistence/quarantine, and librqbit 9.0.1 unpause/start/previous-error/wait/fatal-error paths. Inspected worker 38-mock/11-native/negative-control logs and GUI screenshots/JSON, without rerunning those checks.

None of Claude's checks was a desktop build, GUI session or interactive playback. It did not rerun the integrated 242/86 suites, Store-marker extension, FAT mounts or native Windows/macOS behavior. The native playback and transfer checks were separate processes.

**Remaining R4-L1 behavior:** Delete and Remove · Keep Files refuse an Error owner. Resume rechecks retained bytes, then starts live transfer work; if the cause persists (for example a full disk), it may return to Error before Delete can run. Possible workarounds are Pause during checking, freeing space outside Flick, or deleting the chosen file outside Flick. Whole-transfer Delete Files remains available and deletes every listed file. A large recheck can report “File verification timed out” after 120 seconds while checking continues and later succeeds; its transfer-operation slot remains occupied during that wait. This fails closed and was accepted as a documented low-severity UX limit. Existing-folder adoption after release is not implemented; unverified siblings remain blocked unless a live transfer verifies them. Files not selected for a live download remain blocked. The old playback failure banner may remain after the failed file is deleted. No source changes were made for these nits or limits.

### PR #5: CI test-portability follow-up on 2026-10-25

The first CI runs on `6e2dc2b` exposed three test assumptions, after the Linux checks passed:

- [Windows transfers](https://github.com/MohtashamMurshid/flick/actions/runs/40212331627/job/121226042782) failed the Checking-removal fixture's raw-versus-canonical path equality (`C:\Users\RUNNER~1…` versus the canonical long path) and attempted to reserve a full 64 GiB file, returning Windows disk-full error 112 before the cancellation test began.
- [macOS transfers](https://github.com/MohtashamMurshid/flick/actions/runs/40212342149/job/121226074378) and [macOS desktop units](https://github.com/MohtashamMurshid/flick/actions/runs/40212342149/job/121226074329) failed that same assertion on `/var` versus `/private/var` temporary-directory aliases. macOS compilation and strict lint passed before the assertion failure.
- [Windows desktop lint](https://github.com/MohtashamMurshid/flick/actions/runs/40212342149/job/121226074429) rejected a path variable used only inside the Unix test branch; application compilation had passed.

The corrections are confined to the existing `#[cfg(test)] mod tests` blocks in `torrent.rs` and `library_files.rs`: compare the verified path with the canonical expected file; use a 64 MiB Windows cancellation fixture while retaining 64 GiB elsewhere; assert that the selected regular file remains present on every platform, after the optional Unix symlink case. Both fixture sizes retain work after the deterministic first-64-KiB pause. All cancellation deadlines, worker-exit/owner/byte/lock checks remain, and no tests or checks are skipped. Both production prefixes are byte-identical to the reviewed `6e2dc2b` sources. Exact pre-edit copies are under `/tmp/flick-ci-portability-baseline/`; the new 49-file manifest is `review-r5-source-hashes.json`.

Local executed checks with pinned rustc 1.99.0: `cargo test --offline --locked --no-default-features --lib torrent::tests -- --test-threads=1` passed **15**, 8.48 s; `cargo test --offline --locked --bin flick library_files::tests::trash_refuses_directories_and_symlinks_without_touching_targets` passed **1**; `cargo clippy --offline --locked --all-targets -- -D warnings` and root formatting passed. These are Linux backend/unit/lint checks, not native macOS/Windows rerun results or interactive playback. That initial round 5 review was interrupted when PR feedback expanded the scope; it supplies no approval. The combined round 6 freeze and checks are recorded below.

### PR #5: combined CI and CodeRabbit follow-up on 2026-10-25

Frozen inputs: `performance-implementation-2026-10-25/review-r6-source-hashes.json` (50 source/Cargo/test/reproducer files). Round 5's earlier manifest is historical; its review was interrupted, not approved. The response table is `review-responses-r6.md`. Transfer fixtures are generated locally with discovery disabled or explicit loopback peers; no public trackers/DHT were used by these checks.

- **Integrated backend/unit suites:** pinned Rust 1.99.0, `cargo test --offline --locked --all-targets` passed **79 core + 156 desktop-unit + 9 transfer = 244**, 13 ignored; suite times 23.97 / 9.68 / 18.28 seconds. `cargo test --offline --locked --no-default-features --all-targets` passed **79 + 9 = 88**, one ignored; suite times 23.98 / 18.32 seconds. Logs `/tmp/flick-pr5-combined-tests.log` and `/tmp/flick-pr5-combined-no-default.log`. These are test runs, not a desktop session.
- **Integrated lint/format/build:** `cargo clippy --offline --locked --all-targets -- -D warnings` passed (9.51 s); the no-default-features variant passed (4.24 s). `cargo fmt --all -- --check` and `cargo fmt --manifest-path tests/playback_actor_backend/Cargo.toml -- --check` passed. `cargo build --offline --locked --bin flick` passed (0.78 s). These cover the final combined source with pinned Rust 1.99.0; the build alone makes no GUI or playback claim. Commands/results are retained in `performance-implementation-2026-10-25/final-checks-r6.json`.
- **Saved-sidecar identity regression, private backend:** exact parent-applied `src/torrent.rs` SHA-256 `044e5283c198066a39b201559d3a44a1904db18616a73b06759739a623c2be59`. Candidate **17 unit + 3 external tests passed**; strict Clippy and rustfmt passed. Distinct-package baseline countercheck passed the ordinary partial-restore and malformed-session controls but failed the byte-preservation regression as expected (exit 101). Commands: `CARGO_NET_OFFLINE=true CARGO_TARGET_DIR=/tmp/flick-coderabbit-recovery-20261025/target cargo test --offline --manifest-path /tmp/flick-coderabbit-startup-20261025/candidate/Cargo.toml --lib --test startup_guard -- --nocapture`; same manifest/target with `cargo clippy --offline --lib --tests -- -D warnings`; `rustfmt --edition 2024 --check /tmp/flick-coderabbit-startup-20261025/candidate/src/torrent.rs`. Logs `candidate-tests-isolated.log`, `candidate-clippy.log`, and `baseline-regression-isolated.log` in that private folder. Two failed attempts retain exact saved JSON, bad sidecar and unselected partial bytes; matching repair restores the owner. No playback was performed.
- **UI method checks, private mocks:** `/tmp/flick-coderabbit-ui-r_fdhn51/make-focused-check.py` extracted actual helper/Resolve/Delete/admission methods with mocked GPUI/store/worker/service boundaries. `rustc --edition 2024 --test /tmp/flick-coderabbit-ui-r_fdhn51/focused.rs -o /tmp/flick-coderabbit-ui-r_fdhn51/focused-tests` and `focused-tests --test-threads=1` passed **11**. Candidate rustfmt, patch round-trip and pinned GPUI 0.2.2 deferred-callback signature/effect ordering inspection passed. These are mock-boundary checks, not GPUI runtime or interactive playback.
- **Reproducer and evidence checks:** `python3 docs/performance-audit-2026-10-25/reproduce.py --help`, invalid-run argument cases, syntax parsing and `--prepare-only` passed. All **36** exported audited inputs match `git show 71587ecac24801d0d1eb3d67fe6dec9451034931:path`; manifest/harness paths use those exact archived inputs. A generated empty repository fails clearly when the audited commit is unavailable, without fetching. Preparation builds no binary and runs no benchmark. Three JSON evidence files differ only in nine `<repo>/` path substitutions; all measurements/hashes remain unchanged. Detailed private handoff `.flick-test/performance-implementation/coderabbit-docs.md`.

- **Actual GUI palette Quit:** final debug binary SHA-256 `806fb326dfbfb00c726984d2cfe6daa7fabe5003211f5f818124798887b77190`, task-owned Xvfb/Openbox/Lavapipe with null audio and isolated generated local state. Focused the window, opened Ctrl+K, typed `quit`, inspected the visible Quit Flick row and clicked it. Process exited **0**, no entity-reentry panic, observed within 1.11 s; owned display/supervisor exited. The first setup attempt submitted the default online-search row instead of Quit and did not test shutdown; the corrected screenshot-selected command is the recorded result. Discovery was disabled and no peer connection occurred. Evidence `palette-quit-r6.json` and `palette-quit-r6.png`. This is a GUI shutdown check, not a new interactive playback or native Windows/macOS test.

Recovery UX remains deferred: Retry does not repair corrupt metadata. Dropping `session.json` alone is unsafe for retained partial files. The preflight protects saved identity before engine admission under Flick's advisory lock; an uncooperative external writer replacing metadata afterward remains a TOCTOU limitation. No claim of native Windows/macOS interactive execution follows from these Linux tests or binding checks.

### PR #5: Claude round 6 independent review

[Round 6](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/claude-review-r6.md) approves the combined changes with **no Blocking, High or Medium findings**. All 50 frozen hashes matched through 17:38:32 UTC; rebase changed no source bytes. Its approval excludes the later round 7 test-only candidates and native Windows/macOS desktop CI.

Executed independently in `/tmp/flick-claude-r6-review/`, private copies/targets, pinned Rust 1.99.0, generated fixtures, discovery disabled and only explicit loopback peers:

- `cd /tmp/flick-claude-r6-review/candidate && cargo test --offline --locked --no-default-features --lib -- --test-threads=2`: **79 passed, one ignored**, 51.59 s, including all 17 torrent tests. `cargo test --offline --locked --no-default-features --test transfers -- --test-threads=1`: **9 passed**, 34.65 s. Logs `logs/candidate-lib.log`, `logs/candidate-transfers.log`.
- Candidate backend probes `cargo test --offline --locked --no-default-features --lib torrent::tests::r6_probe -- --test-threads=1 --nocapture`: **3 passed**, covering byte-identical rejection of mismatched sidecars, oversized-metainfo admission followed by restart refusal, and empty-sidecar refusal. The guard-removed baseline reproduced identity replacement/absent-owner success and restored oversized metainfo in 101 ms. Both committed regressions fail on that baseline as expected (exit 101). Logs `logs/probe-candidate.log`, `logs/probe-guard-off.log`, `logs/guard-off-committed-regressions.log`.
- Mutation of cancellation to a no-op fails the existing first-read cancellation test with both 64 MiB and 64 GiB fixtures. The small debug fixture continued hashing 3.18 s against a two-second deadline, so its Windows detection has a timing margin. Logs `logs/mutant-*.log`.
- Audit preparation exports all 36 original inputs byte-for-byte. In the archived toolchain directory, `cargo metadata --offline --locked` and `cargo check --offline --locked --manifest-path /tmp/flick-performance-audit-jhkb6s3l/Cargo.toml --bin flick-perf-audit` pass (3 min 39 s type-check). This builds no release benchmark and reruns no timing measurement. Log `logs/audit-reproducer-check.log`.
- Exactly nine prefix-only evidence changes, changed Rust formatting and Python syntax checks pass. Independent source manifest checks pass at start/end.

These are backend tests, probes, static review and type checks. Claude ran no desktop build, GUI, interactive playback or native Windows/macOS test, and inspected rather than reran the root's 244/88 Linux suites and palette Quit evidence.

**R6-L1 accepted low limit:** preflight caps saved sidecars at 16 MiB, while magnet/share admission can accept larger valid metainfo (independently reproduced with 16,859,214 bytes). On restart this refuses all transfers while preserving ownership/media; Retry and matching authoritative metainfo do not repair the size mismatch. Aligning admission/restoration bounds is a follow-up. This documents the review's pre-merge condition without a source change. Empty/unreadable/malformed sidecars now fail closed. **R6-L2:** a later async resolution error can replace a batch import's admission count.

**Platform CI at `8bec302`:** core/transfer jobs without desktop pass on Linux, Windows and macOS. Windows desktop compiles/lints, then five tests fail; macOS desktop has nine test failures. Canonical-path aliases, deterministic replacement identity and writable timestamp fixtures are being corrected in round 7. Candidate checks alone are not native CI success. Windows creation-time collisions/tunneling remain a limit. On macOS, canonical FSEvents can miss raw-alias record keys, including paths from direct HTTPS/archive.org downloads; focus reconciliation rescans at most once per five seconds. Normal picker/folder imports, yt-dlp and torrents canonicalize paths.

### PR #5: Claude round 7 and platform-test integration

[Round 7](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/claude-review-r7.md) approves both exact private test candidates with **no Blocking, High or Medium findings**. Round 6 separately approves the application changes. Both reviews checked all 50 R6 frozen inputs at start/end; R7's final check was 17:54:37 UTC. Both patches then applied exactly, and all 50 entries of `review-r7-candidate-hashes.json` matched. No production prefix changed: SHA-256 `63b487acb35ad50c689d7c42c390f88591adfd38711664bca9ea2c5e207efaac` for filesystem and `c4f6563bc52572867b8af30c4ef59a17bd9b28f40c316dda87497c26c7b3eb59` for services. The private handoff's earlier filesystem prefix label actually contained its whole-file hash; these are the verified prefix values.

Implementation workers' private checks: filesystem baseline/candidate **37/37 each**, two Unix alias diagnostics, Linux and Windows-GNU strict Clippy, Windows test type-check and rustfmt pass. Service ordinary baseline **3 pass**; fixture-only alias baseline reproduces **exactly three failures**; candidate **19 pass** and strict Clippy/rustfmt pass. Commands and logs remain in `/tmp/flick-pr5-platform-files-werdps52` and `/tmp/flick-pr5-windows-services-8bec302-d8a5i3hn`, summarized in the review responses.

Independent Claude checks in `/tmp/flick-r7-review-ov6Tv0WE`, private copies/targets, offline and generated files only:

- Services on pinned **1.99.0** and again **1.99.1**: `CARGO_TARGET_DIR=…/target-services-1990 CARGO_NET_OFFLINE=true FLICK_LOCAL_TRANSFERS=1 cargo +1.99.0 test --offline --locked --manifest-path …/services/Cargo.toml --bin windows-services-candidate services:: -- --test-threads=1`: **19 pass**. The alias-baseline binary fails exactly the three expected tests; unchanged baseline passes those three. Candidate strict Clippy passes. Transfer sessions use explicit loopback peers, no public trackers/DHT.
- Filesystem pinned 1.99.0: `CARGO_TARGET_DIR=…/target-files CARGO_NET_OFFLINE=true cargo test --offline --locked --manifest-path …/files-candidate/Cargo.toml --lib library_files::tests:: -- --test-threads=1`: **37 pass**, and unchanged baseline **37 pass**. All **22 shared-fixture tests** pass with `TMPDIR` through a symlink. Linux strict Clippy, Windows-GNU tests type-check/strict Clippy and rustfmt pass.
- Private patch application reproduces both exact candidate hashes; no assertion was removed, weakened, skipped or given a longer timeout. No native Windows/macOS execution, MSVC build, desktop build or playback was performed by either reviewer or these workers.

**Integrated final Linux source:** `cargo test --offline --locked --all-targets` passes **244** (79 core + 156 desktop units + 9 local transfers), 13 ignored, with both patches applied. `cargo clippy --offline --locked --all-targets -- -D warnings` and `cargo fmt --all -- --check` pass. Exact commands, elapsed times and logs: `performance-implementation-2026-10-25/final-checks-r7.json`. All 50 expected candidate hashes match after those checks. No default-free application inputs changed; its earlier 88-test/lint run remains the recorded check, with native CI rerunning it. These changes are test-only and add no new playback claim.

**Validation boundaries (R7-L1/L3):** canonical Windows fixture paths are verbatim `\\?\C:\…` and now exercise 21 tests. Previously passing assertions can expose production issues with those real import paths; reverting the fixture would hide them. The Windows replacement fixture forces a distinct creation time after rename; a passing test does not prove automatic detection of all replacements. Native CI reruns remain required before merge.

### PR #5: final readiness feedback and documentation follow-up

CodeRabbit's second pass requested revision-specific platform evidence, readable measurement spacing, and quiet `Load` requests after terminal transfer startup failure. The table now labels historical revisions; earlier macOS playback/CoreAudio observations remain explicitly pre-PR evidence, not validation of this PR's final source. Measurement spacing changes preserve every numeric value; `1k` → `1,000 entries` and `supervisor143` → `supervisor status 143` are wording clarifications.

`629446b` native CI: core/transfer jobs pass on Linux, Windows and macOS; Linux/macOS desktop and macOS packaging pass. The Windows push desktop job passes, while the PR desktop job fails only `replaced_parent_or_mount_keeps_missing_file_unavailable`, at the first replaced-parent `Unavailable` assertion. This leaves the documented Windows creation-time collision limitation exposed by a nondeterministic fixture. Native success/failure links and check metadata are retained in [ci-629446b.json](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/ci-629446b.json); the failing log is `/tmp/flick-pr5-windows-629446b-clean.log`. These checks reached the assertions hidden behind the earlier failures, including explicit repeat admission and writable timestamp behavior. The Windows media replacement case uses an identity-distinct fixture, not a guarantee of detecting every replacement. Native CI is unit/build evidence, not interactive playback.

Readiness regression: extended the existing corrupt-startup test with three `Load` requests, an explicit metadata request, and a FIFO deletion-reply fence. On the old branch it fails with “Load repeated the terminal startup state” (expected exit 101; `/tmp/flick-pr5-load-baseline-red.log`). With the fix, Load emits no repeated state/error and the explicit metadata request still receives its rejection. `cargo test --offline --locked --bin flick services::tests -- --test-threads=1`: **19 pass**, 20.63 seconds, generated fixtures/explicit loopback peers, no public trackers/DHT; `/tmp/flick-pr5-load-services-green.log`. No sleep is used to prove command ordering. This is a backend test, not GUI or playback.

**Final local follow-up checks:** after the quiet Load fix and identity-distinct parent fixture, `cargo test --offline --locked --all-targets` passes **244 Linux tests**, 13 ignored. Strict all-target Clippy, root formatting and debug desktop build pass. Exact elapsed times/logs are in `performance-implementation-2026-10-25/final-checks-r8.json`; all **51** R8 input hashes match afterward, including the pinned toolchain. Earlier no-default source inputs are unchanged. The extended corrupt-state regression remains within the existing test, so the count is unchanged.

The private Windows parent-fixture harness `/tmp/flick-pr5-windows-parent-ql1txn8r` passes its focused Linux test, Linux/Windows-GNU strict Clippy, Windows tests type-check and rustfmt. The actual recreated directory is opened with `FILE_WRITE_ATTRIBUTES` and `FILE_FLAG_BACKUP_SEMANTICS`, then gets a distinct creation time; the production identity limitation remains. No runtime Windows setter claim follows from cross-compilation. Source application matches candidate SHA-256 `8a5a5a508d7e2fdfcc4b7d675dbb4a55cb8e10b05e502cf11103c43cf88e595b`; its production prefix is unchanged. No test or absence guard was removed. [Round 8](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/claude-review-r8.md) approves the final source and updated native CI passes at application revision `e16c4e7` (record below).

### PR #5: final Claude approval and native CI evidence

[Round 8](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/claude-review-r8.md) approves the frozen final delta with **no Blocking, High or Medium findings**. All 51 source/Cargo/test/reproducer/toolchain hashes matched at start and end and equal committed application revision `e16c4e7`. Final updates after that review are documentation only.

Executed independently on pinned Rust 1.99.0, offline/private targets under `/tmp/claude-r8-review-Ex15Dfag`, generated fixtures only, no playback/network/public trackers/DHT:

- Services: `CARGO_TARGET_DIR=…/services/target CARGO_NET_OFFLINE=true FLICK_LOCAL_TRANSFERS=1 cargo +1.99.0 test --offline --locked --manifest-path …/services/Cargo.toml --bin r8-load-candidate -- --exact services::tests::invalid_saved_ownership_stays_unknown_and_startup_failure_replies --test-threads=1` passes. Baseline with the production hunk reverted fails as expected. Repeats: **25/25 green, 10/10 baseline red**. An over-suppression mutant also ignoring Resolve fails with “Explicit metadata request was not rejected.” Candidate strict Clippy passes. Logs `services-checks.log`, `mutant-resolve.log`.
- Parent fixture: `cargo +1.99.0 test --offline --locked --manifest-path …/files/Cargo.toml --lib library_files::tests::replaced_parent_or_mount_keeps_missing_file_unavailable -- --exact --test-threads=1`: **one passes**. Windows-GNU tests type-check, Linux/Windows-GNU strict Clippy and rustfmt pass. A deliberate Windows-only type error fails the Windows check and passes Linux, confirming the block is compiled. Logs `files-checks.log`, `mutant-wingnu.log`, `mutant-linux.log`.
- Static control-flow/UI/API review and scripted numeric/spacing comparisons pass. Root's final 244-test/lint/fmt/build results were inspected, not independently rerun. No reviewer desktop build, GUI, native Windows/macOS execution or interactive playback was claimed.

**Native CI on final application revision `e16c4e7`:** all **15 GitHub status entries** pass, including both workflow copies of Linux/Windows/macOS desktop and no-desktop core/transfer jobs, both macOS package jobs, and CodeRabbit. [Durable job/result record](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-implementation-2026-10-25/ci-e16c4e7.json). This is the first native Windows execution of the new directory timestamp setter and its identity precondition. It passes with the deliberately identity-distinct fixture; the production creation-time collision limitation remains. These CI builds/tests do not establish native interactive playback.

R8-L1 clarification: startup still emits Unavailable followed by a raw error, as before. The quiet Load fix prevents subsequent Downloads visits from replacing the current notice with that raw error; it does not change initial notice ordering or the availability-driven Retry button. After dismissal, a reason may be absent until Retry; this is an accepted optional UI improvement.

### Whole-application performance audit on 2026-10-25

The user requested a report before application changes, a whole-app performance audit with a 10× ambition, consultation with Claude, and investigation of library entries remaining after files are deleted externally plus a missing Delete button. The [report](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-audit-2026-10-25/report.html), [findings](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-audit-2026-10-25/findings.json), [raw measurements](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-audit-2026-10-25/measurements.json), [benchmark harness](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-audit-2026-10-25/harness.rs), and [reproducer](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-audit-2026-10-25/reproduce.py) record the result. No application behavior was changed.

Audited revision: `71587ecac24801d0d1eb3d67fe6dec9451034931`. Environment: Ubuntu 24.04.5 x86_64, four vCPUs, Rust 1.99.0, GPUI 0.2.2, libmpv 0.37.0, FFmpeg 6.1.1. The VM had unrelated CPU activity; the final helper runs started/ended around 9.1–9.2 one-minute load on four CPUs. These are diagnostic measurements under contention, not idle-machine release acceptance.

Executed checks and observations:

- **Ordinary backend/unit/integration tests:** `cargo test --locked --all-targets` passed: 45 library tests, 48 desktop-binary unit tests, and 9 transfer integration tests, for **102 passing and 11 opt-in tests ignored**. Transfer execution used generated local fixtures and explicit local peers without public trackers/DHT. Desktop-binary unit tests do not establish interactive playback.
- **Native playback backend:** generated a local 12-second 1280×720/30 fps H.264/AAC clip using `bash scripts/make-test-video.sh /tmp/flick-performance-audit-8yb855uf/fixture.mp4`. `FLICK_AUDIO=null FLICK_TEST_VIDEO=/tmp/flick-performance-audit-8yb855uf/fixture.mp4 target/debug/deps/flick-1721ea9edcbbdac7 playback::tests::real_playback --ignored --nocapture` passed, one test. This uses the test binary built by the ordinary test pass; it does not open a desktop window.
- **Desktop build:** `cargo build --locked --bin flick` passed in the debug profile. The release builds in this audit built the separate desktop-linked helper, **not a release Flick application**. The upstream `proc-macro-error2` future-compatibility notice remains.
- **Interactive desktop:** ran the existing debug Flick binary in a task-owned Xvfb/Openbox session, with Mesa Lavapipe, GNOME dark style, null audio, isolated settings/data/download directories, and `FLICK_LOCAL_TRANSFERS=1`. A generated video was displayed in the library. Deleting that file from disk left its card visible after navigating to All Videos; right-click showed Play, Show in Folder and Mark as Watched, with no Delete action. Restored the generated hard link, opened playback, observed the colored test-pattern frame, clicked Library/Back to All Videos, then quit with Ctrl+Q; app exit code was zero. No public transfer was started. Captures: [before deletion](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-audit-2026-10-25/before-deletion.png), [after deletion](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-audit-2026-10-25/after-deletion.png), [context menu](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-audit-2026-10-25/context-menu.png), [player](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-audit-2026-10-25/playing.png), and [Back](https://github.com/MohtashamMurshid/flick/blob/907e5ee2e2c34469845330ff46e97fb14890f8b6/docs/performance-audit-2026-10-25/back-to-library.png). This small session does not measure Back-to-paint latency, large-library interaction, PiP CPU, audible output/sync or real GPU performance.
- **Desktop setup failures:** an initial launch supervisor ended before interaction, and a subsequent Xvfb setup reset after its display-fd reader closed, leaving the app unable to initialize X11 (exit 101). Keeping the supervisor/reader alive and using `-noreset` produced the successful session above. Task-owned app/window-manager/display processes were cleaned up.
- **Source-helper performance experiment:** `python3 docs/performance-audit-2026-10-25/reproduce.py --runs 3` completed end to end. It creates a temporary Cargo manifest using the repository's dependencies/lockfile and actual Store/Player modules, builds at release opt-level 3 with bin LTO disabled (`cargo rustc --locked --release ... -- -C lto=off`), generates local media, and runs three independent helper invocations. No desktop window or transfer session is opened by this helper. The first exploratory 100/1k/5k/10k run was intentionally interrupted after emitting 100/1k results because the quadratic work made the larger sweep excessive; those partial results are excluded from the retained final measurements.
- **Deletion persistence experiment:** in each final invocation, a generated file was recorded in library/history and then unlinked. Save/reload retained one library entry despite the file being absent. Clearing only the library and saving also reintroduced one entry from history. These reproduce the model behavior in addition to the interactive stale-card observation.
- **Claude consultation:** two T3-owned read-only reviews with Claude Opus 5.5 completed, first for playback exit and then for all subsystems/deletion. Claude made no edits and ran no builds, tests or playback. The primary agent checked the relevant source/dependency claims and performed the checks above.

- **Report/artifact validation:** T3 `html_preview` and `preview_open` were unavailable: "This host blocks the sandbox T3's browser runs in (AppArmor on Ubuntu 23.10+)." A first full-Chromium CLI attempt timed out after 30 seconds. A dedicated local Chrome headless-shell fallback rendered the self-contained report successfully. At 728 px and 390 px widths, checks passed for both library-size selector states, all 12 findings, and no horizontal overflow; the desktop screenshot was inspected. The final report retained the same checks after theme-variable/number-format adjustments. Python AST parsing, JSON/result completeness, the three deletion-reproduction outputs and `git diff --check` also passed.

The final helper uses 100 and 1,000 generated local-file records, with equally sized history, about two thirds at an eligible resume position, cached poster path records, and no torrent identities. Each operation has an unmeasured warmup. There are nine timed save/filter/show-group rounds and five metadata/continue-watching/indexed rounds per invocation. The metadata model follows the current duration/resume/watched/poster branches using actual Store methods but omits formatting, GPUI tree/text/image work, GPU upload and visible presentation. Its temporary indexed counterpart rebuilds path/history indexes inside each round. Assertions check resume/watched/poster equivalence for every fixture entry; this is not a general production implementation of torrent/history/UI semantics.

Range of the three per-invocation medians:

| Helper operation | 100 records | 1,000 records |
| --- | --- | --- |
| Full settings save, including clone/sanitize/JSON/fsync/rename | 2.70–5.74 ms | 13.07–13.32 ms |
| Sort plus Unwatched filtering | 2.65–7.29 ms | 280.13–355.18 ms |
| Modeled per-card metadata batch, without GPUI/formatting | 4.65–14.84 ms | 552.86–697.14 ms |
| Continue Watching scan | 1.88–2.37 ms | 206.14–241.25 ms |
| Group Shows | 0.056–0.060 ms | 0.519–0.597 ms |
| Indexed metadata prototype including index construction | 0.081–0.095 ms | 0.810–0.989 ms |

The native helper initializes a separate Player, uses its background render thread at a 1920×1080 target, and consumes generated software frames. Across the three runs, player initialization was 153.81–333.72 ms and load-to-first-frame-received was 171.42–456.21 ms; neither is visible display scanout or app-launch latency. Playing snapshot medians were 0.119–0.124 ms; paused snapshot medians were 0.110–0.126 ms. A batch of two pause property updates and two snapshots had medians 0.303–0.347 ms. Native hardware-decoder status was unavailable/none. The current snapshot makes **13** native property reads; the initial Claude review estimated about 14.

The measurements support investigating indexing/virtualization before claiming that fsync alone explains Back. They establish a large isolated lookup opportunity, not a shipped whole-app speedup. The report also covers PiP invalidation, unbounded frame delivery, idle scans/saves, startup gating, scrubbing, poster/preview caches, HTTP resume rereads, transfer snapshot work and shutdown cancellation. Do not disable torrent rechecks/verified-piece reads or reduce default presentation resolution to create a favorable result.

Pending: application implementation; direct Back-to-first-paint spans and actual UI timing at large sizes; sustained CPU/RSS/cache/idle/power measurements; device-specific native GPU/4K performance; download throughput and multi-GB restart profiling; audible synchronization; and macOS/Windows acceptance. No new sustained 4K or external-network performance result is claimed.
### macOS launch of the command center branch on 2026-10-25

At `71587ec`, pull request #4's head, the same macOS setup built the debug desktop binary with `cargo build --locked --bin flick`. Formatting, Clippy, and tests were not run. The binary replaced the one in the development `Flick Preview.app` bundle and was launched with the user's existing settings and `RUST_LOG=flick=debug`. About 15 seconds later the process was still running, its log had no warnings or errors, and no crash report had appeared. A capture of the Flick window alone showed the macOS-style Home page: the search field read "Search or find videos" with a ⌘K hint, and both videos in `~/Downloads` showed posters with a 1080p badge and their time left. A library entry for a torrent download whose file no longer exists kept its placeholder, and the debug log reported "No such file or directory" for it. The plan was to send ⌘K through System Events, but only if Flick was frontmost. Activation left T3 Code in front, so no keystroke was sent. The command center, ⌘Q, the app menu, link suggestions, and title-bar double-click were not exercised on macOS.

### macOS launch of the pull request #3 merge on 2026-10-25

At `bb8084f` on the native Apple Silicon macOS 27.2 setup (pinned Rust 1.99.0, Xcode, Homebrew mpv 0.41.0), `cargo build --locked --bin flick` produced the debug desktop binary. Formatting, Clippy, tests, the opt-in libmpv tests, and the packaging script were not run. The binary was copied into the ignored development `Flick Preview.app` bundle and launched with the user's existing settings. About 15 seconds later the process was still running and no crash report had appeared. One screen capture showed the macOS-style Home page: the Library sidebar with Home, All Videos, Shows, and History, Downloads under Transfers, Continue Watching and Recently Added with existing history, and a macOS prompt asking to let `Flick Preview` access the Downloads folder, left for the user to answer. Playback, audio, downloads, and the other pages and styles were not observed.

Both library videos are in `~/Downloads`, and their cards showed placeholders instead of posters. During the first session, which ran about eight minutes, no poster cache folder was created. The bundle was then quit and relaunched with `RUST_LOG=flick=debug`, and no prompt was observed this time. Within two seconds the poster worker wrote both PNGs to `~/Library/Caches/app.Flick.Flick/thumbnails/`, and the library recorded each video's duration and size (1920×1080 and 1080×1920). The first session's poster error was not captured because it is logged only at debug level. The likely cause is that the first attempt ran before Downloads access was granted. A failed poster is not requested again until the next launch, so granting access during a session does not bring the poster back. Afterward the user opened `company-annoucment.mp4`. The debug log showed VideoToolbox decoding (`videotoolbox-copy`) and about 30 presented frames per second with no dropped frames over 15 seconds. That playback was seen only in the log, not on screen, and audio was not checked.

### Windows listen-port failure in CI on 2026-10-25

Pull request #3 ran CI twice at `051da49`. In the `pull_request` run, the `Transfers without desktop / windows-latest` job failed `torrent::tests::public_port_is_persisted_reused_and_replaced_when_busy` with "Probe transfer UDP listen address: An attempt was made to access a socket in a way forbidden by its access permissions (os error 10013)". The same job passed in the `push` run. Windows refuses ports in its excluded ranges, which Hyper-V and WinNAT reserve inside 49152–65535, with that access error instead of "address in use". TCP and UDP ranges differ, so a random port could pass the TCP probe and fail the UDP one. The test exposed a real defect: public desktop sessions on Windows could fail to start whenever the saved or random port fell in a reserved range.

The fix treats a refused bind like a busy one, both when probing ports and when librqbit's own bind fails at startup, so Flick moves to another port. The new `torrent::tests::refused_ports_are_replaced_like_busy_ones` uses port 1, which unprivileged Linux processes cannot bind, as the stand-in for a reserved port. The test returns early where that bind succeeds. With the fix reverted, it failed on this VM with "Permission denied (os error 13)"; with the fix, it passed.

On Linux (Ubuntu 24.04.5, Rust 1.99.0): `cargo fmt --check`, strict Clippy with and without default features, and `cargo test` all passed: 44 library tests, 48 desktop tests and 9 local transfer tests, with 11 ignored. No desktop playback was run. After the push, both `Transfers without desktop / windows-latest` runs passed at `1896f19`.

### Quit, title-bar double-click, and the command center on 2026-10-25

Items 33–37 in the plan. Checked on Linux (Ubuntu 24.04.5, Rust 1.99.0, debug build) under Xvfb with Openbox and Lavapipe, `FLICK_AUDIO=null`, and the earlier test library. Not run on macOS or Windows, so the macOS app menu, ⌘ keys, and the macOS title-bar double-click preference are unverified there.

- **Quit:** Ctrl+Q closed Flick about 0.4 seconds after the key press, with no panic in the log, and `settings.json` was rewritten during the quit.
- **Double-click:** in the title bar's search field, it left the window at 1100×740. On empty title-bar space it still maximized the window, to 1600×979.
- **Command center:** Ctrl+K opened it over the library and over a playing video. With nothing typed, it listed Continue Watching and commands, with player commands first during playback. Typing "night" listed two library matches and "Search online". The arrow keys moved the selection, and the footer changed to the selected row's action. Escape, a click outside the panel, and Ctrl+K each closed it. The panel is centered in the window with a fixed height: in a 1100×740 window it spanned the same 500 pixels, centered within 2 pixels, both empty and with results. Typing "harbor" and pressing Enter played `Harbor lights.mp4`. CodeRabbit found that keys typed into the command center over a playing video still reached the player, because its field was missing from the list of text fields. After the fix, typing `m f p 5` over a playing video went into the field. The video kept playing from 0:07 to 0:10 without muting, pausing, seeking, entering fullscreen, or opening picture in picture.
- **Links:** typed into the command center or the search field, `https://youtu.be/…` and `https://www.youtube.com/watch?v=…` were offered as "Download video from YouTube", and `https://x.com/…/status/…` as "Download video from X". The library sections were hidden while a link was typed. Neither link was downloaded, so no YouTube or X request was made. A link to a test clip on a loopback HTTP server, entered with Enter, opened Downloads. The system yt-dlp 2024.04.09 saved it, and `cmp` matched the source bytes.
- **Search field:** it shows "Ctrl+K" on Linux, which is ⌘K on macOS, until it is focused or holds text. The placeholder was shortened to "Search or find videos", which fits beside the hint; the old text was cut off even before the hint was added.

Automated checks: `cargo fmt --check`, strict Clippy with and without default features, and `cargo test` passed (45 library, 48 desktop and 9 local transfer tests; 11 ignored). New assertions cover site names for links, the reserved quit keys, and finished state for history saved before the flag existed.

### Pull request #3 review fixes on 2026-10-25

CodeRabbit reviewed `051da49` and left 12 comments and one nitpick. All were checked against the code and fixed:

- **Episodes:** Next and previous episode skipped to another copy of the same episode, such as a 720p and a 1080p file. They now step past copies, in both directions.
- **Watched state:** opening a video counted as watching it, so sampled episodes showed as watched and an in-progress video offered only "Mark as Unwatched". History and torrent records now carry a `finished` flag. It is set by Mark as Watched, or by stopping within the last 10 seconds after playing at least half. Watching again keeps it, Mark as Unwatched clears it, and torrent media follows its torrent's record, like the resume position. Sorting by last watched now builds its order once instead of searching history for every comparison.
- **Exit with posters queued:** closing Flick waited for the poster worker to finish every queued video. A closed queue still delivers what was sent, so the worker now checks a stop flag and quits after its current file.
- **Shortcuts:** rebinding accepted keys Flick handles before looking up shortcuts, so they never ran: Ctrl or ⌘ with O, K, comma or L, Escape with modifiers, and Tab with Alt. These are refused, and hand-edited settings that use them are unset. A test also checks that no default binding is reserved.
- **Subtitles:** the fallback folder applied only to permission errors, not read-only file systems, and it downloaded the subtitle a second time, using another download from the OpenSubtitles daily quota. `Client::download` now returns the subtitle in memory, and only saving is retried.
- **Transfers:** if the transfer runtime could not be created, local files stayed pending because no empty transfer list was sent. It is sent now.
- **Packaging test:** `packaging/macos/test-package-script.sh` used GNU `sed -i` and a `\n` replacement, which BSD `sed` on macOS handles differently. It now rewrites files with `grep -v` and `mv`, and joins lines with `paste`.
- **Documentation:** removed stale statements that streaming is unimplemented (README, `docs/TRANSFERS.md`, `docs/SHARING_PLAN.md`), limited the HTTPS resume claim to what is tested, described the conditional license and SBOM copies in `THIRD_PARTY_NOTICES.md`, and stopped claiming a Flick license for the picture-in-picture icon, since the project has none yet.

Checks on Linux: `cargo fmt --check`, strict Clippy with and without default features, and `cargo test` passed (44 library, 48 desktop and 9 local transfer tests; 11 ignored). New assertions cover duplicate episode copies, watched state through `remember`, Mark as Watched and Unwatched for local and torrent media, and the reserved keys. ShellCheck reported nothing, and the packaging test passed all 35 checks under GNU tools; it has not run with BSD tools. The exit-time poster fix, the read-only fallback and the runtime failure path have no automated test and were not exercised interactively. No desktop playback was run.

### macOS packaging script on 2026-10-24

Backlog item 25 adds `scripts/package-macos.sh`, hardened-runtime entitlements and an app icon in `packaging/macos/`, the `macos-package` CI job, and [Packaging for macOS](PACKAGING.md). All of it was written and checked on Linux, so **no macOS packaging result exists yet**. A real `Flick.app`, its relinked libraries, signatures, notarization, the DMG, Gatekeeper, and playback from the bundle are unverified. They need the CI job or a Mac. No Rust source changed, so no cargo checks were rerun, and no desktop build or interactive playback was attempted.

Environment: Ubuntu 24.04.5 x86_64, GNU bash 5.2.21, ShellCheck 0.9.0, Python 3.12.3 with PyYAML 6.0.1, and librsvg 2.58.0.

- `bash -n scripts/package-macos.sh` passed, and ShellCheck reported nothing for it or for `packaging/macos/test-package-script.sh`. The test script disables SC2016 and SC2012 for its `bash -c` assertions. Neither check ran under macOS's `/bin/bash` 3.2. The script avoids bash 4 features, and the CI job runs it with `/bin/bash`.
- `scripts/package-macos.sh --dry-run` printed the settings and plan, listed the macOS tools as missing, and created no output directory. Python's `plistlib` parsed the Info.plist it prints: bundle id `app.Flick.Flick`, version 0.1.0, `NSHighResolutionCapable`, and three document types. Both entitlements files parse. The minimum macOS shown is a placeholder; real packaging computes it from the binaries.
- These inputs were each refused with a specific message: an unknown option, a missing option value, a partial Apple ID credential set, two credential sets, notarization with an ad-hoc identity, an invalid build number, bundle id, or `--min-macos`, and a missing entitlements file. An existing `Flick.app` was refused without `--force` and only reported in a dry run. Packaging and `--verify` on Linux were refused.
- `bash packaging/macos/test-package-script.sh` passed 35 checks. It runs the real script against a fake Homebrew prefix of text "Mach-O" files, with stand-ins for `otool`, `install_name_tool`, `codesign`, `lipo`, `plutil`, `sips`, `iconutil`, `xattr`, `hdiutil`, `ditto`, and `brew`. It covered:
  - the closure walk through absolute, `@rpath`, `@loader_path`, weak, and framework dependencies, with Swift's OS rpath kept;
  - relinking to `@loader_path`, removal of duplicate build-prefix rpaths, and untouched originals;
  - the minimum macOS, license and SBOM collection with warnings, and GPL reporting;
  - signing order, DMG contents, `--verify` acceptance and rejection, `--force`, and a missing dependency that leaves no output.

  The stand-ins follow the documented `otool` output format; real Apple tools were not involved. The harness found one real defect, which was fixed: an `awk … exit` or `head -n 1` reader closed its pipe early, and under `pipefail` the writer's SIGPIPE stopped the script without a message.
- PyYAML parsed `.github/workflows/ci.yml`. The existing `transfers` and `validate` jobs are identical to the previous revision. actionlint was unavailable and not run, and **the new job has not run**.
- The documented formula versions, licenses, and build flags for mpv, FFmpeg, LuaJIT, and VapourSynth came from Homebrew's formula API and `homebrew-core` sources on this date. They were not observed in an installed keg.

### Link downloads on 2026-10-24

Backlog items 26 and 31 add downloads from pasted web links. `src/fetch.rs` has no GPUI dependency and is separate from the torrent session. It runs yt-dlp as a separate process for video pages, downloads direct HTTPS files, and lists Internet Archive items from archive.org's metadata API. `src/services.rs` runs these jobs on the existing background runtime without starting the torrent session, and `src/fetch_ui.rs` shows them on the Downloads page. Internet Archive search results now download over HTTPS instead of through the Archive's torrent. librqbit 9.0.1 is still the newest crates.io release, and its metainfo parser has no web seed (`url-list`) support.

Environment: Ubuntu 24.04.5 x86_64, Rust 1.99.0, system yt-dlp 2024.04.09 at `/usr/bin/yt-dlp`, FFmpeg 6.1.1, libmpv 0.37.0, and Xvfb with Openbox and Mesa Lavapipe, using null audio.

Automated checks, all passing:

- `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets -- -D warnings`, and `cargo clippy --locked --no-default-features --all-targets -- -D warnings`. The upstream `proc-macro-error2` future-compatibility notice remains.
- `cargo test --locked --all-targets` passes 55 tests: 34 library, 18 desktop, and 3 transfer integration tests. Five tests are ignored by default: the four libmpv tests and one opt-in yt-dlp test. `cargo test --locked --no-default-features --all-targets` passes 37, with the same yt-dlp test ignored.
- The `--no-default-features` normal dependency tree still contains no GPUI, Blade graphics, Cocoa, Metal, or winit.
- The 28 new tests use no Internet access. A generated `/bin/sh` stand-in for yt-dlp reports progress, a title, and a saved file; fails with exit code 1; exits without saving; reports a file outside the destination; or sleeps after starting a background child. The tests check the argument list, with `--` immediately before the URL, and the removal of partial files after failure. Cancellation must stop the stand-in's whole process group: a mutation that disabled the process group made the test fail. Further tests cover a missing program, discovery through `FLICK_YTDLP`, `PATH`, and extra folders, progress and print parsing, rejected schemes and credentials, and safe file names. Plain-HTTP loopback servers cover resuming after a dropped connection with `Range` and `If-Range`, resuming or restarting an existing part file, checksum failures, never overwriting an unrelated file, reusing an identical copy, cancellation, HTTP refusals, refusing a concurrent download of the same file, and HTML answers. A page at a video-like address falls back to yt-dlp. Archive tests parse a metadata fixture and select files from it. The services test checks that link downloads run and cancel while the torrent session cannot start. The stand-in tests are Unix-only.
- `cargo test --locked --no-default-features --lib installed_ytdlp -- --ignored` passes with the system yt-dlp and FFmpeg, using only a loopback server. A throttled download was cancelled, which left no files or temporary folder, and a second download saved byte-identical content.

The HTTPS client itself, with TLS and `https_only`, is covered only by the manual checks below. No automated test uses a TLS server.

Manual Internet checks, run with the `flick-fetch` diagnostic into temporary folders:

- **Internet Archive over HTTPS.** [`Nabisco_2`](https://archive.org/details/Nabisco_2) is a public-domain Prelinger item. Its listing preselected the two originals: an MPEG-2 file and a HiRes MPEG-4. The three archive.org derivatives were listed but not selected. The first `get` was killed externally after saving and verifying the first file, leaving an empty part file for the second. The cause was not determined; the shell running it was terminated, and Flick logged no error. Running `get` again reused the verified first file without downloading it, completed the second, and removed the part file. Both SHA-1s matched archive.org's metadata (`d723d45d…` and `58a234df…`), and FFmpeg decoded both as about 10.5 seconds of video with audio.
- **YouTube.** With the system yt-dlp 2024.04.09, YouTube's API answered `HTTP Error 400: Bad Request` ("Precondition check failed"). yt-dlp then reported `[youtube] aqz-KE-bpKQ: Requested format is not available`. Flick showed that error unchanged, and the folder stayed empty. The official yt-dlp 2026.10.21 standalone release was then downloaded into a new temporary folder and selected with `FLICK_YTDLP`. With it, the Blender Foundation's CC BY [Big Buck Bunny 60fps 4K](https://www.youtube.com/watch?v=aqz-KE-bpKQ) downloaded and merged into one 722,512,905-byte WebM: AV1 3840×2160 with Opus audio, 634.6 seconds. A second run was interrupted with SIGINT at 184 MB of 712 MB. It reported `Cancelled`, left the folder empty, and left no yt-dlp or FFmpeg process. YouTube did not block this host.
- **Wikimedia Commons.** The public-domain NASA clip [`NASA Probe Sparrow Motion.webm`](https://commons.wikimedia.org/wiki/File:NASA_Probe_Sparrow_Motion.webm) exposed a bug. Its page address ends in `.webm`, so the first build saved the 97 KB HTML page as a video. Direct downloads now refuse HTML answers, and a pasted link then falls back to yt-dlp. After the fix, the system yt-dlp received `HTTP Error 403: Forbidden` from Wikimedia, and Flick showed that error. yt-dlp 2026.10.21 downloaded the clip: VP9 1280×720, 4.2 seconds.
- **X** was not tried, because no suitable public-domain post was at hand.

Interactive desktop checks, using the debug build under a separate Xvfb display with temporary settings and download folders. Video-page downloads came from a loopback HTTP server that served generated 12-second clips, with one path throttled. The Archive check used the public Internet, and the search also queried TPB and YTS. No torrent content was downloaded. The following were observed:

- The welcome page shows **Paste Link**. The GNOME Downloads header shows the same action as an icon; its label was not inspected.
- Typing a loopback page URL in search and pressing Enter cleared the field and opened Downloads. The **Link Downloads** row showed yt-dlp's title, a progress bar, the size, speed, and time remaining, and the sidebar badge counted the download.
- The cancel button's tooltip read "Cancel download". Cancelling removed the row and the badge. It left nothing in the download folder, including the hidden temporary folder, and no yt-dlp process remained.
- With the address copied to the clipboard from Flick's own search field, **Paste Link** downloaded the clip. Play opened it in the player. About three seconds later, the test pattern's timestamp read 2.33 seconds. The video then appeared under Recently Added.
- A 404 page showed yt-dlp's error in the row. After the file was added to the loopback server, **Try Again** downloaded it. With `FLICK_YTDLP` set to a missing path, the row showed "FLICK_YTDLP is set to …, which is not a file."
- Searching "Nabisco Bumper" returned the Internet Archive item, labelled "Downloads over HTTPS · choose files first". Download opened a file chooser with formats, sizes, the original-file defaults, and the destination. Changing the selection updated the total. Download Selected showed "File 1 of 2", saved both files into a `Nabisco Bumper` folder with matching SHA-1s, and added them to the library. Play showed the film.
- Entering `https://archive.org/details/Nabisco_2` in search and choosing Download Selected downloaded the default originals. The MPEG-2 file was fetched. The identical HiRes MPEG-4 already on disk was reused instead of being copied under a numbered name. The row named the `Nabisco Bumper` folder.
- Closing the window during a throttled yt-dlp download exited Flick within half a second. The hidden temporary folder was removed, and no yt-dlp process remained.

Two problems found during this pass were fixed and rechecked in the GUI. The retry icon showed a "10" seek glyph and is now a **Try Again** button. A multi-file row named the parent folder instead of the item folder.

[Link download in progress](screenshots/flick-gnome-light-link-download.png) and [the Internet Archive file chooser](screenshots/flick-gnome-light-archive-files.png).

`review-backlog` at `0874128` was then merged into this branch. That work added keyboard access, text scaling, Shows, and the transfer-reliability changes. Link rows and the Archive chooser now use scaled text, and Archive file rows join the Tab order like torrent file rows.

On the merged tree, these checks pass: formatting, both strict Clippy runs, and the dependency isolation check. `cargo test --locked --all-targets` passes 78 tests: 39 library, 35 desktop, and 4 transfer integration. Six are ignored: five libmpv tests and the yt-dlp test. `--no-default-features` passes 43, with one ignored. The opt-in yt-dlp loopback test also passes.

A short GUI check of the merged build used loopback media and one archive.org listing, and showed the following:

- A link download completed.
- Tab reached **Paste Link**, whose tooltip read "Paste Link", then Share Files…, then the row's Play and remove buttons. The remove button's tooltip read "Remove from list · keep files".
- Enter on the remove button removed the row and kept the file.
- Tab moved a focus ring through the Archive chooser's file rows, and Space toggled the focused file.

Not verified:

- **macOS and Windows.** In particular, on Windows the yt-dlp console window is suppressed with `CREATE_NO_WINDOW`, and cancellation ends the process tree with `taskkill /T`. Neither was compiled or run in this session; Windows CI has not run them.
- **Downloads on other sites.** X downloads, playlist addresses, and sites that require signing in were not tried.
- **Edge cases.** A full disk and resuming an HTTPS download after a real crash, beyond the one external interruption above, are untested.

All downloaded media, generated clips, and the downloaded yt-dlp release were deleted after these checks.
### Watching while downloading on 2026-10-24

This covers backlog item 23 and stage 4 in [PLAN.md](PLAN.md), on the same Ubuntu VM and Xvfb session.

Automated checks: `cargo test --locked --all-targets` and `--no-default-features` pass, including the new local-peer test `streams_read_verified_bytes_while_downloading`. A 12 MiB generated file is shared over loopback and downloaded at 512 KiB/s. While it downloads, the stream returns exactly the source's first 200,000 bytes. A seek 50,000 bytes before the end then returns the source's final bytes before the download completes, which shows the tail was fetched ahead of the middle. With the download paused, a read blocked in the middle of the file ends when cancelled, and later reads fail. The opt-in `real_custom_protocol_streams_play` test plays the 720p fixture through a registered libmpv protocol, seeks to 8 s, and reports an unknown stream as a load error.

Interactive check: `flick-transfer share` seeded a generated 60-second 1280×720 H.264/AAC file (20.6 MB) on 127.0.0.1:47123. Its MP4 index (`moov`) is at the end of the file, at byte 21,535,740 of 21,601,163. A fresh Flick session used `FLICK_LOCAL_TRANSFERS=1`, `FLICK_INITIAL_PEERS=127.0.0.1:47123`, and `FLICK_DOWNLOAD_LIMIT=300000`. Pasting the magnet in search resolved the file. Download Selected started it, and at 0 KB of 20.6 MB at 285 KB/s the row offered Watch Now. Watch Now showed the first frame after 549 ms. Pressing 9 to seek to 0:54 showed "Buffering…" over the previous frame, and 14 seconds later playback had reached the end at 0:59.97. An earlier run at 400 KB/s seeked to 0:48 and resumed there.

Tried and reverted: enabling mpv's demuxer cache for streams, so mpv would report buffering itself, delayed the first frame from about 0.5 s to 10 s at 300 KB/s. Flick instead shows Buffering when a stream that should be playing has not advanced for a second.

Not verified: public swarms, rapid repeated seeks, subtitles inside streamed files, replacing a file during playback, and macOS or Windows.

### Library, player, and rendering features on 2026-10-24

This covers backlog items 7, 14, 16, 17, 20, 21, and 22 in [PLAN.md](PLAN.md), on the same Ubuntu VM, Xvfb/Openbox/Lavapipe session, isolated settings, and generated fixtures as the backlog pass above. Two copies of the 12-second clip were arranged as `Harbor Show/Season 1/01 - Arrival.mp4` and `02 - Departure.mp4`, and the 6-second 4K clip was added to the library. Other agents' builds and benchmarks were running, with load averages of 10–14 on four vCPUs, so no timing below is a performance result.

Automated checks on the merged tree: formatting; strict Clippy with and without desktop features; and `cargo test --locked --all-targets` (43 shared-library, 44 desktop, and four local-transfer tests; nine opt-in tests ignored). These opt-in native tests pass with `FLICK_AUDIO=null FLICK_TEST_VIDEO=<720p clip>`:

- `playback::tests::real_render_thread_delivers_tagged_frames`: frames arrive at the target size, a zero target stops rendering, each load advances the generation, a resize re-renders while paused, and dropping the player while it plays joins the render thread.
- `thumbnails::tests::real_posters_are_written_with_details`: a 400-pixel PNG poster that is not black, with duration 12.02 s, 1280×720, and `h264`; a missing file reports an error.
- `thumbnails::tests::real_previews_follow_the_newest_request`: previews at 2 s and 8 s differ.
- The six earlier playback tests also pass after the render-thread refactor, and the smoke test passes.

Interactive observations under Xvfb:

- **Shows (item 17):** the episodes appeared as one show, Harbor Show, listed under Season 1. At the end of episode 1, an "Up next in 7 s" card offered Cancel and Play Now; without input, episode 2 opened. Cancel kept episode 1 open past the countdown. Shift+P returned to episode 1. The first Cancel attempt clicked before the frame after the pointer move rendered; the retry worked.
- **Posters (item 16):** posters for all six videos were generated in the background, at roughly 2–3 seconds each under this load. Cards showed the posters with 4K and 720p badges and durations such as "Not started · 0:06".
- **Timeline previews (item 20):** hovering the timeline showed the frame at 0:07 above the pointer.
- **Picture in picture (item 21):** P opened the video in a separate window while the main window showed "Playing in picture in picture". Back to the library kept it playing: the timecode advanced from 0:05.7 to 0:11.9. Dragging moved it, hovering showed its controls, and its return button closed it and restored the player. Openbox placed it at the bottom left and let the main window cover it, so staying above other windows is unverified on X11.
- **Render thread (item 14):** the 4K clip, paused seeks (the picture updated at 6.03 s and 9.63 s while paused), and picture in picture all worked through the render thread. During the load above, 20 frames were presented in 5.3 s with 72 frames dropped; this is not a measure of the change.
- **Fades (item 7):** player controls hid on schedule and were removed. Burst captures went from shown to hidden without an intermediate frame, so the 180 ms fade itself was not observed at this capture rate.
- **OpenSubtitles (item 22):** Find Online opened with "Harbor lights" filled in. Without a key, Search explained where to add one and offered Open Appearance. With `FLICK_OPENSUBTITLES_KEY` set to a deliberately invalid value, one live search to api.opensubtitles.com showed "OpenSubtitles rejected the API key." A successful live search and download were not attempted, because no key was available.

Fixed during this pass: picture in picture first crashed with "cannot read Flick while it is already being updated", because the new window's first render read the main view during its update. Opening is now deferred to the next turn of the event loop.

Not verified: macOS floating panels and Windows tool windows for picture in picture; Wayland, where no always-on-top request exists; and macOS Reduce motion and Windows animation settings.
### Transfer controls and torrent resume on 2026-10-24

Backlog item 24 and the matching stage-2 implementation boxes are complete. Downloads adds an explicit file-list confirmation for permanent removal, upload activity, exact metainfo export through the native save picker, and Pause All / Resume All. Appearance has a Transfers group with a persisted seeding preference and live download/upload limits. The welcome page and Downloads request the seeding choice until answered; until then, verified completed downloads pause. Explicit shares remain active independently of this preference, including after restart. Torrent media binds to `(infohash, file index)` alongside its path-based history. No playback rendering or benchmark files changed; `src/ui.rs` only gained transfer UI state and the settings argument for service startup.

Checking uses the engine's examined-byte counter and total separately from verified download progress. Initial share creation exposes no percentage in librqbit 9.0.1, so that phase shows “Checking files…” without inventing progress. Uploaded totals are the native live-state counter, not lifetime accounting. Empty folders remain after deletion. Arbitrary manually moved files need a torrent association before identity-based resume can apply.

Environment: Linux x86_64, Rust `1.99.0 (b940084d7 2026-09-28)`, pinned GPUI 0.2.2 and librqbit 9.0.1. Executed checks:

- `cargo check --locked --no-default-features --all-targets`: passed (4m 30s); backend checking, not a desktop build.
- `cargo check --locked --all-targets`: passed (10m 14s); desktop checking, not interactive playback.
- `cargo fmt --all -- --check`: passed. An initial `cargo fmt --all` during editing reported a match-arm syntax error, corrected before the final checks.
- `cargo clippy --locked --all-targets -- -D warnings`: passed (5m 43s including a build-lock wait).
- `cargo clippy --locked --no-default-features --all-targets -- -D warnings`: passed (10.63s).
- `cargo test --locked --all-targets`: passed (6m 26s compile; 39 shared-library, 41 desktop, and eight local-transfer tests passed). Eight opt-in tests were ignored: one installed-yt-dlp test and seven native libmpv/thumbnail tests. This command also linked the desktop app binary used below.
- `cargo test --locked --no-default-features --all-targets`: passed (1m 17s compile; 39 library and eight local-transfer tests passed, one installed-yt-dlp test ignored).

The new integration fixtures cover guarded deletion with unrelated files in the same folder, symlink-parent refusal and preservation of outside content (Unix), exact shared/downloaded metainfo export and file-list/infohash round-trip, refusal to export over managed content, both configured and live bandwidth limits, automatic completion pause, restart verification with seeding disabled, global pause/resume, and persisted explicit-share identity. Store regressions cover path changes, independent file indices and hashes, preservation of old path/local history, watched/unwatched state, and backward-compatible transfer preferences. All automated transfer tests use generated local content, explicit loopback peers where needed, and no public trackers, DHT, or UPnP.

Interactive transfer check: `target/debug/flick` (built by the full test command) ran under task-owned Xvfb `:98`, Openbox, Mesa Lavapipe (`VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json`), and `FLICK_AUDIO=null`. `FLICK_SETTINGS_PATH`, `FLICK_DATA_DIR`, and `FLICK_DOWNLOAD_DIR` pointed into `/tmp/flick-gap-ui-okun7f8m`; `FLICK_LOCAL_TRANSFERS=1` disabled public discovery. A `flick-transfer` seed shared a generated 262,144-byte non-video fixture, and its explicit loopback listener was passed in `FLICK_INITIAL_PEERS`. Observed:

- Shift+Tab reached **Pause When Complete** with a visible focus ring; Enter saved `seed_completed: false` and removed the first-run choice.
- Entering the fixture's magnet in search resolved its metadata from the local seed. **Download Selected** saved byte-identical content and the row showed **Complete · sharing paused**, the upload fields, and the close-Flick note.
- The Transfers settings switch saved `seed_completed: true`. Shift+Tab reached both bandwidth sliders; Right changed each to 256 KiB/s, confirmed in the settings file. The upload slider's focus ring and tooltip were visible.
- **Resume All** changed the completed transfer to **Sharing**, and **Pause All** paused it again. The transfer row was inspected in all three interface styles on Linux; this does not establish native macOS/Windows behavior.
- **Remove and Delete Files…** listed the fixture's full path and explained permanence. Shift+Tab reached **Delete Listed Files** with a visible ring; Shift+Tab again and Enter activated Cancel and kept the fixture. Reopening and keyboard-confirming deletion removed the downloaded fixture and its row, kept an unrelated sibling with byte-identical contents, and kept the seed's original file.
- The app was closed through its window control. The supervisor stopped its seed, Openbox, and Xvfb by their recorded PIDs. An earlier launch supervisor exited too soon and its processes were terminated before interaction; the subsequent supervised run supplied the observations above. Generated incremental/check-only artifacts from this worktree were removed to stay within available disk space; no other worktree's files were removed.

Screenshots: [first-run keyboard choice](screenshots/flick-transfer-seeding-choice.png), [settings and keyboard slider](screenshots/flick-transfer-settings.png), [file-list confirmation](screenshots/flick-transfer-delete-confirmation.png), and [macOS-style transfer row on Linux](screenshots/flick-transfer-mac-row.png).

Native export save picking, visible hashing progress on a large fixture, interactive torrent-media resume, and actual playback were not exercised. Export and identity resume have automated coverage; this non-video GUI download does not establish the complete share → download → Play acceptance pass. No separate `cargo build` command was run. The existing native libmpv/thumbnail and installed-yt-dlp opt-in tests were not run. The upstream `proc-macro-error2` 2.0.1 future-compatibility notice remains. Final `cargo fmt --all -- --check` and `git diff --check` also passed after the documentation update.


### Review backlog: playback, keyboard, and accessibility on 2026-10-24

This covers backlog items 1, 2, 4–12, 18, and 19 in [PLAN.md](PLAN.md). Environment: the same Ubuntu 24.04.5 x86_64 VM (four vCPUs, no GPU), Rust 1.99.0, GPUI 0.2.2, and libmpv 0.37.0. Interactive checks used Xvfb with Openbox and Mesa Lavapipe, null audio, isolated settings, and generated fixtures: the 12-second 1280×720 H.264/AAC clip with SRT captions from `scripts/make-test-video.sh`, and a 6-second 3840×2160 `testsrc2` clip.

Automated checks:

- `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets -- -D warnings`, and `cargo clippy --locked --no-default-features --all-targets -- -D warnings` pass.
- `cargo test --locked --all-targets` passes. New desktop tests cover shortcut binding, conflicts, persistence, and keystroke normalization; WCAG contrast for every style, scheme, accent, and contrast mode; appearance clamping and subtitle properties; grid arrow navigation; A–B loop steps; chapter parsing; Continue Watching dismissal, watched marks, and sorting; and double-click word selection in read-only fields.
- All five opt-in libmpv tests pass with `FLICK_AUDIO=null FLICK_TEST_VIDEO=<720p clip>`: real playback, paused-seek image change, lifecycle/subtitles/EOF, the uncapped 10000×2 and 7680×4320 targets, and the new check that direct and aligned render targets produce byte-identical frames.
- `FLICK_AUDIO=null cargo run --locked -- --smoke-test <720p clip>` passes: six frames, first software presentation submission at 373 ms, and a paused seek to 6.07 s.

Rendering into the frame GPUI receives (item 12) was measured with the identical-pixel test in a release build. libmpv rendered a paused 4K frame 20 times per size; numbers are milliseconds per frame, including scaling, so they bound the copy's share rather than isolating it. Other builds were running on the VM, so treat the runs as rough comparisons:

| Target size | Aligned buffer + copy, run 1 | Direct, run 1 | Aligned, run 2 | Direct, run 2 |
| --- | --- | --- | --- | --- |
| 1920×1080 | 32.25 | 24.22 | 37.11 | 32.90 |
| 1917×1080 (rows not a 64-byte multiple) | — | — | 50.34 | 32.56 |
| 3840×2160 | 74.61 | 59.34 | 86.27 | 81.78 |

The direct target was faster at every size, although glibc's large allocations are only 16-byte aligned, so it is now the default whenever the frame meets BGR0's four-byte alignment. The format changed from mpv's undocumented `bgra` to the documented `bgr0`, with alpha still forced opaque.

`hwdec=auto-copy` (item 11) was exercised only without a GPU. libmpv probed VDPAU, found no driver, and decoded in software; `hwdec-current` was empty, and Flick now logs and reports it. Hardware decoding on VideoToolbox, D3D11, or VAAPI remains unverified.

Interactive observations under Xvfb:

- Back from fullscreen kept the library fullscreen (1280×860, no title bar), and Escape returned the window to 1100×740 (item 1).
- Double-clicking a library card opened the video and left the window at 1100×740 (item 2). The magnet and download-folder fields render as read-only fields; selecting and copying their text was not exercised.
- Tab moved through the sidebar, toolbar, search field, See All, and cards with a visible focus ring. A focused toolbar button showed its tooltip below it. Right arrow moved between cards. Shift+F10 opened the card menu with Play focused, and Tab, Tab, Enter chose Mark as Unwatched, which reset the card to "Not started" and cleared its saved history (items 4, 5, and 18). The GNOME header showed the same ring and focus tooltip.
- In the macOS style, a 28 px toolbar button now has a 28×44 hit area. An earlier attempt to widen hit areas collapsed the toolbar, because GPUI 0.2.2 gives rows with negative horizontal margins no width; widths are unchanged (item 6).
- Number keys sought to 10% and 20%. After the loop fix described below, `b`, a pause, then `b` showed "Loop 0:02–0:03" and an accent span on the timeline, and `]` showed "Audio delay +50 ms" (item 19). Frame step, J/K/L, and chapter keys were not exercised interactively; the fixtures have no chapters.
- On the Keyboard Shortcuts page, Change followed by `n` rebound Mute; settings stored `{"mute": "n"}`, and the row offered Restore (item 10).
- Text size 130% enlarged text live. High contrast brightened secondary text and borders. Auto contrast followed GNOME's `org.gnome.desktop.a11y.interface high-contrast` setting through an isolated keyfile GSettings backend, on and off (item 7).
- Yellow subtitles with the Box background and a raised position rendered as a translucent box behind each line. libmpv 0.37 has no `sub-border-style`, which Flick skips; `sub-back-color` with a shadow offset produced the box (item 8).
- Finding peers… and its Cancel button were exercised with a stalled loopback peer and local-only transfers. Cancel cleared the notice, and no late result appeared 12 seconds later. Without a peer, local-only resolution fails immediately, which is expected.

Fixed during this pass: the A–B key used mpv's three-state `ab-loop` cycle, which kept stale state and could store the end before the start; it now sets an ordered start and end itself. Earlier, a capture taken after the 12-second clip reached its end showed the player paused at the seek target. That is `keep-open` pausing at the end, not a bug.

Not verified: macOS and Windows, including macOS's `increaseContrast` and Windows' HighContrast flags read through `defaults` and `reg`; screen readers (GPUI 0.2.2 exposes no accessibility tree); audible output; and hardware decoding.

### Benchmark harness on 2026-10-24

Backlog item 15 uses the real `Player` software renderer in the desktop binary without opening GPUI or starting transfers. Environment: Ubuntu 24.04.5 x86_64, Linux 7.0.0-1011-gcp, four vCPUs, 15 GiB RAM, no GPU; pinned Rust 1.99.0 (`b940084d7`), GPUI 0.2.2, libmpv 0.37.0 at `/lib/x86_64-linux-gnu/libmpv.so.2`, FFmpeg 6.1.1. Standard release profile: thin LTO, one codegen unit, stripped debuginfo. Other work can run concurrently on this VM; load snapshots below label these as shared-VM observations rather than controlled performance comparisons.

The fixtures are generated locally with no audio: 12-second H.264 `testsrc2`, yuv420p, 30 fps, 360 frames. `ffprobe` confirmed both dimensions, frame rate/count, codec, and duration after encoding completed. An earlier probe during encoding reported `moov atom not found`; probing the completed file passed. Encoding and compilation finish before the timed runs. The benchmark starts after its first software submission, loops with `loop-file=inf`, polls native events, and calls `Player::render` on 16 ms deadlines at the source resolution. Metrics and their limits are defined in the [performance gate](#performance-gate).

Commands used to prepare the release binary and fixtures (`benchmark_dir` was `/tmp/flick-benchmark-validation.ZoKckK`):

```sh
cargo build --locked --release --bin flick
benchmark_dir=$(mktemp -d /tmp/flick-benchmark-validation.XXXXXX)
ffmpeg -hide_banner -loglevel warning -nostdin -n \
  -f lavfi -i 'testsrc2=size=3840x2160:rate=30:duration=12' \
  -an -c:v libx264 -preset veryfast -crf 23 -threads 4 -pix_fmt yuv420p \
  -color_primaries bt709 -color_trc bt709 -colorspace bt709 \
  -movflags +faststart -f mp4 "$benchmark_dir/4k.mp4"
ffmpeg -hide_banner -loglevel warning -nostdin -n \
  -f lavfi -i 'testsrc2=size=1920x1080:rate=30:duration=12' \
  -an -c:v libx264 -preset veryfast -crf 23 -threads 4 -pix_fmt yuv420p \
  -color_primaries bt709 -color_trc bt709 -colorspace bt709 \
  -movflags +faststart -f mp4 "$benchmark_dir/1080p.mp4"
```

An initial timed attempt was stopped before completion after a sanity report exposed startup-only decoder reporting (`vulkan-copy` in an early sanity report despite no physical GPU). The harness was corrected to retain both initial and final decoder status, then rebuilt and rechecked before the recorded full run. That incomplete attempt is not a performance baseline. A subsequent 4K attempt received SIGTERM before completion while another desktop instance was restarted on the shared VM. To avoid process-name collisions, recorded measurements used a copy of the release executable named `measure`; `cmp` and SHA-256 confirmed identical bytes (`42d6cd91c84923eb3856953da9d23c517baf8c386b8cf343635f35eb44cd6e85`). Neither interrupted attempt produced a final JSON report or counts as a full run.

Native measurements used these commands (`measure` is the byte-identical release executable), with `uptime` immediately before and after each process (UTC times and complete load lines follow):

```sh
cp -- target/release/flick "$benchmark_dir/measure"
cmp -- target/release/flick "$benchmark_dir/measure"

env -u FLICK_HWDEC FLICK_AUDIO=null FLICK_MPV_LIBRARY=/lib/x86_64-linux-gnu/libmpv.so.2 \
  "$benchmark_dir/measure" --benchmark "$benchmark_dir/4k.mp4" \
  --seconds 300 --size 3840x2160 --interval-ms 16
env -u FLICK_HWDEC FLICK_AUDIO=null FLICK_MPV_LIBRARY=/lib/x86_64-linux-gnu/libmpv.so.2 \
  "$benchmark_dir/measure" --benchmark "$benchmark_dir/1080p.mp4" \
  --seconds 60 --size 1920x1080 --interval-ms 16
FLICK_AUDIO=null FLICK_HWDEC=no FLICK_MPV_LIBRARY=/lib/x86_64-linux-gnu/libmpv.so.2 \
  "$benchmark_dir/measure" --benchmark "$benchmark_dir/4k.mp4" \
  --seconds 60 --size 3840x2160 --interval-ms 16
```

All three processes exited 0. Each reported `hardware_decoder_initial: null` and `hardware_decoder: null`: decoding ended in software with both default `auto-copy` and explicit `no`. CPU and memory figures are observations under varying contention, not a controlled decoder comparison. The default mode did not establish hardware acceleration on this VM.

| Run | Wall seconds | Software submissions | Nominal source frames | CPU % (100% = one CPU) | Process peak RSS MiB | Average RSS MiB | Frame-producing render p95 ms | Observed VO drops |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 4K, default auto-copy, 300 s | 300.150 | 1965 | 9004.50 | 150.70 | 421.74 | 419.03 | 160.06 | 4226 |
| 1080p, default auto-copy, 60 s | 60.000 | 1659 | 1800.01 | 84.90 | 209.61 | 206.93 | 32.76 | 116 |
| 4K, hwdec=no, 60 s | 60.134 | 406 | 1804.02 | 150.60 | 343.33 | 336.64 | 141.52 | 874 |

Decoder drop-counter increases were zero in all three runs. The nominal source-frame estimate is not an independent loss measurement. VO counters reset at loop boundaries; observed increases can undercount unsampled drops, as described below. Linux `/proc` RSS and `getrusage` peak RSS are independently sampled kernel readings and can differ slightly.

UTC process times and raw `uptime` snapshots:

4K, default auto-copy, 300 s: 2026-10-24T21:18:24.496103+00:00 → 2026-10-24T21:23:26.315653+00:00.

```text
before: 21:18:24 up 12 days, 10:53,  0 user,  load average: 10.73, 11.70, 10.87
after:  21:23:26 up 12 days, 10:58,  0 user,  load average: 12.43, 12.85, 11.68
```

1080p, default auto-copy, 60 s: 2026-10-24T21:23:26.334058+00:00 → 2026-10-24T21:24:27.201214+00:00.

```text
before: 21:23:26 up 12 days, 10:58,  0 user,  load average: 12.43, 12.85, 11.68
after:  21:24:27 up 12 days, 10:59,  0 user,  load average: 9.62, 11.92, 11.44
```

4K, hwdec=no, 60 s: 2026-10-24T21:24:27.210218+00:00 → 2026-10-24T21:25:28.078114+00:00.

```text
before: 21:24:27 up 12 days, 10:59,  0 user,  load average: 9.62, 11.92, 11.44
after:  21:25:28 up 12 days, 11:00,  0 user,  load average: 12.63, 12.40, 11.64
```

Raw stdout JSON, unchanged (one document per completed measurement):

4K, default auto-copy, 300 s:

```json
{"schema_version":1,"presentation":"headless-software-bgr0-submissions","build_profile":"release","os":"linux","arch":"x86_64","video":"/tmp/flick-benchmark-validation.ZoKckK/4k.mp4","requested_seconds":300,"elapsed_seconds":300.149863567,"startup_seconds":1.302696756,"interval_ms":16,"target_size":[3840,2160],"frames_presented":1965,"expected_frames":9004.495907010001,"skipped_tick_deadlines":16623,"source":{"width":3840,"height":2160,"fps":30.0,"fps_property":"container-fps","codec":"H.264 / AVC / MPEG-4 AVC / MPEG-4 part 10"},"hardware_decoder":null,"hardware_decoder_initial":null,"flick_hwdec":null,"effective_hwdec":"auto-copy","mpv_version":"mpv 0.37.0","flick_audio":"null","frame_drop_count":{"initial":0,"last":37,"observed_increase":4226,"observed_resets":17,"unavailable_samples":0},"decoder_frame_drop_count":{"initial":0,"last":0,"observed_increase":0,"observed_resets":0,"unavailable_samples":0},"render_call_ms":{"count":2137,"p50":93.59176,"p95":156.876228,"p99":347.332086,"max":636.003359},"frame_render_ms":{"count":1965,"p50":95.563071,"p95":160.058036,"p99":353.126377,"max":636.003359},"cpu":{"user_seconds":449.444793,"system_seconds":2.8861239999999997,"average_percent":150.7016900239336},"memory":{"process_peak_rss_bytes":442228736,"sampled_peak_rss_bytes":442523648,"time_weighted_average_rss_bytes":439389474.10235876,"samples":276,"covered_seconds":300.149863567}}
```

1080p, default auto-copy, 60 s:

```json
{"schema_version":1,"presentation":"headless-software-bgr0-submissions","build_profile":"release","os":"linux","arch":"x86_64","video":"/tmp/flick-benchmark-validation.ZoKckK/1080p.mp4","requested_seconds":60,"elapsed_seconds":60.000252412,"startup_seconds":0.602556541,"interval_ms":16,"target_size":[1920,1080],"frames_presented":1659,"expected_frames":1800.00757236,"skipped_tick_deadlines":1381,"source":{"width":1920,"height":1080,"fps":30.0,"fps_property":"container-fps","codec":"H.264 / AVC / MPEG-4 AVC / MPEG-4 part 10"},"hardware_decoder":null,"hardware_decoder_initial":null,"flick_hwdec":null,"effective_hwdec":"auto-copy","mpv_version":"mpv 0.37.0","flick_audio":"null","frame_drop_count":{"initial":0,"last":0,"observed_increase":116,"observed_resets":4,"unavailable_samples":0},"decoder_frame_drop_count":{"initial":0,"last":0,"observed_increase":0,"observed_resets":0,"unavailable_samples":0},"render_call_ms":{"count":2369,"p50":13.250145,"p95":30.550722,"p99":42.981763,"max":272.099101},"frame_render_ms":{"count":1659,"p50":16.229157,"p95":32.763816,"p99":53.194814,"max":272.099101},"cpu":{"user_seconds":50.433640999999994,"system_seconds":0.508305,"average_percent":84.90288615821164},"memory":{"process_peak_rss_bytes":219795456,"sampled_peak_rss_bytes":220164096,"time_weighted_average_rss_bytes":216987031.34934205,"samples":60,"covered_seconds":60.000252412}}
```

4K, hwdec=no, 60 s:

```json
{"schema_version":1,"presentation":"headless-software-bgr0-submissions","build_profile":"release","os":"linux","arch":"x86_64","video":"/tmp/flick-benchmark-validation.ZoKckK/4k.mp4","requested_seconds":60,"elapsed_seconds":60.133878383,"startup_seconds":0.549841166,"interval_ms":16,"target_size":[3840,2160],"frames_presented":406,"expected_frames":1804.01635149,"skipped_tick_deadlines":3326,"source":{"width":3840,"height":2160,"fps":30.0,"fps_property":"container-fps","codec":"H.264 / AVC / MPEG-4 AVC / MPEG-4 part 10"},"hardware_decoder":null,"hardware_decoder_initial":null,"flick_hwdec":"no","effective_hwdec":"no","mpv_version":"mpv 0.37.0","flick_audio":"null","frame_drop_count":{"initial":0,"last":140,"observed_increase":874,"observed_resets":3,"unavailable_samples":0},"decoder_frame_drop_count":{"initial":0,"last":0,"observed_increase":0,"observed_resets":0,"unavailable_samples":0},"render_call_ms":{"count":433,"p50":96.260296,"p95":141.069883,"p99":164.80947,"max":216.291837},"frame_render_ms":{"count":406,"p50":97.785993,"p95":141.51701,"p99":164.80947,"max":216.291837},"cpu":{"user_seconds":90.04964799999999,"system_seconds":0.5118699999999999,"average_percent":150.5998289736156},"memory":{"process_peak_rss_bytes":360009728,"sampled_peak_rss_bytes":360173568,"time_weighted_average_rss_bytes":352992668.19098395,"samples":57,"covered_seconds":60.133878383}}
```

Checks on the final implementation:

- `cargo fmt --all -- --check`: passed.
- `cargo clippy --locked --all-targets -- -D warnings`: passed.
- `cargo clippy --locked --no-default-features --all-targets -- -D warnings`: passed.
- `cargo test --locked --all-targets`: passed, 53 tests total (10 library, 39 desktop binary, 4 local transfer integration); 6 opt-in native tests ignored. The desktop tests include 5 new pure benchmark tests covering arguments, JSON shape, percentiles/CPU math, counter resets/RSS integration, and deadline skipping.
- `cargo test --locked --no-default-features --all-targets`: passed, 14 tests (10 library, 4 local transfer integration). No desktop or libmpv dependency is initialized by this suite.
- `cargo build --locked --release --bin flick`: passed. The initial build took 29m58s; the final relink took 5m18s. Cargo emitted an existing future-compatibility notice for `proc-macro-error2` 2.0.1; exit status was zero. No dependency was added or updated.
- `FLICK_AUDIO=null FLICK_MPV_LIBRARY=/lib/x86_64-linux-gnu/libmpv.so.2 FLICK_TEST_VIDEO="$benchmark_dir/1080p.mp4" cargo test --locked --bin flick benchmark::tests::native_benchmark -- --ignored --nocapture`: passed, one real-libmpv test. Final corrected debug test: 53 software submissions in 2.000326136 s at 320×180; initial and final hardware decoder both `null`.
- `bash -n scripts/benchmark.sh` and `bash scripts/benchmark.sh --help`: passed. Six script argument-error cases (unknown flag, zero seconds, odd target width, missing size, duplicate size, extra positional argument) returned exit 2 with empty stdout. The release CLI help and four invalid benchmark argument cases also passed without opening GPUI; invalid requests returned nonzero with empty stdout.
- A two-second release sanity run at 320×180 preceded the recorded measurements. Each report was parsed as a single JSON document and checked for release profile, elapsed duration, frame/call count consistency, source size/fps/codec, populated mpv version/drop counters, and positive Linux CPU/RSS readings.

End-to-end fixture script check:

```sh
env -u FLICK_HWDEC FLICK_AUDIO=null FLICK_MPV_LIBRARY=/lib/x86_64-linux-gnu/libmpv.so.2 \
  bash scripts/benchmark.sh 2
```

Passed: generated a fresh local 4K fixture, ran the release binary for 2.063616042 s, produced one parseable stdout JSON document (16 software submissions), and removed its temporary fixture/directory. Diagnostics stayed on stderr. Raw stdout:

```json
{"schema_version":1,"presentation":"headless-software-bgr0-submissions","build_profile":"release","os":"linux","arch":"x86_64","video":"/tmp/flick-benchmark.xJ83UR/testsrc2-3840x2160-30fps.mp4","requested_seconds":2,"elapsed_seconds":2.063616042,"startup_seconds":1.1011311990000001,"interval_ms":16,"target_size":[3840,2160],"frames_presented":16,"expected_frames":61.90848126,"skipped_tick_deadlines":110,"source":{"width":3840,"height":2160,"fps":30.0,"fps_property":"container-fps","codec":"H.264 / AVC / MPEG-4 AVC / MPEG-4 part 10"},"hardware_decoder":null,"hardware_decoder_initial":null,"flick_hwdec":null,"effective_hwdec":"auto-copy","mpv_version":"mpv 0.37.0","flick_audio":"null","frame_drop_count":{"initial":1,"last":44,"observed_increase":43,"observed_resets":0,"unavailable_samples":0},"decoder_frame_drop_count":{"initial":0,"last":0,"observed_increase":0,"observed_resets":0,"unavailable_samples":0},"render_call_ms":{"count":18,"p50":76.844495,"p95":145.241529,"p99":145.241529,"max":145.241529},"frame_render_ms":{"count":16,"p50":77.32964100000001,"p95":145.241529,"p99":145.241529,"max":145.241529},"cpu":{"user_seconds":3.9602260000000005,"system_seconds":0.13266299999999998,"average_percent":198.3357813032547},"memory":{"process_peak_rss_bytes":430698496,"sampled_peak_rss_bytes":431112192,"time_weighted_average_rss_bytes":359625981.11761004,"samples":4,"covered_seconds":2.063616042}}
```

The separately prepared manual fixture videos and copied `measure` executable were removed after the completed runs; raw JSON and runner logs remained in the task-owned temporary directory during this session.

These are headless native playback measurements and desktop compilation/unit-test evidence. No interactive playback, display scanout, GPUI upload, audible sound, A/V synchronization, native GPU path, or VLC/mpv comparison was tested in this pass. The synthetic fixtures exercise software conversion and allocation and do not represent every codec or real-world file. Generated media is not committed.

### Public discovery and listener comparison on 2026-10-24

Environment: Ubuntu 24.04.5, x86_64, Linux 7.0.0-1011-gcp, four vCPUs (Intel Xeon at 2.20 GHz), 15 GiB RAM. Rust 1.99.0 (`b940084d7`), pinned librqbit 9.0.1, unoptimized development binary with debug symbols disabled. Other Rust compilation was running on this VM during the measurements; these are short public-swarm observations, not a controlled hardware benchmark or a general speed claim.

The tracker list was fetched from Torlink's [`src/sources/magnet.ts`](https://github.com/baairon/torlink/blob/df059311d0898b7245dd842153c1ff7c892275ee/src/sources/magnet.ts), revision `df059311d0898b7245dd842153c1ff7c892275ee`. Its 11 entries are shared by search magnets and public sessions. Public sessions enable DHT persistence at `state/dht.json`, saved listen-port selection, and UPnP; automated tests keep public discovery and port mapping off. The engine dumps DHT state every 60 seconds. These completed swarm trials were shorter than that interval, so they do not establish an observed DHT save/reload. The pinned UPnP implementation requests TCP mappings only. No successful router UPnP mapping was observed or claimed.

#### Manual public transfers (item 32)

Only the authorized legal [Sintel torrent](https://webtorrent.io/torrents/sintel.torrent) was used. Its v1 infohash is `08ada5a7a6183aae1e09d831df6748d566095a10`. Each run had new state and download directories, public discovery enabled, no rate limit, and a 120-second maximum window. The modes alternated TCP, TCP+uTP, TCP, TCP+uTP for each input type. A separate UDP tracker connect probe to `tracker.opentrackr.org:1337` returned a valid transaction-matching 16-byte response in 0.181 seconds.

The exact diagnostic command was the following, with `ROOT`, `MODE`, and `INPUT` taking the values below (no `cargo run` startup time is included):

```sh
target/debug/flick-transfer --state-dir "$ROOT/$MODE-$RUN/state" \
  --download-dir "$ROOT/$MODE-$RUN/downloads" --public --transport "$MODE" \
  benchmark "$INPUT" --window-seconds 120
```

For the HTTPS input, `ROOT=/tmp/flick-public-comparison-cxp8oizq` and `INPUT=https://webtorrent.io/torrents/sintel.torrent`. For the magnet input, `ROOT=/tmp/flick-magnet-comparison-emm3tk3r` and `INPUT=magnet:?xt=urn:btih:08ada5a7a6183aae1e09d831df6748d566095a10`. `MODE` was `tcp-only` or `tcp-and-utp`, and `RUN` was `1` or `2`. The magnet hash was independently extracted from the fetched torrent's raw info dictionary with Python's SHA-1 implementation.

Raw elapsed seconds below start after session initialization. HTTPS metadata time includes fetching and parsing the `.torrent`; magnet metadata time requires peer metadata exchange. First verified bytes, completion, and live peers are sampled every 250 ms, so timestamps have that observation granularity. Every run exited successfully after verifying all **129,302,391 bytes**. Peak counts refer to live connections, not all discovered addresses. Live peers were zero in every completion snapshot after the engine closed download connections.

| Input | Mode | Run | Started UTC | Metadata (s) | First verified (s) | Complete (s) | Peak live peers |
| --- | --- | --- | --- | --- | --- | --- | --- |
| HTTPS | tcp-only | 1 | 2026-10-24T19:50:38.327080+00:00 | 1.310116839 | 3.020489838 | 15.830994119 | 40 |
| HTTPS | tcp-and-utp | 1 | 2026-10-24T19:50:57.729253+00:00 | 1.166109137 | 3.069033728 | 15.925069505 | 40 |
| HTTPS | tcp-only | 2 | 2026-10-24T19:51:14.870466+00:00 | 1.295604750 | 2.650823181 | 16.308498002 | 39 |
| HTTPS | tcp-and-utp | 2 | 2026-10-24T19:51:32.395585+00:00 | 1.178779639 | 3.351984547 | 14.645966774 | 40 |
| Magnet | tcp-only | 1 | 2026-10-24T19:52:08.513763+00:00 | 1.038129572 | 2.285118184 | 18.061256893 | 39 |
| Magnet | tcp-and-utp | 1 | 2026-10-24T19:52:27.795379+00:00 | 1.303690219 | 2.692355322 | 13.791851801 | 31 |
| Magnet | tcp-only | 2 | 2026-10-24T19:52:46.275931+00:00 | 0.999187247 | 3.043522763 | 17.812040816 | 39 |
| Magnet | tcp-and-utp | 2 | 2026-10-24T19:53:05.468146+00:00 | 1.061685472 | 2.338047551 | 14.677042284 | 31 |

Mean completion time was 16.069746061 seconds for TCP versus 15.285518140 for TCP+uTP with HTTPS metadata, and 17.936648855 versus 14.234447043 with magnet metadata. TCP+uTP was faster in the magnet trials and comparable in the HTTPS trials. Public desktop and diagnostic sessions now default to `TcpAndUtp`; local sessions retain TCP. In 9.0.1 the same uTP listener socket enables outgoing uTP while outgoing TCP stays enabled; no separate outgoing-uTP option exists. Mixed-mode logs confirmed TCP and UDP listeners on the same port. These results do not isolate how many bytes traveled over each protocol.

The uTP engine warned that its receive buffer was 8,388,608 bytes rather than the requested 167,772,160 bytes; `net.core.rmem_max` and `net.core.wmem_max` were both 4,194,304. No kernel settings were changed. All eight download directories, including downloaded media, were deleted after the processes stopped. Raw JSON samples and engine logs remained in the two task-owned `/tmp` roots during this session; no downloaded media is committed.

#### Checks and scope

- `cargo build --locked --no-default-features --bin flick-transfer`: passed (4m 52s). This builds the backend diagnostic, not the desktop.
- `cargo test --locked --no-default-features --all-targets`: passed, 10 unit tests and four local transfer tests. Generated local fixtures and explicit loopback peers covered sharing, selected-file download, pause/restart/resume, byte verification, invalid inputs, actionable metadata timeout, and no public state files in local mode.
- `cargo fmt --all -- --check`: passed.
- `cargo clippy --locked --all-targets -- -D warnings`: passed (7m 39s). Cargo also printed a nonfatal future-incompatibility notice for dependency `proc-macro-error2` 2.0.1.
- Final `cargo clippy --locked --no-default-features --all-targets -- -D warnings`: passed after the correction below.
- `cargo test --locked --all-targets`: passed, 32 tests (10 shared-library, 18 desktop, four local-transfer tests); four native libmpv playback tests remained ignored. The desktop cancellation test passed against a generated fixture and a stalled explicit loopback peer.
- Final `cargo test --locked --no-default-features --all-targets`: passed again, 14 tests (10 unit, four local-transfer tests).
- `cargo build --locked`: passed; the Linux desktop application and diagnostic linked successfully. Cargo elapsed times included waiting on the same worktree's build lock. A linked desktop binary is not evidence of interactive playback.
- Initial `cargo clippy --locked --no-default-features --all-targets -- -D warnings` found `collapsible_if` in the new startup code. The conditional was corrected before final checks.
- An exploratory `cargo check --locked --all-targets` was interrupted during dependency compilation (exit 130) to build the diagnostic first. It is not a passing desktop check.

The desktop resolve notice now says “Finding peers…” and offers Cancel; the worker waits up to five minutes and acknowledges cancellation after aborting the old task. Automated cancellation coverage uses a generated fixture and a stalled explicit loopback peer. This session has not exercised that button interactively or run desktop playback.

#### Web-seed research (item 31, research only)

The [upstream release list](https://github.com/ikatson/rqbit/releases) and GitHub latest-release API returned v9.0.1 (published 2026-08-20); no newer upstream release was found. [Issue 500](https://github.com/ikatson/rqbit/issues/500) remains open for BEP 19 web seeds. Its discussion links a separate fork implementing HTTP sources, not a newer upstream release. The pinned source has no `url-list` downloader. The dependency was not changed. The Sintel metadata's web-seed URL was present but these measurements used BitTorrent peers; the separate URL-download backend owns direct Archive HTTPS downloads.

### Native interface styles on 2026-10-24

Flick now draws macOS, Windows 11, and GNOME styles (`src/theme.rs`, `src/chrome_ui.rs`), with an Appearance page, Hugeicons assets, a first-run welcome page, card-based Home and All Videos pages, and style-specific auto-hiding player controls.

On Linux, these checks pass: formatting, strict desktop Clippy, all 26 ordinary desktop tests (including three new appearance tests), strict transfer-only Clippy, and all ten tests with `--no-default-features`. The four opt-in libmpv tests were not rerun.

The debug build was run under Xvfb with Openbox and Mesa Lavapipe, using null audio and a generated 12-second fixture with subtitles. Settings lived in a temporary `HOME`. Each style was captured in dark mode on the first-run, Home, Appearance, and player screens, plus Home in light mode. These interactions were observed:

- A style tile on the Appearance page restyled the window immediately and was saved to `settings.json`.
- The Downloads sidebar item opened the empty Downloads page.
- `?` opened the shortcuts panel.
- Playback controls hid after 2.5 seconds without pointer movement.
- Subtitles moved above visible controls and returned to the bottom when the controls hid.

[Home in the macOS style](screenshots/flick-mac-dark-home.png), [Windows 11](screenshots/flick-windows-dark-home.png), and [GNOME](screenshots/flick-gnome-dark-home.png). Also: [playback in the Windows style](screenshots/flick-windows-dark-player.png), [Appearance in the GNOME style](screenshots/flick-gnome-dark-appearance.png), and [the macOS-style welcome page](screenshots/flick-mac-dark-first.png). These captures crop the Openbox frame. Openbox provided server-side decorations, so Flick did not draw its own window controls.

Not verified:

- **Linux client-side decorations.** A test-only helper advertised a compositor and `_GTK_FRAME_EXTENTS`, but GPUI presented only black frames without a real compositor. Flick's drawn window controls, shadow, rounded frame, and resize edges remain unchecked on GNOME/Wayland.
- **macOS and Windows.** Traffic-light alignment, Windows caption buttons and Snap Layouts, and native platform fonts were not checked on those systems.
- **Transfers.** The share → download → Play GUI flow was not re-exercised for this change.

### macOS build of the interface styles merge on 2026-10-25

At `8057b7c` on the native Apple Silicon macOS 27.2 setup (pinned Rust 1.99.0, Xcode, Homebrew mpv 0.41.0), `cargo build --locked` produced the debug desktop binary. Formatting, Clippy, tests, and the opt-in libmpv tests were not rerun. The binary was copied into the ignored development `Flick Preview.app` bundle and launched with the user's existing settings. About 15 seconds later the process was still running, and one screen capture showed the window in the macOS style: traffic lights, back button, filename title, and the floating player controls over a previously opened local video at 0:00. Elapsed playback, audio, and the other pages and styles were not observed.

### Pull request review follow-up on 2026-10-25

The review fixes make interrupted inspect/download commands fail, give each movie-search host a four-second attempt budget, enforce HTTPS through redirects using reqwest's `https_only` mode, and share canonical video-file validation between picker/drop imports. Imports now use batch deduplication; history migration reuses its existing set instead of scanning the whole library for each entry.

After these changes, formatting, all-target checking, strict desktop/backend Clippy, all 23 ordinary tests, and all ten transfer-only tests pass. New regressions use a stalled loopback HTTP connection followed by a working fallback, aliased/missing/unsupported import paths, and batch import/history ordering with retained titles. Separate real CLI processes were interrupted against a stalled loopback TLS endpoint: inspect and download each exited with code 1 and no success JSON. A generated local share emitted its magnet and stopped with code 0 on Ctrl+C. No public discovery or public peers were used for these regressions.

### Pull request verification on 2026-10-25

Before opening the library/downloads/sharing PR, the final macOS checkout passed formatting, `cargo check --locked --all-targets`, strict desktop Clippy, all 20 ordinary tests, strict transfer-only Clippy, and all eight tests with `--no-default-features`. The transfer-only normal dependency graph contains no GPUI, Blade graphics, Cocoa, Metal, or winit. The four opt-in native libmpv tests remain excluded from the ordinary pass; the executed resolution and interactive checks are recorded separately below.

Remote build/test evidence is published by the [Native builds workflow](https://github.com/MohtashamMurshid/flick/actions/workflows/ci.yml). Each pull request runs both the full desktop checks/release build and the transfer-only checks on Windows, macOS, and Linux. A remote build result does not establish interactive playback on that platform.

### Public torrent and audio check on 2026-10-25

The user explicitly requested an Internet download and audio test after the local fixture pass. This manual acceptance check uses public discovery; the automated transfer regressions remain isolated and local as required by the repository instructions.

Downloaded [WebTorrent's public Sintel torrent](https://webtorrent.io/torrents/sintel.torrent) using Flick's transfer diagnostic with `--public`, a fresh state directory, and no explicit/local peers. File index 5, `Sintel.mp4`, completed in about 29 seconds. The final snapshot reported 129,241,752 of 129,241,752 bytes verified, state `seeding`, and 27 peers. The diagnostic then shut down its session. This is evidence of a successful public-swarm transfer, rather than a download from an agent-supplied local seed or an HTTPS copy of the video.

The completed file is 888.064 seconds of 1024×436 H.264 video with 48 kHz, six-channel AAC audio. A five-second audio decode at 60 seconds produced non-silent samples, with overall RMS about -25.86 dBFS. The unmodified film, including credits, remains in the ignored test directory. Sintel is a Blender Foundation film distributed as the public sample linked in the [WebTorrent documentation](https://webtorrent.io/docs).

Opened that completed copy in the current native player as `Flick Public Demo.app`, using normal system audio, unmuted playback, volume 45%, and speed 1.0. The actual fullscreen window showed the film advancing at 2:25. A read-only CoreAudio diagnostic for that player's PID reported `running_output: true` and `running_input: false`. The default device was MacBook Air Speakers. Its system mute was initially on; the Sound settings checkbox was switched off through the native UI for the requested audio test. A follow-up query confirmed the device was unmuted and reported system volume 100%.

The film was left playing for the user. This verifies downloaded content, native presentation, audio decoding, and active output to an unmuted physical device. It does not claim a human listening assessment or measured A/V synchronization. Downloading used the transfer diagnostic, so acceptance of every GUI download action remains separate. No application code changed in this pass.

### Downloaded video demo on 2026-10-25

At the user's request, a generated 12-second 1280×720 H.264/AAC clip was shared and downloaded between independent Flick transfer clients. Both used task-owned state, loopback TCP, explicit peers, and no public discovery. The receiver resolved the magnet, downloaded file index 0, and reported all 5,150,150 bytes verified with state `seeding`. Source and downloaded copies had identical SHA-256 `cb8dbdfed5034ebb557d1bf00786d1e50263dbfebfa83a4fc9662d686e87a331`.

The downloaded copy then opened in a separate native `Flick Demo.app` using the current player build. The actual fullscreen window displayed the moving pattern at 5.5 seconds. Escape returned to windowed mode; Left sought to 2 seconds and the paused image updated. The demo was left open for the user, and the local seed was stopped after the verified transfer. The user's existing download and main preview were left alone. Normal audio output was configured, but audible synchronization was not assessed.

This is a CLI transfer-adapter round trip followed by interactive native playback. It does not establish a complete transfer through all GUI controls or public-swarm connectivity. No implementation changes or additional automated test pass were needed for this check.

### macOS text-layout crash fix on 2026-10-25

Both direct launches and the first preview bundle aborted in GPUI's macOS `MacTextSystemState::layout_line`, at a UTF-8 slice boundary. A bundle opening once did not establish stability. The stack matches the published GPUI 0.2.2 [Unicode ellipsis crash report](https://github.com/zed-industries/zed/issues/49860). Its text layout retains mutable truncation runs across measurement passes, so a later pass can use an earlier byte length against the original text.

All seven Flick uses of `text_ellipsis` now clip single-line labels without rewriting their text runs. This covers library/history titles, online results, download names, metadata filenames/destinations, and the player title. Long names stay intact in stored data. Escape also exits fullscreen from Library and while search has focus.

Executed checks after the change:

- `cargo build --locked --bin flick`, `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets -- -D warnings`, `git diff --check`, and all 20 ordinary tests pass. The existing four opt-in libmpv tests were not rerun for this UI change.
- A native QA bundle rendered six long labels mixing ASCII, Armenian, Chinese, Japanese, and emoji. Clipping remained on one line. Live `Big Buck Bunny` search displayed 48 results and an explicit YTS outage. A long Unicode search value and fullscreen/windowed transitions did not abort. Escape visibly cleared search and returned the window from fullscreen. Closing the QA window exited its process with code zero.
- A direct launch of the fixed binary remained running through the previous startup failure, then was stopped deliberately. The updated normal `Flick Preview.app` used existing settings and normal audio configuration, passed a 60-second process-liveness check, and remained open for the user. Its Library and fullscreen transitions were observed. No new crash report appeared during these checks.
- The older local `Flick.app` development bundle was updated as well, so it no longer contains the crashing build.

These checks supersede the unresolved direct-launch status recorded in the earlier preview-launch paragraph below. They do not establish sustained playback performance or the full GUI transfer acceptance pass.

### Library, discovery, and uncapped presentation on 2026-10-25

This supersedes the earlier presentation-budget and planned-desktop-control status below. The environment is the same native Apple Silicon macOS setup used for the foundations pass.

Executed checks:

- `cargo check --locked --all-targets`, `cargo fmt --all -- --check`, and `cargo clippy --locked --all-targets -- -D warnings` pass. Upstream future-compatibility notices remain for `block` and `proc-macro-error2`.
- `cargo test --locked --all-targets` passes 20 tests. Five library tests cover physical sizing, discovery response validation, safe Archive URLs, and folder import; twelve desktop tests cover model/store behavior, legacy history migration, unwatched videos, Unicode/IME offsets, and background transfer completion/shutdown; three local peer integration tests cover transfers. Four native libmpv tests are ignored by default.
- `cargo test --locked --no-default-features --all-targets` passes eight tests without the desktop. The transfer integration now also verifies a chosen destination outside the default download folder, including persistence across restart.
- `FLICK_AUDIO=null FLICK_TEST_VIDEO=/tmp/flick-sharing-validation-20261025.mp4 cargo test --locked --bin flick playback::tests::real_presentation_has_no_fixed_resolution_cap -- --ignored --nocapture` passes. Real libmpv rendered a 10000×2 target and a 7680×4320 target with exactly the requested dimensions and byte counts. This checks output sizing using a generated 1280×720 source; it does not establish 8K source decoding, display scanout, or sustained 8K performance. The other three native regressions were not rerun in this pass.
- A separate development app bundle used isolated settings, transfer state, and generated videos. The initial library showed Continue watching, watched history, and an unwatched video. Typing `quiet` filtered the local library to `A quiet afternoon.mp4`. Returning to the library paused the player and showed its updated saved position.
- Opening a generated 120-second video with an eligible saved position of 18 seconds resumed playback. The native window showed the moving test pattern and advancing time beyond that saved position. The final library history showed the saved position at 46 seconds. Audio used the null device.
- A live `Big Buck Bunny` search returned 48 results progressively from responding providers. YTS timed out and appeared separately as an unavailable source. No public torrent content was downloaded or shared during these checks.
- The background-worker regression shares generated local bytes named as a video, observes the typed `Shared` and verified `Completed` events, then requests and bounds clean shutdown. Peer integration checks remain loopback-only with public discovery disabled.

Library, search, metadata/file selection, Downloads controls, and sharing controls compile and use the tested native adapter. A complete GUI share → download → Play acceptance pass remains unverified. Native automation returned `Computer Use server error -10005: noWindowsAvailable` for coordinate clicks, and subsequent key actions sometimes produced no visible change. The file picker was inspected, but its final selection and the custom download controls were not confirmed through that automation. This is an acceptance limitation, not a passing GUI transfer result.

Watching incomplete downloads, torrent-based viewing identity, desktop torrent export/delete controls, hashing feedback, upload-rate display, and seeding preferences remain planned. Native GPU presentation, audible synchronization, release packaging, and current Windows/Linux desktop acceptance remain pending. Configured CI jobs have not been run remotely during this session.

User preview launch on 2026-10-25: the latest debug binary was copied into a development `Flick Preview.app` bundle under ignored `.flick-test/` and launched with normal settings and audio configuration. Its Library window was visually confirmed with the existing history migrated into Continue watching and All videos. Direct `cargo run --locked --bin flick` instead reproduced a GPUI macOS text-layout UTF-8 boundary panic in this session. The app bundle opens successfully; the direct-launch crash remains unresolved.

### macOS foundations and transfers on 2026-10-25

Environment: macOS 27.2 build 26B5101f, Apple Silicon, pinned Rust 1.99.0, GPUI 0.2.2, librqbit 9.0.1, Homebrew mpv/libmpv 0.41.0, FFmpeg 9.0.2, and Xcode Metal Toolchain 17F42. The machine's global stable alias was older; the repository and both native CI jobs now explicitly select the validated compiler.

Executed checks:

- `cargo check --locked --all-targets` passes on the native macOS checkout.
- `cargo fmt --all -- --check` and `cargo clippy --locked --all-targets -- -D warnings` pass. The existing upstream future-compatibility notices for `block` and `proc-macro-error2` remain.
- `cargo test --locked --all-targets` passes 14 tests: two presentation-budget tests, nine existing model/store tests, and three transfer integration tests. The three opt-in libmpv regression tests remain ignored by default and were not rerun in this pass.
- `cargo test --locked --no-default-features --all-targets` and the corresponding strict Clippy check pass. The normal dependency graph with desktop disabled contains no GPUI, Blade graphics, Cocoa, Metal, or winit. The transfer binary does not initialize or require libmpv.
- The transfer tests use independent clients with loopback TCP listeners and explicit peers. DHT, trackers, local multicast discovery, and automatic port mapping are disabled. They resolve magnet metadata over the real peer protocol, select one file from a multi-file torrent, verify partial progress, pause, close/restart the receiver, recheck existing data, resume from the explicit seed, compare final bytes, and remove the transfer while retaining its files.
- The exact-piece-boundary regression verifies a 2 MiB file's piece hash and corrected infohash independently with SHA-1. It checks that the magnet references the corrected dictionary and that sharing does not modify source data. The adapter applies a narrow workaround for librqbit issue 698; other invalid creation output is rejected.
- Negative transfer checks cover exclusive state ownership, reopening after shutdown, malformed metadata, missing inputs, invalid magnets, unsafe torrent filenames, empty shares, invalid/empty file selections, incomplete/unselected playback paths, bounded waits, and refusing unrelated existing destination data.
- A separate process-level diagnostic seeded a generated 12-second H.264/AAC video and downloaded it using the printed magnet and explicit loopback peer. Metadata inspection and successful download each produced one JSON document on stdout. All 5,150,150 downloaded bytes matched the source. Ctrl+C stopped the seed with exit code zero.
- `FLICK_AUDIO=null cargo run --locked -- --smoke-test /tmp/flick-sharing-validation-20261025.mp4` passed using the same video: six observed frames, first software presentation submission at 132 ms, duration 12 seconds, and observed position 6.033333 after the paused seek. This is not a display-scanout or audible-sync measurement.
- The native GPUI app was launched in a temporary development bundle under ignored `.flick-test/`. The empty window was visually checked with the transport hidden. A subsequently opened local video displayed the timeline and playback controls. These observations do not constitute a complete macOS desktop acceptance pass. The prior screenshots below are historical Linux captures.

At the end of this earlier pass, the backend and development diagnostic were implemented and desktop Downloads/Sharing views were still planned. The newer library pass above records their implementation and acceptance limits. Independent transfer CI jobs are configured for Windows, macOS, and Linux without desktop build prerequisites, but no remote CI execution is claimed here. The native GPU path, release packages, audible synchronization, and Windows execution remain pending.

### Linux verification on 2026-10-16

Environment: Ubuntu 24.04 x86_64, Rust 1.99.1, GPUI 0.2.2, libmpv 0.37.0 (`libmpv.so.2`), Xvfb with Openbox, and Mesa's Lavapipe Vulkan driver. Audio output used libmpv's timed null device; these results do not verify speakers, headphones, or audible synchronization.

Passed checks:

- `cargo build --locked`, `cargo fmt --all -- --check`, and `cargo clippy --locked --all-targets -- -D warnings`.
- `cargo test --locked --all-targets`: 9 passed, 3 native tests deliberately ignored by default.
- `FLICK_AUDIO=null FLICK_TEST_VIDEO=/tmp/flick-platform-validation.mp4 cargo test --locked playback::tests -- --ignored --nocapture`: all 3 native tests passed. They cover real pixel content, pause, seeking, volume, speed, tracks, missing-file errors, repeated file replacement and player teardown, SRT selection, EOF/replay, and paused-seek image changes.
- CLI smoke checks passed for synthetic H.264/AAC MP4 and a multi-track MKV. Seeking is verified while paused within a bounded interval, followed by new rendered frames, so normal playback cannot falsely validate a failed seek.
- Native desktop interactions confirmed CLI opening, moving and correctly colored video, play/pause, arrow seeking, mouse timeline seeking, mute and volume, speed changes, fullscreen and exit, window resizing, recents, two audio tracks and an embedded subtitle track, subtitle display, and clean close with exit code zero.
- A 36-second synthetic clip restored its saved position on reopening. Preferences also survived process restart.
- The empty state and missing-portal file-picker fallback were inspected. This session has no desktop portal, so successful picker selection and native drag and drop remain unverified.

Actual application captures: [empty state](screenshots/flick-empty.png) and [video with subtitles](screenshots/flick-player.png). These are screenshots of the running GPUI application, using locally generated media.

The monochrome UI revision was checked in the same native Linux environment at 1100×740, the 760×500 minimum size, and 1280×900 fullscreen. Bundled Inter and Lucide SVG assets render correctly. The title and transport remain centered, controls fit at the minimum size, and video sizing uses the measured content bounds. Clickable volume, paused timeline seeking and its picture update, recent-file opening, subtitle selection/display, and fullscreen entry/exit were exercised. Both revised desktop sessions closed with exit code zero. The revised build, formatting, strict Clippy, and nine unit tests pass; the three opt-in native tests were not rerun for the visual changes. Captures use a grayscale version of the generated fixture to show the neutral interface; normal media keeps its original colors.

Two integration fixes are covered by this validation: native playback notifications are correlated with the requested playlist entry during rapid replacement, and render callback notifications survive libmpv's presentation timeout so paused seeking updates the picture. The native library mapping remains resident for the process lifetime while individual renderers and playback cores are released. GPUI's X11 close callback defers application quit to the next event-loop turn to avoid reentering its platform borrow.

Release builds, Windows/macOS execution, audible output, successful portal selection, native drops, sustained memory/power measurements, and hardware video acceleration remain pending. An upstream `proc-macro-error2` dependency emits a future Rust compatibility notice; the current stable build and application lint checks pass.


## Native build prerequisites

Use the Rust 1.99.0 toolchain pinned in `rust-toolchain.toml`, including `rustfmt` and `clippy`. The application pins GPUI 0.2.2 and commits `Cargo.lock`; use `--locked` for repeatable dependency resolution. libmpv is loaded at runtime, so ordinary compilation and unit tests do not require libmpv headers or a linker import library. Transfer-only checks use `--no-default-features` and require no desktop prerequisites.

### Linux

On Ubuntu/Debian, install the desktop build dependencies:

```sh
sudo apt-get update
sudo apt-get install --no-install-recommends -y \
  build-essential pkg-config clang cmake \
  libfontconfig-dev libwayland-dev libx11-xcb-dev \
  libxkbcommon-x11-dev libssl-dev libvulkan1
```

This enables GPUI's default X11 and Wayland backends. A desktop session, usable Vulkan driver, fonts, an audio device, and a compatible libmpv shared library are additional runtime requirements. On Ubuntu 24.04, `sudo apt-get install libmpv2 ffmpeg` supplies the media runtime and fixture generator; package names may differ on other distributions. The full Zed development package list also includes editor dependencies that this player does not need.

Xvfb can provide a display for a smoke test, but does not by itself supply GPU support. A virtual machine may require Mesa's software Vulkan driver (`mesa-vulkan-drivers`) and installed fonts (`fonts-dejavu-core`). A software-rendered smoke test cannot validate real GPU performance or audible output.

Install the desktop build dependencies and libmpv on Fedora 44 or newer.

```sh
sudo dnf install gcc gcc-c++ make clang cmake pkgconf-pkg-config \
  fontconfig-devel wayland-devel libxcb-devel libX11-devel libxkbcommon-x11-devel \
  openssl-devel mpv-libs
```

To build the RPM, install `rpm-build` and `desktop-file-utils`, then run `scripts/package-fedora.sh`. The RPM is written to `target/package-fedora/` by default.

### macOS

Install full Xcode and its macOS components; command line tools alone may omit the Metal compiler. Select the installation and verify the tools:

```sh
sudo xcode-select --switch /Applications/Xcode.app/Contents/Developer
xcrun --find metal
xcrun --find metallib
```

GPUI 0.2.2 builds Metal shaders and uses libclang to generate platform bindings. GitHub's macOS runners supply Xcode; the workflow checks the selected installation. Install a libmpv build matching the machine's architecture for playback. FFmpeg is needed only to generate fixtures. A real desktop session is needed to exercise the player. To build a self-contained `Flick.app` and DMG, see [Packaging for macOS](PACKAGING.md); the earlier development `Flick.app` and `Flick Preview.app` bundles in this record were local wrappers around a debug binary, and nothing here shows that they carried libmpv.

### Windows

Use stable Rust's MSVC target, Visual Studio C++ Build Tools, and the Windows SDK. GPUI 0.2.2 uses the SDK's **FXC** shader compiler for release builds, rather than DXC. If it is not discoverable, set `GPUI_FXC_PATH` to the full path of the SDK's `x64\fxc.exe`. The workflow locates an installed SDK explicitly; the dependency's built-in fallback hardcodes one SDK version.

Playback additionally needs a compatible x64/ARM64 libmpv DLL and its dependencies that match the application's architecture. Set `FLICK_MPV_LIBRARY` to its absolute path if the library is outside the platform's normal search paths; the same override works for `.so` and `.dylib` files. Build jobs do not download or distribute third-party DLL bundles. Verify their source, version, and distribution terms before packaging Flick.

## Automated checks

Run from the repository root:

```sh
cargo fmt --all -- --check
cargo check --locked --all-targets
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
cargo build --locked --release
```

The native workflow runs these checks separately on `ubuntu-latest`, `windows-latest`, and `macos-latest`. Tests run without launching the graphical application. The ignored libmpv integration test requires the media runtime and is not part of the default test pass. After generating the fixture below, run it on Linux/macOS with:

```sh
FLICK_AUDIO=null FLICK_TEST_VIDEO=/tmp/flick-test.mp4 \
  cargo test --locked playback::tests::real_playback -- --ignored --nocapture
```

Run all native regressions, including lifecycle/subtitle/EOF and paused seek image-content checks, by replacing the test filter with `playback::tests`.

The null audio device allows playback timing to progress without sound hardware. This test checks actual nonblack frames, playback progress, seeking, and media commands; it does not open a GPUI window or verify audible output.

## Reproducible local media

With FFmpeg's `libx264` and AAC encoders available:

```sh
bash scripts/make-test-video.sh /tmp/flick-test.mp4 --with-subtitles
cargo run --locked -- /tmp/flick-test.mp4
```

On macOS/Linux the script generates 12 seconds of 1280×720, 30 fps SDR BT.709 H.264 video, a quiet 440 Hz AAC audio track, and optional external SRT captions. It uses synthetic FFmpeg sources and refuses to overwrite existing output files. Generated media belongs outside the repository. Windows developers can generate the fixture in Git Bash or copy their own locally generated fixture from another machine.

Confirm the file's streams with:

```sh
ffprobe -v error -show_entries stream=codec_name,width,height,pix_fmt,color_transfer,color_primaries -of json /tmp/flick-test.mp4
```

To test MKV without acquiring another clip, remux the generated streams:

```sh
ffmpeg -nostdin -n -i /tmp/flick-test.mp4 -map 0 -c copy /tmp/flick-test.mkv
```

The basic fixture contains one audio track and no embedded subtitles. Create separate multi-track MP4/MKV fixtures before claiming track-switching coverage. Also test missing, malformed, unsupported, Unicode-named, and space-containing paths.

## Desktop acceptance pass

Perform this pass on each OS and record the OS version, architecture, GPUI version, libmpv version, GPU/driver, display backend, clip details, and outcome:

1. Open a clip through the file picker, command-line path, and drag and drop.
2. Confirm a moving, correctly colored picture and audible, synchronized audio. Resize repeatedly and verify letterboxing.
3. Pause and resume, seek forward and backward, change volume and mute, and change speed. Confirm controls and keyboard shortcuts match.
4. Toggle fullscreen and return to the normal window. Test the close button and clean process shutdown.
5. Load the generated SRT and verify captions. Use separate multi-track fixtures to change audio/subtitle tracks and disable captions.
6. Open another clip while one is playing. Try a missing file and then recover by opening a valid file.
7. Close and reopen the player. Confirm recents and an eligible resume position persist. Verify clips near their end do not reopen at a useless position.
8. Pause and measure resource use; play and resize for several minutes while watching memory. Retired video images must leave GPUI's sprite atlas.

For a headless Linux smoke test, record exactly which interactions and frame observations were automated. It cannot substitute for native Windows/macOS tests or for visual/audio assessment on physical hardware.

## Performance gate

Compare release builds of Flick, VLC, and mpv on the same machine, file, display resolution, output scaling, and decoder settings. Record cold and warm runs separately. Measure launch to first displayed frame, file open to first displayed frame, seek to stable playback, dropped frames, process memory, CPU use, and paused CPU use. Measure power consumption when supported by the machine. Include multiple runs and the range of results.

The repeatable software-path baseline is `FLICK_AUDIO=null bash scripts/benchmark.sh`: it generates a local 12-second 3840×2160/30 fps H.264 `testsrc2` fixture, builds/runs the release desktop binary with `--locked`, loops for 300 seconds, and removes the media afterward. Use `bash scripts/benchmark.sh 60 --size 1920x1080` for a shorter comparison, or `target/release/flick --benchmark VIDEO --seconds 300 --size 3840x2160 --interval-ms 16` for an existing local file. Set `FLICK_HWDEC=no` for a software-decoder comparison; the default is `auto-copy`. Keep fixture encoding, target size, decoder, interval, release settings, and machine load fixed when checking regressions. Repeat runs on an idle machine before setting numeric regression thresholds.

The measurement begins after the first software frame; startup is reported separately. Hardware-decoder status is captured both at that first submission and at the end, because initial auto-probing can report a candidate before falling back. The main `hardware_decoder` field is the final status. A deadline-based render tick defaults to 16 ms, skipping overdue ticks without catch-up bursts. `frames_presented` counts `Player::render` results containing a frame, not distinct decoded frames or visible display scanouts. `expected_frames` is source fps × measured wall time (an estimate for variable-rate sources); its difference from submissions is not an mpv dropped-frame counter. `render_call_ms` includes calls returning no frame, while `frame_render_ms` covers only frame-producing calls; both use nearest-rank p50/p95/p99/max. Rendering may overrun the requested duration by one call.

JSON CPU user/system seconds are process `getrusage` deltas during measurement, including libmpv worker threads; 100% average CPU means one occupied logical CPU, so values may exceed 100%. Linux RSS comes from `/proc/self/status` at roughly one-second intervals and the endpoints: the average is a sample-and-hold time-weighted estimate, and its covered time is reported. Sampling retains the current output frame, but does not model GPUI retaining/uploading it. Process peak RSS comes from `getrusage` and includes startup; sampled peak covers the measured window. RSS is reported in bytes. Other Unix platforms retain CPU and peak RSS but report sampled/average RSS as unavailable; Windows resource metrics are unavailable. Unavailable values are JSON `null`, never invented zeroes. The build profile label follows the normal debug-assertions setting (standard Cargo debug/release builds).

Drop counters include the initial and last mpv values, observed positive increases, observed decreases/resets, and unavailable-sample counts. Seeking/looping can reset mpv counters; per-tick accumulation preserves observed increases across detected resets but can miss drops at an unsampled boundary or a reset that catches up before the next sample. Treat these as observed lower bounds, not exact end-to-end frame loss. Property semantics follow the [mpv 0.37 manual](https://github.com/mpv-player/mpv/blob/v0.37.0/DOCS/man/input.rst).

This harness measures decode, software scaling/composition, output allocation, and polling overhead. GPUI upload/composition, interactive responsiveness, display scanout, audio synchronization, paused CPU, seek latency, native GPU presentation, and power still require separate native measurements. The sustained Linux baseline is recorded above; no VLC/mpv comparison was measured. Do not report FPS from a screen refresh callback as decoded FPS, or compare a CPU fallback against hardware decoding without identifying the difference.

## Upstream references

- [Published GPUI 0.2.2 package and feature dependencies](https://docs.rs/crate/gpui/0.2.2/source/Cargo.toml)
- [Published GPUI 0.2.2 native shader build requirements](https://docs.rs/crate/gpui/0.2.2/source/build.rs)
- [Published GPUI 0.2.2 macOS setup instructions](https://docs.rs/crate/gpui/0.2.2/source/README.md)
- [Zed Linux dependency installer at the package's recorded revision](https://github.com/zed-industries/zed/blob/69e2130295c2649963eb639fc70b4f2ee8ea1624/script/linux)
- [GPUI 0.2.2 BGRA image contract](https://docs.rs/crate/gpui/0.2.2/source/src/assets.rs)
- [libmpv rendering API](https://github.com/mpv-player/mpv/blob/master/include/mpv/render.h)
