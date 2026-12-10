# Google Cast library

`flick-cast` provides receiver discovery, Cast V2 playback control, and an HTTP server for local media. It runs on Tokio and has no desktop dependencies.

## Send a local clip

```rust
use std::{path::Path, time::Duration};

use anyhow::Context;
use flick_cast::{CastSession, LoadRequest, MediaServer, ServedMedia, discover, local_ipv4_for};

async fn cast_clip(path: &Path) -> anyhow::Result<(MediaServer, CastSession, ServedMedia)> {
    let devices = discover(Duration::from_secs(3)).await?;
    let device = devices.first().context("no Cast device found")?;
    let host = local_ipv4_for(device.address)?;

    let server = MediaServer::start(0).await?;
    let media = server.serve_file(path, host).await?;
    let session = CastSession::connect(device).await?;
    session
        .load(LoadRequest::new(&media.url, &media.content_type))
        .await?;
    Ok((server, session, media))
}
```

Display the discovered devices by friendly name and keep the device ID for selection. Discovery browses `_googlecast._tcp.local.` for the requested duration.

The receiver fetches media directly over HTTP. Keep the server and token available while playback or seeking can still need the file. An IPv4 route from the receiver to the sender and an open path through the sender's firewall are required. The server issues a random URL for each file or byte resource. Anyone with the URL can fetch it while the token is registered. `remove` revokes the URL for future requests.

Use `cast_compatible` with the file extension or MIME type and the codec names. It distinguishes standard direct-play combinations, HEVC or AV1 combinations that depend on the receiver, and formats that need conversion. Profile, resolution, and bitrate limits depend on the device. The application supplies any remuxing, transcoding, or conversion from SRT to WebVTT.

## Browsers

A browser that opens a served file's URL, or an HLS playlist's URL in a served folder, as a page gets a player page instead of the bytes. The server tells a page load from a media request by `Sec-Fetch-Dest: document`, or, from browsers without Fetch Metadata, by an `Accept` header that names `text/html`. Everything else gets the media, including the page's own `<video>` element, hls.js, VLC, and Cast receivers, so one link works everywhere. Those URLs answer with `Vary: Sec-Fetch-Dest, Accept`.

`set_page` gives the page a title, the original's codecs, and the path of an HLS conversion on the same server. The page asks the browser's `canPlayType` about the container and codecs, plays the file when the browser can, and otherwise plays the conversion. It also switches to the conversion when the file fails before showing a picture, or plays as sound alone. Without `set_page`, the page shows the file name and asks about the container alone. `start_with` adds the application's routes, such as that conversion, to the server; they must avoid `/media` and `/web`. HLS plays natively in Safari and through hls.js 1.7.4 (`/web/`, Apache License 2.0) elsewhere, since other browsers' native players show a growing playlist as live with no timeline. Event playlists in a served folder get `#EXT-X-START:TIME-OFFSET=0`, so players start them at the beginning rather than near the end. The controls are Flick's browser player from `packages/player`, served at `/web/flick-player.js` and `/web/flick-player.css`, the same player as flick.mohtasham.dev/watch. When playback stops or waits ten seconds for data, the page asks the server whether the link still exists, and says that Flick stopped streaming if it doesn't. The page's Content Security Policy allows scripts and styles only from the server.

To send subtitles, register WebVTT bytes with `serve_bytes` and `text/vtt`. Put the resulting URL in a `TextTrack` and include the track's ID in `LoadRequest::active_track_ids` to enable it on load. File and subtitle responses have CORS headers and support byte ranges.

## Track receiver playback

`CastSession::subscribe` returns a watch receiver for media state, device volume, and disconnects. `status` requests a fresh snapshot. Media positions in updates are the seconds last reported by the receiver. `stop` stops the current media, `stop_receiver` shuts down the Default Media Receiver, and `close` disconnects the sender. Playback can continue on the receiver after `close` if the media URL stays available.

Cast devices use self-signed TLS certificates. The session uses TLS and verifies the handshake signature with the presented certificate. The local device's identity and certificate chain are unauthenticated.
