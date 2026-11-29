# VLC feature parity

[VLC](https://www.videolan.org/vlc/) is the player most people compare any player with. This page compares Flick with VLC 3.0.24 for macOS (the current release on 2026-11-30), feature by feature, and records how fast each is where both can be measured. [IINA parity](IINA_PARITY.md) does the same for IINA.

Both play through FFmpeg, so they open the same formats. Flick also has things VLC does not: a library with Continue Watching, Shows, and Music, torrents with Watch Now, yt-dlp links, remote libraries over Tailscale, and the command center.

**Status:** *Have* means Flick has it. *Partial* means a smaller version exists, with what is missing in the notes. *Missing* means Flick does not have it. *Better* means Flick has it and goes past what VLC does, with the reason.

## Speed, measured

Measured on 2026-11-30 on an Apple M6 Mac mini running macOS 27.2, at a 1920×1080 display, with each pair run back to back. Flick is a release build of this branch (`runtime-shaders` feature, shipping 0.1.2 libmpv 0.42 and FFmpeg 9.0.2) on its default efficient scaling; VLC is the notarized `vlc-3.0.24-arm64.dmg`. Both windows were about 1920×965. The console session was screen-locked, so neither window was composited on a display; both still decoded and drew every frame (VLC's own frame counters and mpv's drop counters confirm it). CPU is the process's CPU time over 20 seconds after warm-up, as a percentage of one core; GPU is the average of `IOAccelerator`'s utilization over the same time. [Validation](VALIDATION.md) has the method and raw numbers.

| What | Flick | VLC 3.0.24 | |
| --- | --- | --- | --- |
| Convert 60 s of 1080p to H.264 MP4 | **5.0 s** (VideoToolbox) | 52.7 s (x264) | Flick 10× faster |
| Launch to first picture, 1080p H.264 | **866–878 ms** | 1053–1304 ms | Flick about 200 ms sooner |
| GPU busy, 1080p30 / 4K60 H.264 | **5%** / **5%** | 9% / 10% | Flick about half |
| CPU, 1080p30 H.264 | 5.0% | **4.0%** | VLC 1.25× less |
| CPU, 4K60 H.264 | 10.4% | **5.6%** | VLC 1.9× less |
| CPU, 4K30 HEVC 10-bit HDR10 | 6.0%, tone-mapped | **3.5%** | VLC 1.7× less |
| Energy impact (`top`), 1080p30 / 4K60 | 8.6 / 14.3 | **5.1** / **9.1** | |
| Memory, 4K60 H.264 | 238 MB | **207 MB** | |
| Dropped frames while playing | 0 | 0 | Flick drops a few as the window resizes at open |

What changed to get here: Flick used to copy every decoded frame back to memory, scale it in software, and upload it to GPUI, which took **140%** of a core for 4K60 H.264. Video now stays on the GPU from VideoToolbox to the screen (`gpu_present.rs`), GPUI no longer repaints the window for each frame or for the position while the controls are hidden, and standard-range video without effects is drawn in libmpv's single pass, straight to the screen, which halved the GPU time and took about 2 points of CPU off 4K60.

Where VLC still wins: CPU and energy. Nearly all of the difference is libmpv's OpenGL renderer running on Apple's OpenGL-on-Metal: Flick's render thread takes about 7.9% of a core at 4K60, most of it in the kernel, mapping each VideoToolbox frame into OpenGL and committing it to Core Animation. mpv's Vulkan output measured the same (13.2%), and this libmpv has no AVFoundation video output. libmpv's render API offers only OpenGL and software; a Metal render path in libmpv, or VideoToolbox frames handed straight to Core Animation, would close it.

## Playback

| VLC | Flick | Notes |
| --- | --- | --- |
| Play, pause, stop, seek, frame step both ways | Have | |
| Jumps of 3 s, 10 s, 1 min, 5 min | Have | Shift, plain, Alt, and Alt+Shift with the arrow keys. |
| Go to time | Have | Type it in the command center, or Playback › Go to Time. |
| Speed 0.25× to 16×, keeping the pitch | Have | And pitch in semitones, Alt+[ and Alt+]. |
| A–B loop, repeat one, repeat all, shuffle | Have | |
| Bookmarks | Have | Shift+B, and Playback › Bookmarks. Kept per video. |
| Playlist: open M3U, PLS, XSPF, ASX, WPL, CUE; save | Have | Saves M3U8. |
| Recently played | Have | File › Open Recent, and the History page. |
| Resume where you left off | Better | Also across machines for remote libraries. |
| Sleep timer, stop after this video, quit at the end | Have | Playback › Sleep Timer, `--play-and-exit`. |
| Record | Have | Shift+R records the stream as it plays, without re-encoding. |
| Several windows or instances | Have | `--new-instance` starts another Flick, as `open -n` does for VLC; each has one player window, as VLC for macOS has, and Flick adds picture in picture. |

## What it opens

| VLC | Flick | Notes |
| --- | --- | --- |
| Local files and folders | Have | |
| Network streams: HTTP, HLS, DASH, RTSP, RTMP, RTP, UDP, MMS, FTP, WebDAV | Have | Paste the address into the command center or pass it on the command line. |
| SRT streams | Missing | This libmpv's FFmpeg has no `srt://`; VLC's has. |
| SMB streams | Better | SMB shares are found and mounted from Network, then play as folders. VLC 3.0.24 for macOS has no SMB access module. |
| YouTube and other sites | Better | yt-dlp, kept current separately, where VLC's built-in Lua scripts often break. |
| Torrents | Better | VLC has none; Flick downloads and plays while downloading. |
| Blu-ray folders and ISOs | Partial | Main title through libbluray, as VLC; no BD-J menus. Encrypted discs need keys libbluray finds. |
| DVD | Partial | A `VIDEO_TS` folder plays its main title; this libmpv has no libdvdnav, so there are no menus or title choice. |
| Audio CD | Have | macOS mounts it as a folder, which plays. |
| Capture devices: cameras, microphones, screens | Partial | Listed in the command center and opened through AVFoundation. Not seen working live here: the test Mac's screen was locked and it has no camera. |
| UPnP and DLNA media servers | Have | Network › Media Servers. |
| SMB, AFP, NFS, WebDAV, SFTP shares | Have | Network › Shared Folders finds them and mounts them through the system. |
| Internet radio | Have | Network › Internet Radio, from radio-browser.info, with favorites. |
| Podcasts | Have | Network › Podcasts: search, subscribe, stream. |
| Archives | Have | libmpv plays files inside ZIP, RAR, and 7z archives through libarchive. |

## Video

| VLC | Flick | Notes |
| --- | --- | --- |
| Hardware decoding | Better | Zero-copy VideoToolbox to the screen; VLC also uses VideoToolbox. |
| Aspect ratio, crop, zoom, pan | Have | On the GPU: no CPU cost. |
| Rotate, flip, mirror | Have | Rotation metadata is followed too. |
| Deinterlace and its modes | Have | Off, Auto, VideoToolbox GPU, Yadif, Yadif 2×, Bwdif, W3FDIF, Edge, Kernel, Film (IVTC), Discard. |
| Brightness, contrast, saturation, gamma, hue | Have | libmpv's own controls on the GPU. |
| Video effects | Have | Sharpen, denoise, deband, film grain, blur, grayscale, sepia, invert, posterize, edges, vignette, psychedelic, wave, ripple. GPU shaders; most also work on the software renderer. |
| 360° video | Have | Turned on for spherical panoramas named as 360°, or from the Video panel; drag to look around. libmpv reports no spherical metadata, so a panorama without the name needs the panel. |
| HDR | Partial | HDR10 and HLG are tone-mapped to SDR on the GPU, as VLC does. No EDR (HDR on XDR displays) yet. |
| Screenshots | Have | To a file or the clipboard; Live Text too. |
| Logo and marquee overlays | Have | Settings › Overlays: text with the title, time, duration, or clock, and an image with its opacity, in a corner or the center. libmpv draws them on either renderer. |
| Magnifier, puzzle, video wall | Partial | Zoom and pan cover the magnifier; no puzzle or video wall. (VLC's wallpaper mode is Windows only.) |
| Quality | Better | High-quality scaling uses libmpv's Lanczos and linear-light downscaling. |

## Audio

| VLC | Flick | Notes |
| --- | --- | --- |
| Tracks, external audio, delay, output device | Have | |
| Equalizer with preamp and presets | Have | Ten bands, seven presets, saved presets. |
| Compressor, volume normalizer, spatializer, stereo widener | Have | Audio & subtitles › Effects. |
| Headphone virtualization | Have | Crossfeed. |
| Stereo mode: mono, left, right, reverse; karaoke | Have | |
| Channels and downmix; S/PDIF and HDMI passthrough | Have | Settings › Audio. |
| ReplayGain | Have | |
| Visualizations | Have | Eight: spectrum, waveform, frequencies, vectorscope, a meter, glowing trails in the spirit of Goom, a histogram, and the stereo field. VLC for macOS has five (spectrometer, scope, spectrum, VU meter, and Goom itself). |
| Gapless playback | Better | The next song waits in libmpv's own playlist, so the audio output plays straight on: it starts once for a whole album, and a recorded tone across two files has no break. VLC 3.0.24 closes and reopens its audio output for each file; its file output started over at the second song. |
| Spatial Audio | Better | VLC has none. |

## Subtitles

| VLC | Flick | Notes |
| --- | --- | --- |
| Tracks, files, automatic loading, encodings | Have | |
| Delay, and sync by marking | Have | Shift+H when a line is heard, Shift+J when shown, Shift+K to line them up. |
| Speed and frame rate | Have | Frame rate in Audio & subtitles. |
| Style: font, size, color, outline, background, position | Have | |
| A second subtitle track | Better | VLC 3 has one. |
| Online search | Have | OpenSubtitles, with a personal API key, as VLC's VLsub needs an account. |
| Teletext and DVB subtitles from a tuner | Missing | This FFmpeg has no libzvbi; DVB tuning is Linux only in libmpv. |

## Interface

| VLC | Flick | Notes |
| --- | --- | --- |
| Fullscreen, float on top, compact controls | Have | |
| Picture in picture | Better | VLC 3 for macOS has none. |
| Rebindable keys with a VLC keymap | Have | |
| Media keys and Now Playing | Have | |
| Global hotkeys | Better | ⌃⌥⌘ with Space, arrows, brackets, and M play, seek, skip, change the volume, and mute from any app (Settings › Playback). VLC for macOS has media keys only: its bundle has no global-hotkeys module (that is Windows and Linux). Flick's keys are fixed, where VLC on those platforms lets any action have one. |
| Messages (log) window | Have | Help › Messages. |
| Media information and codec statistics | Have | |
| Metadata editor | Have | Tags of songs and videos (MP4, MOV, M4A, MP3, FLAC, and others). |
| Skins | Better | Built-in styles (macOS, Windows 11, GNOME) and themes. VLC's skins are Windows and Linux only; its macOS bundle has no skins module. Neither loads skin files on a Mac. |
| Media library | Better | Continue Watching, Shows with next-episode play, Music by album and artist, History. |
| Translations | Missing | English only; every string is in code. VLC has about 100 languages. |
| Screen readers | Partial | VoiceOver speaks the title, pausing, the volume, status messages, and errors, and reads the menu bar, which has every player command. It can't move through the library or the player's buttons: GPUI 0.2.2 exposes no accessibility tree. VLC's Cocoa controls are readable. |

## Streaming, sharing, and control

| VLC | Flick | Notes |
| --- | --- | --- |
| Convert / Save | Better | H.264, HEVC, VP9, ProRes, AAC, MP3, FLAC, with VideoToolbox: 10× faster than VLC's default above. |
| Stream output | Partial | The playing file over HTTP, with seeking, at a link any player opens. No transcoding streams or RTSP/UDP output. |
| Chromecast | Have | Plus DLNA TVs, which VLC 3 can't send to. |
| Web interface | Better | A phone remote, and VLC's own HTTP API, so VLC remote apps work too. |
| RC interface | Have | mpv's JSON IPC socket, in Settings › Advanced. |
| Lua extensions | Have | mpv's Lua and JavaScript scripts, a larger catalog. |
| Command-line options and one instance | Have | `flick --help`. |
| Sharing a library to other computers | Better | Remote libraries over Tailscale; VLC has none. |

## Platforms

| VLC | Flick | Notes |
| --- | --- | --- |
| macOS | Partial | A release for Apple silicon; Intel Macs build from source. |
| Windows and Linux | Partial | Build from source; no packaged releases. GPU presentation is macOS only; they draw in software. |
| iOS, Android, tvOS | Missing | |

## What is left

Of 79 rows, Flick has or betters VLC in 66, has a smaller version of 9, and lacks 4. What would take it past VLC everywhere, by what each needs:

1. **CPU and energy for plain video.** Flick now uses half VLC's GPU time, but more CPU: libmpv maps each VideoToolbox frame into OpenGL on Apple's OpenGL-on-Metal. It needs a Metal render path in libmpv, or frames handed straight to Core Animation.
2. **A libmpv built with more of FFmpeg:** libdvdnav for DVD menus, libsrt for SRT streams, and libzvbi for teletext. The bundled libmpv is Homebrew's.
3. **Translations** (a string catalog for every screen) and a full accessibility tree for screen readers (AccessKit in GPUI).
4. **Packaged releases for Intel Macs, Windows, and Linux,** and GPU presentation on Windows and Linux. The release workflow, install script, and download links name one Apple-silicon DMG today.
5. EDR output for HDR on XDR displays, the puzzle and video-wall filters, transcoding stream output, and mobile apps.
