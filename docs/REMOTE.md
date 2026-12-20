# Serving a Flick library from a Mac mini

`flick-serve` is a headless server for a machine that keeps the storage, such as a Mac mini. Another Flick on the same [Tailscale](https://tailscale.com) network can browse its library and stream the original files from it. Files are not copied. The design is in [the remote library plan](REMOTE_PLAN.md).

**Status:** the server, this tool, the quality tiers, and the desktop side (pairing in **Settings → Sharing & Remote → Remote Libraries**, a library section per server, playback, subtitles, and the quality picker) are implemented and covered by loopback tests; the server was checked on a real Tailscale address, including from the desktop app's own "Share my library on Tailscale" switch (see [validation](VALIDATION.md#remote-library-integration-and-quality-tiers-on-2026-11-10)), and played from a MacBook (see [validation](VALIDATION.md#remote-playback-from-the-macbook-pro-on-2026-11-10)). Accepting downloads from paired Flicks is implemented, covered by loopback tests, and checked with `curl` on a real Tailscale address; it has not been used from a second machine yet (see [validation](VALIDATION.md#download-to-another-machine-and-onboarding-on-2026-11-10)). `hello`, pairing codes, wake info, `resume` and `audio_tracks` in the listing, `?audio=` tiers, and `status` and `pair-code` were checked with `curl` against the launchd agent on the Mac mini (see [validation](VALIDATION.md#remote-library-polish-on-2026-11-11)); no other Flick has paired by code or sent Wake to it yet. You can also check the server with `curl` or stock `mpv`, as shown below.

## What it does, and what it never does

- It listens **only on this machine's Tailscale address**. It refuses `0.0.0.0`, LAN addresses, and public addresses; `127.0.0.1` is allowed for local checks. Nothing is reachable from the Internet or from your LAN.
- Every request needs the **pairing token** (`Authorization: Bearer …`), except two: `GET /v1/hello`, which only says that a Flick is here, its name, and whether a pairing code is open, and `POST /v1/pair`, which trades a six-digit code the owner opened for the pairing string. Both are limited to 30 requests a minute from each address. A tailnet can include machines shared in by other people, so a Tailscale address on its own is not enough. Tokens and codes are compared in constant time.
- By default it serves files read-only: it never writes to your library or your settings, and writes only in its own state folder (see [Files it keeps](#files-it-keeps)). With `--allow-downloads` it also writes downloads into its download folder, deletes downloaded files when a paired Flick confirms the exact list, and keeps `remote-downloads.json` in its state folder; see [Accepting downloads from other Flicks](#accepting-downloads-from-other-flicks). It never writes to the desktop's `settings.json`.
- It speaks plain HTTP. Tailscale's WireGuard link already encrypts the traffic between the two machines. With `--web` it also speaks HTTPS on the same port, for browsers; see [Browsers](#browsers).

## Build

You need Rust (the repository pins 1.99.0 in `rust-toolchain.toml`). No Xcode, GPUI, libmpv, or FFmpeg is needed:

```sh
cargo build --locked --release --package flick-serve
./target/release/flick-serve --help
```

Copy `target/release/flick-serve` somewhere on your `PATH`, such as `/usr/local/bin`, if you like.

## Run it

Start Tailscale first and check the address:

```sh
tailscale ip -4          # for example 100.98.200.69
```

On macOS, with the Mac App Store or standalone Tailscale app, the CLI is `/Applications/Tailscale.app/Contents/MacOS/Tailscale`. `flick-serve` looks for `tailscale` on `PATH`, then that path, then `/usr/local/bin/tailscale`.

Then choose what to serve:

```sh
flick-serve --library                    # the videos in the desktop Flick's library
flick-serve --folder /Volumes/Media/Films --folder /Volumes/Media/Shows
```

`--library` reads the desktop app's `settings.json` read-only, so the desktop app can keep running. It finds the file the way the app does: `FLICK_SETTINGS_PATH` if set, else the app's configuration folder (`~/Library/Application Support/app.Flick.Flick/settings.json` on macOS). Posters come from the desktop's poster cache when it has one. Videos still downloading by torrent are listed but answer `409` until Flick has verified them.

`--folder` scans each folder and its subfolders for video files. Symbolic links, to files or folders, are not followed. Videos from `--folder` have no duration or size in pixels in the listing; those come from the desktop library.

One of `--library` or `--folder` is required.

At startup it prints one line of JSON to stdout and keeps running until Ctrl+C (or SIGTERM):

```json
{"listen":"100.98.200.69:47117","pairing":"flick-remote://100.98.200.69:47117/#3f1c…"}
```

With `--pair-code` the line also carries a six-digit code and its remaining seconds, `"pair_code":"483920","expires_in":600`; see [Pairing](#pairing).

Logs go to stderr. Set `RUST_LOG=flick=debug` for more detail. The token and pairing codes never appear in the logs; opening, using, and closing a code are logged without the code.

### Options

| Option | Default | Meaning |
| --- | --- | --- |
| `--library` | | Serve the desktop app's library. |
| `--folder PATH` | | Serve the videos in a folder; repeat for several. |
| `--bind IP:PORT` | Tailscale IPv4 address and `--port` | Listen here instead. Only Tailscale addresses (`100.64.0.0/10`, `fd7a:115c:a1e0::/48`) and loopback are accepted. |
| `--port PORT` | `47117` | Port when `--bind` is not given. Keep it fixed so paired Flicks keep working across restarts. |
| `--name NAME` | the computer's name (`scutil --get ComputerName`, else the host name) | The section title in the other Flick's library. |
| `--state-dir DIR` | Flick's data folder, in `remote`: `~/Library/Application Support/app.Flick.Flick/remote` on macOS, or `FLICK_DATA_DIR/remote` if that variable is set | Where the token, id salt, and progress are kept. |
| `--print-pairing` | | Print the pairing line for the saved token (making one if needed) and exit. Needs a fixed port, and Tailscale running unless `--bind` is given. |
| `--new-token` | | Replace the saved token. Every paired Flick must pair again. |
| `--pair-code` | | Open a six-digit pairing code at startup, valid for ten minutes, and print it in the startup line. Not with `--print-pairing`. |
| `--no-wake-info` | wake info on | Leave this machine's MAC and LAN IPv4 addresses out of the listing's `hardware`, so paired Flicks cannot offer to wake it with Wake-on-LAN. |
| `--web` | off | Let browsers list and play the library at [flick.mohtasham.dev/watch](https://flick.mohtasham.dev/watch); see [Browsers](#browsers). |
| `--web-origin ORIGIN` | | Another web origin whose pages may use the server, such as `http://localhost:4321` while working on the page; repeat for several. Needs `--web`. |
| `--ffmpeg PATH`, `--max-transcodes N` | found on `PATH` (then `~/.local/bin`, `/opt/homebrew/bin`, `/usr/local/bin`), `2` | The FFmpeg used for the quality tiers below Original, and how many transcodes may run at once. Without a working FFmpeg only Original is offered. `FLICK_FFMPEG` also names it. |

The library is re-read on every listing request, so a video added on the desktop appears the next time the other Flick refreshes, without restarting the server.

### Commands for a running server

Two subcommands talk to the server already running with the same state folder (give them the same `--state-dir`, before or after the subcommand). They find it through the `listen` file it writes at startup and the saved token, and each prints one line of JSON.

```sh
flick-serve status
flick-serve pair-code
```

`status` prints whether a server is running, and if so its address, name, video count (and how many are still downloading), qualities, capabilities, whether a pairing code is open, a summary of its transfers (counts by phase, shares, total rates and bytes; `null` without `--allow-downloads`), and the free space in its download folder, or in the state folder without downloads:

```json
{"running":true,"listen":"100.98.200.69:47117","server_name":"Mac mini","videos":214,"incomplete_videos":1,"transfers":{"total":2,"downloading":1,"seeding":1,"paused":0,"checking":0,"error":0,"shares":0,"download_bps":5242880,"upload_bps":0,"verified_bytes":…,"total_bytes":…},"free_bytes":812345678848,…}
```

With no server running it prints `{"running":false,…}` and exits with status 1. A server holds the state folder's lock while it runs, so a `listen` file left by a crash is not mistaken for a running server.

`pair-code` opens a new six-digit code on the running server, replacing any open one, and prints `{"pair_code":"…","expires_in":600,"listen":"…"}`. It asks the server through a route that needs the token and answers only connections from the server's own machine. It fails when no server is running; start one with `--pair-code` instead.

### Accepting downloads from other Flicks

By default the server is read-only. With `--allow-downloads`, paired Flicks may also start torrents here, follow and control them, and play them while they download. The design is in [the remote downloads plan](REMOTE_DOWNLOADS_PLAN.md).

```sh
flick-serve --folder /Volumes/Media/Films --allow-downloads --download-dir /Volumes/Media/Downloads
flick-serve --library --allow-downloads --share-root /Volumes/Media/Films --links
```

| Option | Default | Meaning |
| --- | --- | --- |
| `--allow-downloads` | off | Accept torrents from paired Flicks: resolve, start, pause, resume, and remove (deleting files only when the client echoes the exact file list). Unfinished downloads are listed and can be played while they download. Every other option below needs this one. |
| `--download-dir DIR` | Flick's data folder, in `Downloads` (`FLICK_DATA_DIR/Downloads` if that variable is set) | Where downloads go; each torrent gets its own `<infohash>` folder, link downloads go directly here. The client never chooses a path. The listing shows only this folder's name and free space. |
| `--share-root DIR` | none | A folder paired Flicks may browse and seed from; repeat for several. Only folders and video files inside these roots are shown. A symbolic link is resolved before the check, and anything outside a root answers `404` without naming a path. |
| `--links` | off | Accept link downloads (yt-dlp and HTTPS). Offered only when yt-dlp is found (`FLICK_YTDLP`, then `PATH`, then the usual install folders); otherwise the server logs why and leaves it off. |
| `--download-limit KIB`, `--upload-limit KIB` | unlimited | Speed limits in KiB/s for transfers on this server. |
| `--no-seeding` | seeding on | Stop sharing a download once it completes. |
| `--local-transfers` | off | Keep transfers off the Internet: no DHT, trackers, or port mapping, and listen on `127.0.0.1` only. For tests with explicit local peers. Without it, the server finds peers the way the desktop app does, since it is your own machine. |

A hidden `--peer IP:PORT`, repeatable, adds an explicit peer to every lookup and resume. It exists for tests with `--local-transfers` and does not appear in `--help`.

`flick-serve` refuses `--download-dir`, `--share-root`, `--links`, and the other options above without `--allow-downloads`. While a feature is off, its routes answer `403` with a message that names the desktop setting, Settings → Remote Libraries; for `flick-serve` the equivalent is the flag.

To run it at login with these options, pass them to the launchd installer after `--`, as in [Start at login with launchd](#start-at-login-with-launchd).

What paired Flicks may do is advertised in the listing's `capabilities` (`downloads`, `links`, `shares`, `stream-incomplete`) and `storage`; every command route checks again and answers `403` for anything not allowed. At most three torrent lookups and three link downloads run at once; more answer `429`. A lookup waits at most five minutes for peers.

Completed downloads join the listing: with `--folder`, the download folder is scanned with the other folders; with `--library`, the server keeps the paths it downloaded in `remote-downloads.json` in its state folder and lists them beside the desktop's library, whose `settings.json` stays read-only. A video still downloading is listed with `complete: false` and its verified `progress`; `GET /v1/media/{id}` serves its ranges from verified pieces only, waits up to 30 seconds for a missing piece, then answers `504` so the player can retry. Quality tiers below Original are not offered for an unfinished file.

The transfer state is kept in `transfers` inside the state folder. Stopping the server cancels running link downloads (their partial files are removed) and stops the transfers; they are restored, after verifying what is on disk, the next time it starts.

## Browsers

With `--web` (or **Allow browsers** in the desktop app), [flick.mohtasham.dev/watch](https://flick.mohtasham.dev/watch) can list and play the library from a browser on any device in the tailnet. The page is static and comes from the website; the browser talks to the server directly, so the videos never pass through the web host. The user guide's [Watching in a browser](USER_GUIDE.md#watching-in-a-browser) covers using it. Three things make it work:

- **HTTPS on the same port.** A page served over HTTPS may only call HTTPS servers, so the server also speaks TLS on its one port. Each connection's first byte decides: a TLS handshake starts with `0x16`, which no HTTP request does, so paired Flicks keep using plain HTTP and nothing about pairing changes. The certificate is this machine's Tailscale one, for `<machine>.<tailnet>.ts.net`, from `tailscale cert`. It is kept in `tls/` in the state folder and fetched again daily; `tailscale cert` renews it as it nears expiry. This needs HTTPS Certificates turned on in the DNS page of the Tailscale admin console, and, as with any certificate from Let's Encrypt, it lists the machine's Tailscale name in the public Certificate Transparency logs. Without a certificate the server still serves Flick's own clients and reports why browsers can't connect.
- **CORS** for `https://flick.mohtasham.dev` and each `--web-origin`, and for no other site. Preflights from those origins are answered before the token check, and Chrome's Private Network Access preflight is allowed.
- **Watch tickets.** A `<video>` or `<img>` element, and Safari's own HLS player, cannot send the bearer token. `POST /v1/watch`, with the token, answers `{"ticket": "…", "expires_in": 43200}`. The ticket stands in for the token as a path prefix for twelve hours: `/v1/w/<ticket>/media/<id>` reads `/v1/media/<id>`, and the same for `poster/`, `hls/`, and `subtitles/`. An HLS playlist's segment names are relative, so they stay under the prefix. A ticket only reads: any other method or route under `/v1/w/` answers 404. It is its expiry and an HMAC-SHA256 of the expiry keyed with the token, so the server keeps no state for it, and `--new-token` ends every ticket at once.

The page pairs like another Flick, with a six-digit code and `POST /v1/pair`, and keeps the token in the browser's local storage until **Sign Out**. It reads the listing's `video_codec` and each audio track's `codec` to decide whether the browser can play the original, and falls back to a transcode tier if it can't. It saves progress with `PUT /v1/progress/{id}`, so Continue Watching follows the person between browsers and Flicks.

With `--web`, the startup line has `web`, where browsers reach the server, and `watch`, the page with this server's address in its fragment, which the browser never sends to the web host; `status` has both too. If HTTPS could not start, the startup line has `web_problem` instead.

```json
{"listen":"100.98.200.69:47117","pairing":"flick-remote://…","web":"https://mac-mini.tail1234.ts.net:47117","watch":"https://flick.mohtasham.dev/watch#server=mac-mini.tail1234.ts.net:47117"}
```

## Pairing

Pair another Flick either with a six-digit code, or by pasting the pairing string.

### With a code

Open a code on the server with `flick-serve --pair-code` at startup, or `flick-serve pair-code` while it runs (the desktop's in-app server opens one from **Settings → Sharing & Remote → Remote Libraries**, below). The other Flick finds this one on the tailnet through `GET /v1/hello` and sends the code to `POST /v1/pair`, which answers with the pairing string.

- A code is six random digits and is valid for ten minutes. Opening a new one replaces the old one.
- Using it closes it. Five wrong codes close it too, and the server logs that.
- While no code is open, `POST /v1/pair` answers `404` with "No pairing code is open on that Flick…".
- Each address may make 30 requests a minute to `/v1/hello` and 30 to `/v1/pair`; more answer `429` with `Retry-After`.

With a launchd agent stdout is discarded, so use `flick-serve pair-code` from a terminal on the server to get a code.

#### In the desktop app

While **Share my library on Tailscale** is on and the server is running, **Settings → Sharing & Remote → Remote Libraries** has a **Pairing code** row under the pairing string. It says that other Flicks find this Mac by its name (the name in `hello`) and type a code shown there.

- **Show Pairing Code** opens a code and shows its six digits large, with "Expires in N min", **Copy**, and **New Code**. New Code replaces the open code; the old one stops working.
- When the code is used, expires, or takes five wrong tries, the row goes back to **Show Pairing Code**.
- Turning sharing off, or anything that restarts the server (New Token, or turning on downloads for paired Flicks), closes the code at once.
- The second onboarding screen, **Share this library?**, shows the same row once sharing starts.

Each start of the in-app server makes one set of codes and gives it to the server, so `flick-serve pair-code --state-dir "<data folder>/remote"` opens a code on the in-app server too. The app then stops showing its own code, because that one was replaced.

### With the pairing string

The pairing string is `flick-remote://<address>:<port>/#<token>`. The token is in the `#` fragment, so pasting the string into a browser by mistake never sends it to a server.

```sh
flick-serve --print-pairing
```

prints it again at any time, including while the server is running. Give it the same `--state-dir`, and the same `--port` or `--bind`, as the running server, or it prints a different address or makes a new token.

On the other Mac, open Flick's **Settings → Sharing & Remote**, find **Remote Libraries**, choose **Add Server…**, paste the string, and choose **Add**. The row then shows the server's address and "Online · N videos", "Offline", or "Wrong token. Pair again". Pasting a string for an address that is already paired replaces its token.

Treat the string like a password. To revoke every paired Flick, run `flick-serve --new-token --print-pairing` and restart the server.

## Start at login with launchd

`scripts/install-flick-serve.sh` installs a launchd agent for the current user from [packaging/macos/com.flick.serve.plist](../packaging/macos/com.flick.serve.plist):

```sh
cargo build --locked --release --package flick-serve
scripts/install-flick-serve.sh                                     # serves --library
scripts/install-flick-serve.sh -- --folder /Volumes/Media/Films     # or folders
scripts/install-flick-serve.sh -- --folder "$HOME/Movies" --allow-downloads \
  --download-dir "$HOME/Movies/Downloads" --share-root "$HOME/Movies" --links
scripts/install-flick-serve.sh --print -- --folder …               # show the plist, install nothing
scripts/install-flick-serve.sh --uninstall                          # stop and remove it
```

Everything after `--` is passed to `flick-serve`: `--library` or `--folder` (repeatable), and the options from [Accepting downloads](#accepting-downloads-from-other-flicks) (`--allow-downloads`, `--download-dir`, `--share-root`, `--links`, the speed limits, `--no-seeding`), `--name`, `--port`, `--bind`, `--state-dir`, `--ffmpeg`, `--max-transcodes`, and `--no-wake-info`. The installer refuses `--pair-code` (nobody reads the agent's stdout; run `flick-serve pair-code` instead), `--print-pairing`, `--new-token` (it would revoke every paired Flick at every restart), and the `status` and `pair-code` subcommands.

The installer:

- copies the binary to `~/.local/bin/flick-serve` (`--no-copy` runs it in place), so rebuilding or deleting the checkout leaves the running server alone. Run the installer again after a rebuild to update it. Without `--binary` it takes `target/release/flick-serve` from the repository if it is built, else `flick-serve` on `PATH`;
- writes `~/Library/LaunchAgents/com.flick.serve.plist`, checks it with `plutil -lint`, stops a running agent, and starts the new one with `launchctl bootstrap`;
- waits up to 30 seconds for `flick-serve status` (with the same `--state-dir`) to report the server, prints that line, and exits with 1 if the server did not answer.

The agent:

- has the label `com.flick.serve`, starts at login, and restarts after the server stops for any reason: a crash, a `kill`, or Tailscale not being connected yet right after login. launchd waits until 30 seconds after the previous start (`ThrottleInterval`);
- runs `flick-serve` inside `caffeinate -is`, so the Mac does not idle-sleep while serving (`--no-caffeinate` leaves sleep alone);
- has `~/.local/bin`, `/usr/local/bin`, and `/opt/homebrew/bin` on its `PATH`, for yt-dlp, FFmpeg, and the `tailscale` CLI;
- writes logs to `~/Library/Logs/Flick/flick-serve.log`, without colour codes (`NO_COLOR=1`). The file is not rotated;
- discards stdout, because the startup line contains the token. Use `flick-serve --print-pairing` for the pairing string and `flick-serve pair-code` for a code, with the same `--state-dir` as the agent.

Check it with:

```sh
launchctl print gui/$(id -u)/com.flick.serve | grep -E 'state =|pid =|runs =|last exit'
flick-serve status                      # add --state-dir if the agent has one
curl http://$(tailscale ip -4):47117/v1/hello
tail -f ~/Library/Logs/Flick/flick-serve.log
launchctl kickstart -k gui/$(id -u)/com.flick.serve   # restart it now
```

A launchd agent runs only while you are logged in. For a Mac mini without a display, turn on automatic login (**System Settings → Users & Groups → Automatically log in as**), or keep a session logged in.

If your media is on an external drive, macOS may ask the first time whether `flick-serve` may access removable volumes. Answer in **System Settings → Privacy & Security → Files and Folders**, or grant it Full Disk Access.

### Checked on the Mac mini on 2026-11-11

Installed on the Mac mini (macOS 27.2, Tailscale address `100.98.200.69`) with:

```sh
cargo build --locked --release --package flick-serve
scripts/install-flick-serve.sh -- --folder "$HOME/Movies/flick-test" --allow-downloads \
  --download-dir "$HOME/Movies/flick-test/downloads" --share-root "$HOME/Movies/flick-test" --links
```

- The installer copied the binary to `~/.local/bin/flick-serve` and printed `Running: {…"listen":"100.98.200.69:47117",…"running":true,"server_name":"Mohtasham’s Mac Mini","state_dir":"…/app.Flick.Flick/remote",…"capabilities":["downloads","stream-incomplete","links","shares"],…"videos":3}`.
- `launchctl print gui/501/com.flick.serve` showed `state = running` with `program = /usr/bin/caffeinate`; `pmset -g assertions` listed caffeinate's `PreventUserIdleSystemSleep` and `PreventSystemSleep` on behalf of `flick-serve`.
- `curl http://100.98.200.69:47117/v1/hello` answered `{"protocol":1,"server_name":"Mohtasham’s Mac Mini","pairing_open":false}` with 200; `/v1/library` without the token answered 401. `flick-serve pair-code` opened a code (`"expires_in":599`), after which `hello` said `"pairing_open":true`.
- `launchctl kickstart -k` restarted it (`runs = 2`). After `kill <pid>` (SIGTERM), `status` said `"running":false`; launchd started it again and it answered 21 seconds later (`runs = 3`). After `kill -9` it answered again 21 seconds later (`runs = 4`, `last terminating signal = Killed: 9`), with one caffeinate left.
- `--uninstall` printed `Stopped com.flick.serve` and `Removed …/com.flick.serve.plist`. Afterwards `launchctl print` could not find the service, no `flick-serve` process was left, `status` said `"running":false`, and `curl` could not connect.
- It was installed again the same way and left running.
- Later the same day it was reinstalled from a build of `0b47629`, which reads MAC addresses from `networksetup`, and left running; the listing's `hardware` then named the Ethernet and Wi-Fi ports' addresses instead of macOS's placeholder `02:00:00:00:00:00` (see [validation](VALIDATION.md#remote-library-polish-on-2026-11-11)).

## Keep the Mac mini awake and reachable

The server is only reachable while the Mac is awake and Tailscale is connected on both machines.

- `caffeinate -is` in the launchd agent stops idle sleep while the server runs.
- The desktop app's in-app server does the same while **Keep this Mac awake while sharing** is on (Settings → Sharing & Remote → Remote Libraries, on by default, macOS only): it holds `caffeinate -i -w <Flick's pid>` while the server runs, ends it when sharing stops or the switch is turned off, and the assertion also ends if Flick quits or crashes. The display can still sleep.
- To stop sleep entirely, use **System Settings → Energy → Prevent automatic sleeping when the display is off**, or `sudo pmset -a sleep 0` (display sleep is fine: `sudo pmset -a displaysleep 10`).
- **Start up automatically after a power failure** in the same settings pane brings it back after an outage.
- In the Tailscale app, enable **Launch at login** (or run `tailscaled` as a system daemon), so the tailnet address exists before the server starts.

## Check the link with `tailscale ping`

From the MacBook:

```sh
tailscale ping mohtashams-mac-mini
```

`pong from … via 192.168.1.20:41641` means a **direct** path: on the same LAN that comfortably carries the original file of a 4K remux. `via DERP(…)` means the traffic is **relayed** through a Tailscale server, which is slower and varies; expect it to struggle with high bit rate files. Away from home, the Mac mini's home upload speed is the ceiling either way.

## Check it with curl or mpv

With the pairing line's address and token:

```sh
TOKEN=…            # the part after /# in the pairing string
SERVER=http://100.98.200.69:47117

curl -s -H "Authorization: Bearer $TOKEN" "$SERVER/v1/library" | python3 -m json.tool
curl -sI -H "Authorization: Bearer $TOKEN" "$SERVER/v1/media/<id>"
curl -s -H "Authorization: Bearer $TOKEN" -H 'Range: bytes=0-99' "$SERVER/v1/media/<id>" | xxd | head
mpv --http-header-fields="Authorization: Bearer $TOKEN" "$SERVER/v1/media/<id>"
```

Do not put the token in a URL; only the `Authorization` header is accepted.

## HTTP interface

All paths are under `/v1` and need the bearer token, except `hello` and `pair`. Every error is JSON, `{"message": "…"}`. The types are in `crates/flick-remote/src/protocol.rs`.

Without the token, rate-limited to 30 requests a minute per address and route (`429` with `Retry-After` beyond that):

| Request | Answer |
| --- | --- |
| `GET /v1/hello` | `{"protocol", "server_name", "pairing_open"}`. Nothing about the library. |
| `POST /v1/pair` `{"code"}` | `{"pairing": "flick-remote://…"}` for the open code, which is then closed. Spaces and dashes in the code are ignored. `403` for a wrong code, saying how many attempts are left; the fifth closes the code. `404` while no code is open or after it expired, `400` for a body that is not `{"code"}`. |

With the token:

| Request | Answer |
| --- | --- |
| `GET /v1/library` | Protocol version, server name, available qualities, `hardware` (this machine's MAC and LAN IPv4 addresses for Wake-on-LAN, at most eight of each, Ethernet ports first even when unplugged, or `null` with `--no-wake-info` or when none are found), and the videos: opaque id, title, file name, size, duration, size in pixels, MIME type, episode, `complete`, whether a poster exists, sidecar subtitles, embedded subtitle and audio tracks once ffprobe has read the file (`audio_tracks`: `track`, `language`, `title`, `channels`), and `resume`, the progress last saved here by any Flick, when there is one. |
| `GET`/`HEAD /v1/media/{id}` | The file. One `Range` per request (`206` with `Content-Range`), `Accept-Ranges: bytes`, `Content-Length`, `Content-Type`, a strong `ETag` from size and modification time, and `If-Range`. Several ranges, or a range outside the file, get `416`. Streamed from disk with a 64 KiB buffer. `409` while a torrent file is unverified, except a download this server runs with `stream-incomplete`: its ranges come from verified pieces, with `504` after a 30-second wait. |
| `GET /v1/poster/{id}` | The poster PNG, or `404`. |
| `GET /v1/subtitles/{id}` | Sidecar subtitle files: same name as the video, optionally with a language part (`Film.en.srt`), with extension `.srt`, `.ass`, `.ssa`, `.vtt`, or `.sub`. |
| `GET /v1/subtitles/{id}/{n}` | Subtitle file `n` from that list. |
| `GET /v1/hash/{id}` | `{"hash": "<16 hex digits>"}`, the OpenSubtitles movie hash. `422` for files under 64 KiB, `409` while a torrent file is unverified. |
| `GET`/`PUT /v1/progress/{id}` | Playback position, `{"position", "duration", "finished", "updated"}`. `GET` is `404` when nothing is saved. `PUT` answers with what is stored: an `updated` more than a minute older than the stored value is not applied; within a minute, the newest `PUT` wins. `updated: 0` means now. |
| `GET /v1/subtitles/{id}/embedded/{track}` | A text subtitle stream inside the file as WebVTT, extracted by FFmpeg and kept in `subtitles/` in the state folder. |
| `GET /v1/hls/{id}/{quality}/index.m3u8`, `init.mp4`, `{n}.m4s` | A transcode tier as HLS. `?audio=<track>` picks an audio stream from the video's `audio_tracks`; the playlist then names its init file and segments with the same query, and that track gets its own transcode job, which counts toward `--max-transcodes`. Without it, or with `audio=0`, the first audio track is used. An unknown track is `404`; anything but a plain number is `400`. |

With downloads allowed, the listing also has `capabilities` and `storage` (`free_bytes`, `download_folder_name`), and each video has `progress` from 0 to 1. These routes answer `403` unless the listing advertises the capability in brackets:

| Request | Answer |
| --- | --- |
| `POST /v1/transfers/resolve` `{"input"}` [downloads] | The torrent's infohash, name, and files. `input` is a magnet link, a 40-digit infohash, an `https://` link to a `.torrent` file, or `base64:` and the file's bytes (at most 16 MiB); anything else, such as a path, is `400`. `429` when three lookups already run; `504` when no peer supplied the details within five minutes. |
| `POST /v1/transfers` `{"input", "files": [index]}` [downloads] | `201` `{"id": "<infohash>"}`. An empty `files` selects every file. `409` when this server already has the torrent. |
| `GET /v1/transfers` [downloads] | Every transfer: phase (`checking`, `downloading`, `paused`, `seeding`, `error`), verified and total bytes, checked bytes, uploaded bytes, peers, rates, and its files with their `path`, verified bytes, and library `video_id`. |
| `POST /v1/transfers/{id}/pause`, `/resume`, `/v1/transfers/pause-all`, `/resume-all` [downloads] | `204`. |
| `DELETE /v1/transfers/{id}` `{"delete_files", "confirm": [path]}` [downloads] | `204`. With `delete_files`, `confirm` must list every selected file's `path` exactly; otherwise `409` with the current list in `files`, and nothing is deleted. |
| `POST /v1/fetches` `{"url"}`, `GET /v1/fetches`, `DELETE /v1/fetches/{id}` [links] | Link downloads into the download folder: `201` `{"id"}`, the list with phase, bytes, speed, errors, and saved video ids, and `204` on cancel. `429` when three already run. |
| `GET /v1/browse?dir=` [shares] | Folders and video files. `dir` is empty for the allowed roots by name, else `<root name>/<relative path>`; anything outside a root is `404` "No such folder on this server." |
| `POST /v1/shares` `{"dir"}` [shares] | `201` with the `infohash` and `magnet` of the seeded folder or file. |

Apart from `hello` and `pair`, a request without the token is `401`, even for a path that does not exist. An unknown id or path is `404`. Ids are SHA-1 of a random per-server salt and the file's canonical path, so they stay the same across restarts and never reveal a path.

## Files it keeps

In the state folder (`--state-dir`):

| File | Contents |
| --- | --- |
| `token` | The pairing token, mode 0600. |
| `salt` | The id salt, mode 0600. Deleting it changes every id; paired Flicks then need a refresh and lose remote progress. |
| `progress.json` | Saved positions by video id. |
| `serve.lock` | Held while a server runs, so two servers cannot share the folder. |
| `listen` | While a server runs: `{"listen": "ip:port", "pid": n}`, for `flick-serve status` and `pair-code`. Removed when it stops. |
| `subtitles/` | Embedded subtitles extracted as WebVTT. Kept to 256 MB: the least recently used entries are removed first, at startup and after each new one. |
| `transcode/` | Folders of running transcodes, removed when each stops. Job folders an earlier run left are removed at startup; anything else there is capped at 256 MB, oldest first. |
| `transfers/` | With `--allow-downloads`: the transfer session's state, restored at the next start. |
| `remote-downloads.json` | With `--allow-downloads --library`: the completed downloads it lists beside the desktop's library. |

The desktop Flick keeps its cached listings of paired servers (`<server id>.json`) and downloaded subtitles in `remote-listings` beside this folder, so the caps above never touch them. Pruning `subtitles/` here removes only the `.vtt` files and temporary files the server wrote.

## Troubleshooting

- **"Could not find this machine's Tailscale address"**: Tailscale is not running or not logged in. Run `tailscale status`. Or pass `--bind` with the address.
- **"… is not a Tailscale address"**: `--bind` must be a `100.x.y.z` Tailscale address (or `127.0.0.1` for a local check).
- **"Another Flick server is already using …"**: a server, often the launchd agent, already runs with this state folder. Stop it with `scripts/install-flick-serve.sh --uninstall`, or use another `--state-dir`.
- **401 on every request**: the token does not match. Copy the pairing string again with `flick-serve --print-pairing`.
- **"No pairing code is open on that Flick"**: open one with `flick-serve pair-code` on the server. A code lasts ten minutes and closes after five wrong tries.
- **429 from `/v1/hello` or `/v1/pair`**: more than 30 requests in a minute from one address. Wait a minute.
- **Playback stutters away from home**: check `tailscale ping`; a relayed path or a slow home upload cannot carry a high bit rate original.
