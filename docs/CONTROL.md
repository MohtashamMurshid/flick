# Playback remote

`flick-control` exposes one running player's playback controls over HTTP. A phone
on the same network can open the server address in its browser and enter the
configured password. The browser keeps the password for that tab in
`sessionStorage`. In a VLC remote app, enter the Flick server's IP address and
port, leave the username blank if the app allows it, and use the same password.

The listener uses plaintext HTTP. Use it on a network you trust. Submitting a
command confirms that Flick queued it. The next playback snapshot shows what
the player applied.

## Host application

Start `ControlServer::start(ControlOptions { bind, password, name })` on a Tokio
runtime with I/O and timers enabled. Use `ControlHandle::local_addr()` to find the
assigned address when binding port zero. The player drains `try_recv()` and
publishes snapshots through `set_status()`, `set_queue()`, `set_library()`, and
`set_poster()`. Setters take a short snapshot lock, and HTTP handlers serialize
responses after releasing it.

Queue indexes are zero-based. Library and poster IDs are opaque strings chosen
by the application. Set `Status::poster_id` to the ID of the current artwork.
Publishing empty poster bytes removes that ID. The server assigns the status
revision and advances it when any snapshot changes.

The command queue holds 64 entries. A full queue returns HTTP 503. Dropping the
handle signals shutdown. Await `ControlHandle::shutdown()` to wait for the
listener to close.

## JSON API

Send `Authorization: Bearer <password>` or use HTTP Basic with any username and
the configured password. `GET /health` returns `ok` without credentials.

| Endpoint | Response |
| --- | --- |
| `GET /` | Embedded browser remote. A browser navigation without credentials gets an HTTP 401 with the sign-in form. |
| `GET /api/status` | The [playback snapshot](../crates/flick-control/src/model.rs) plus the server name and revisions for the queue, library, and poster data. |
| `GET /api/queue` | Array of items in playback order. Each has a `title` and a `duration` in seconds or `null`. |
| `GET /api/library?q=<text>` | Array of items with `id`, `title`, and `duration`. Search uses case-insensitive title substring matching. Omit `q` for the whole library. |
| `GET /api/poster/<id>` | PNG bytes or HTTP 404. URL-encode the ID as one path segment. |
| `POST /api/command` | HTTP 202 and `{"accepted":true}` when the command is queued. The JSON body is limited to 4 KiB. |

With `?since=<revision>&wait=<seconds>`, status waits if the supplied revision
matches the current one. The server caps the wait at 25 seconds. It returns HTTP
200 with the latest snapshot on a change or when the wait expires. A different
revision returns immediately, including when reconnecting after a server restart.

Commands use snake_case names and a `value` field for payloads. For example,
`{"command":"toggle_pause"}`, `{"command":"seek","value":30}`,
`{"command":"select_subtitle","value":null}`, and
`{"command":"enqueue","value":"film/one"}`. Follow the
[command enum](../crates/flick-control/src/model.rs) for all command payloads.
API errors have an `error` string. Unauthenticated API clients receive HTTP 401
with a Basic challenge.

## VLC compatibility

`GET /requests/status.json` exposes transport state, elapsed time and length in
whole seconds, position as a fraction, volume on VLC's 0–512 scale, fullscreen,
random, loop (queue repeat), repeat (single-file loop), rate, and the current
playlist ID. Buffering reports as
`playing`. Volume reports the saved level even while muted. The title and
filename metadata both use the display title.

Set `command` in the query string to control playback. The response contains the
latest published state, which may precede application of the command.

| VLC query | Flick operation |
| --- | --- |
| `pl_pause`, `pl_forcepause`, `pl_forceresume` | Toggle pause, pause, or resume. |
| `pl_play`, `pl_play&id=<id>` | Resume playback or play a zero-based queue index. |
| `pl_stop`, `pl_next`, `pl_previous` | Stop or move through the queue. |
| `seek&val=<value>` | Seconds, a signed offset such as `+10`, a duration percentage such as `50%`, or a timecode such as `1h2m3s`. Percentage seeks require a known duration. |
| `volume&val=<value>` | Set an absolute or signed relative level. 256 is 100% and 512 is 200%. A percent suffix uses Flick's percentage. |
| `fullscreen`, `rate&val=<rate>` | Toggle fullscreen or set a positive playback multiplier. |
| `audio_track&val=<id>`, `subtitle_track&val=<id>` | Select a player track ID. Use `-1` for off. |
| `pl_random`, `pl_loop`, `pl_repeat` | Toggle shuffle, queue repeat, or single-file loop. |

Encode `+` as `%2B` and `%` as `%25` when building a query. VLC toggles and
relative volume use the last published value. Wait for the updated status before
issuing another dependent command.

`GET /requests/playlist.json` returns a root node with a Playlist child and a leaf
for each item. Leaf IDs are strings containing the zero-based queue index, so
they can change when the queue changes. The selected leaf has
`"current":"current"`, and status reports `currentplid: -1` when no queue item
is active. The `flick://queue/<index>` URIs are identifiers. Unknown item
durations use `-1`.

The VLC endpoints cover playback and queue selection. File browsing, playlist
editing, streaming, and VLC statistics are outside this interface.
