# VLC feature parity

[VLC](https://www.videolan.org/vlc/) is the player most people compare any player with. This page compares Flick with VLC 3.0.24 for macOS (the current release on 2026-11-30), feature by feature, and records how fast each is where both can be measured. [IINA parity](IINA_PARITY.md) does the same for IINA.

Both play through FFmpeg, so they open the same formats. Flick also has things VLC does not: a library with Continue Watching, Shows, and Music, torrents with Watch Now, yt-dlp links, remote libraries over Tailscale, and the command center.

**Status:** *Have* means Flick has it. *Partial* means a smaller version exists, with what is missing in the notes. *Missing* means Flick does not have it. *Better* means Flick has it and goes past what VLC does, with the reason.

## Speed, measured

Measured on 2026-11-30 on an Apple M6 Mac mini running macOS 27.2, at a 1920×1080 display, with each pair run back to back. The decoder service and WindowServer columns are those processes' CPU while each player played; they are part of what playing costs. Flick is a release build of this branch (`runtime-shaders` feature, shipping 0.1.2 libmpv 0.42 and FFmpeg 9.0.2) on its default efficient scaling; VLC is the notarized `vlc-3.0.24-arm64.dmg`. Both windows were about 1920×965. The console session was screen-locked, so neither window was composited on a display; both still decoded and drew every frame (VLC's own frame counters and mpv's drop counters confirm it). CPU is the process's CPU time over 20 seconds after warm-up, as a percentage of one core; GPU is the average of `IOAccelerator`'s utilization over the same time. [Validation](VALIDATION.md) has the method and raw numbers.

Flick plays a video through one of two engines. **AVFoundation**, Apple's own, takes local MP4 and MOV files VideoToolbox decodes in hardware (H.264, HEVC, ProRes, and AV1 where the chip has it) with up to one sound track and no chapters. For these files, an audio tap in Flick handles volume above 100% (with a soft limiter), the ten-band equalizer and preamp, and stereo modes on two-channel tracks; it is attached only when one of them is on. Flick also remuxes indexed MKV and WebM files to fMP4 HLS on demand for it: H.264, HEVC, VP9, and AV1, when the Mac decodes the video in hardware. The default audio track is copied bit for bit when AVFoundation plays it (AAC, AC-3, E-AC-3, Opus, FLAC, ALAC, MP3, and PCM); anything else the bundled FFmpeg decodes (DTS including DTS-HD Master Audio, Dolby TrueHD, Vorbis, MPEG Layer II; DTS:X and Atmos as their 7.1 beds, as libmpv and VLC play them) reaches it as PCM, losslessly, at the track's own rate and channel layout, up to 7.1, cut at sample-exact segment boundaries. MPEG transport streams (`.ts`, `.m2ts`, `.mts`: broadcast recordings, AVCHD, Blu-ray rips), MPEG program streams (`.mpg`, `.vob`), AVI, and FLV go the same way through Flick's own demuxers when they hold H.264, HEVC, or MPEG-2 video: AAC (ADTS or LATM), AC-3, E-AC-3, MP3, and MP2 are copied, and DTS (with DTS-HD), Dolby TrueHD, Blu-ray LPCM, 7.1 E-AC-3 (with dependent substreams), and PCM are decoded as in MKV, keeping picture and sound together across clock wraps and spliced recordings. Interlaced video (MPEG-2, and H.264 coded as MBAFF frames or as separate fields, which Flick pairs into frames) is deinterlaced on the GPU with VLC's default method, X, while automatic deinterlacing is on. VideoToolbox has no hardware decoder for either here, and its software decoders cost about twice what Flick's does, so AVFoundation gets only the sound and Flick decodes the picture with its bundled FFmpeg, in bursts, shown at AVFoundation's clock. When a remuxed file has more than one sound track AVFoundation can take, each is served as an HLS alternate rendition, and choosing another switches in AVPlayer itself, keeping the picture, position, pause, and subtitles. Flick draws subtitles over AVFoundation's picture: MP4/MOV `mov_text`, MKV text tracks, SRT and WebVTT sidecars, and teletext subtitle pages from recordings as text, and Blu-ray PGS, DVD VobSub, and styled SSA/ASS from MKV tracks (zlib-compressed or not) and sidecars, DVB subtitles from transport streams and MKV, and PGS from M2TS as images. The images sit in Core Animation layers above AVFoundation's, placed and scaled as libmpv places them, so a changing subtitle never repaints the window; libass, the renderer libmpv uses, draws styled subtitles with the script's fonts and any Matroska font attachments. Core Animation handles aspect ratio, crop, zoom, pan, quarter turns, flip, and mirror alongside the color controls and Core Image effects (sharpen, denoise, blur, grayscale, sepia, invert, posterize, edges, vignette). **libmpv** handles DVD and Blu-ray discs, sound tracks AVFoundation can't get (Opus or AC-4 in transport streams, DVD LPCM, codecs the bundled FFmpeg doesn't decode), audio delay, VC-1 and MPEG-4 Part 2 (Xvid, DivX) video, VobSub with custom colors, styled SSA/ASS restyled in the user's style, 360° view, puzzle, deinterlacing methods other than automatic, effects Core Image lacks, compressor, normalizer, widener, crossfeed, spatializer, custom audio filters, passthrough, channel layout overrides, and pitch shifts. MKV, WebM, and the other remuxed files also move to libmpv for volume above 100%, the equalizer, and stereo modes, because AVFoundation runs no audio taps on the HLS it plays them through. libmpv takes over at the same position when a video playing on AVFoundation asks for one of those.

| What | Flick | VLC 3.0.24 | |
| --- | --- | --- | --- |
| Convert 60 s of 1080p to H.264 MP4 | **5.0 s** (VideoToolbox) | 52.7 s (x264) | Flick 10× faster |
| Launch to first picture, 1080p H.264 | **825–829 ms** | 1079–1300 ms | Flick 250–470 ms sooner |
| CPU, 1080p30 H.264 | **1.7%** | 3.9% | Flick 2.3× less |
| CPU, 4K60 H.264 | **2.7%** | 5.7% | Flick 2.1× less |
| CPU, 4K30 HEVC 10-bit HDR10 | **1.9%**, tone-mapped | 3.5% | Flick 1.8× less |
| Energy impact (`top`), 1080p30 / 4K60 / HDR10 | **3.5 / 5.2 / 3.8** | 5.1 / 9.3 / 4.1 | |
| GPU busy, 1080p30 / 4K60 / HDR10 | **3% / 2% / 2%** | 7% / 10% / 9% | |
| Hardware decoder service, 4K60 | **4.0%** | 8.9% | `VTDecoderXPCService` |
| WindowServer compositing, 4K60 | **6.5%** | 21.5% | Flick 3.3× less |
| Memory, 4K60 H.264 | **173 MB** | 210 MB | |
| Dropped frames while playing | 0 | 0 | |
| CPU, 4K60 VP9/Opus WebM | **4.7%** | 61.8% (software VP9) | Flick 13× less |
| CPU, 4K60 H.264 with sepia and contrast | **1.5%**, all 60 fps | 16.1%, 30 of 60 fps shown | Flick 11× less |
| CPU, 1080p30 H.264 with an SRT | **1.8%** | 2.0% | WindowServer 7.6% vs 23.9% |
| CPU, 1080i60 H.264 deinterlaced | **24%** (VideoToolbox Yadif) | 39% (Yadif) | Flick 1.6× less; libmpv in both runs |
| CPU, 1080i H.264 broadcast TS, deinterlaced | **17.8%** | 71.7% | Flick 4× less. Flick decodes with FFmpeg, AVFoundation plays the sound; AVFoundation's own decoding took 34.9%, libmpv 55.8% |
| CPU, 1080i MPEG-2 broadcast TS, deinterlaced | **10.3%** | 57.8% | Flick 5.6× less; AVFoundation's own decoding 25.4%, libmpv 37.2% |
| CPU, 576i MPEG-2 `.mpg` (DVD-style), deinterlaced | **5.5%** | 19.2% | Flick 3.5× less; libmpv, which plays DVD discs, 11.9% |
| CPU, 1080p30 H.264 with the wave effect | **3.7%** | 5.0% | libmpv on the GPU against VLC's CPU filter |
| Work, 1080p30 VP8/Vorbis WebM / Xvid AVI | **0.64 / 0.47** billion instructions per second | 1.22 / 0.92 | Flick about 2× less: both decode in software (no hardware decoder for VP8 or MPEG-4 Part 2 here), and Flick uploads the frames asynchronously |
| CPU, rotated 4K60 H.264 with 2:1 zoom | **2.9%** (AVFoundation), 7.6% (libmpv) | 90.4% (transform filter) | One debug-build sample. VLC used a smaller video window. |
| CPU, 1080p30 H.264 at 150% volume with the Rock preset | **1.8%** | 3.5% | Flick on libmpv 6.3% |
| CPU, 4K60 H.264 at 150% volume with the Rock preset | **4.6%** | 5.2% | Flick on libmpv 10.8% |
| CPU, 1080p30 H.264 MKV with Blu-ray PGS | **3.4%** | 4.3% | WindowServer +1.4 vs +13.8 points |
| CPU, 1080p30 H.264 MKV with animated ASS | **7.1%** | 15.6% | WindowServer +1.6 vs +12.2 points |
| CPU, 1080p30 / 4K60 H.264/AAC MPEG-TS | **3.1% / 2.9%** | 6.4% / 8.4% | Remuxed for AVFoundation; libmpv 6.5% / 12.3% |
| CPU, 1080p30 / 4K60 H.264 TS with DVB subtitles | **2.8% / 4.3%** | 7.5% / 10.5% | Subtitles shown; libmpv 5.7% / 12.4% |
| CPU, 1080p30 / 4K60 H.264/MP3 AVI | **3.2% / 3.5%** | 6.3% / 9.2% | libmpv 5.7% / 13.5% |
| CPU, 1080p30 / 4K60 H.264 MKV with DTS 5.1 | **3.5% / 4.0%** | 4.2% / 5.1% | Decoded to PCM for AVFoundation; Flick on libmpv 7.6% / 9.4% |
| CPU, 1080p30 / 4K60 H.264 MKV with TrueHD 5.1 | **3.6% / 4.0%** | 5.2% / 6.7% | Flick on libmpv 7.3% / 12.7% |
| CPU, 1080p30 / 4K60 H.264 MKV with FLAC | **1.6% / 4.0%** | 5.3% / 7.4% | Copied as it is; Flick on libmpv 6.2% / 11.1% |
| Decoder service, 1080p30 / 4K60 MKV with DTS 5.1 | **1.6% / 2.3%** | 2.8% / 6.1% | `VTDecoderXPCService` |
| CPU, 1080p30 / 4K60 H.264 M2TS with DTS 5.1 | **3.8% / 5.3%** | 6.4% / 11.4% | Decoded to PCM for AVFoundation; Flick on libmpv 7.3% / 13.3% |
| CPU, 1080p30 / 4K60 H.264 M2TS with TrueHD 5.1 | **3.7% / 5.4%** | 6.7% / 11.6% | Flick on libmpv 10.0% / 15.7% |
| Decoder service, 1080p30 / 4K60 M2TS with DTS 5.1 | **1.8% / 3.9%** | 4.3% / 8.4% | `VTDecoderXPCService` |
| CPU, 1080p30 / 4K60 H.264 TS with DTS 5.1 | 2.8% / **5.4%** | 1.6% / 10.6%, without sound | VLC finds no DTS or TrueHD in a plain TS, and crashed in 33 of 36 launches; its one 1080p run is below. Flick on libmpv 5.1% / 13.8% |
| CPU, 1080p30 / 4K60 H.264 TS with TrueHD 5.1 | **3.8% / 5.5%** | 6.7% / 11.5%, without sound | Flick on libmpv 10.3% / 15.9% |
| CPU, 1080p30 MKV / TS after switching to its DTS track | **3.9% / 3.7%** | 5.8% / crashed | Switched on AVFoundation; Flick on libmpv 7.1% / 7.8% |

On a 4K60 H.264/AAC MKV, back to back with VLC: Flick **3.3%** of a core, energy impact **5.6**, GPU about 2%, with WindowServer at **5%**; VLC 7.7%, 12.3, 10%, and 23%. Through libmpv the same file took 8.94%. AVPlayer's memory for a remuxed MKV peaked at about 430 MB in the first minute and then settled at 120–190 MB; VLC held about 215 MB throughout. [Validation](VALIDATION.md#local-mkv-playback-through-avfoundation-on-2026-11-30)

The 150% volume and Rock preset rows are medians of three alternating 20-second samples per player, with each player's process CPU only, in 1100×740 Flick windows, on a Mac other sessions were using at the same time. Flick (release build) and VLC played muted or to a null output: AVPlayer muted still feeds the speakers, which kept `coreaudiod` at 3–5% for both AVFoundation runs and near 0 for libmpv's null output and VLC's dummy output. The same files without boost or EQ took 1.9% and 4.0% on AVFoundation, so the tap's cost is within noise; a bare AVPlayer with and without a pass-through tap measured 1.45% and 1.2%. [Validation](VALIDATION.md#avfoundation-audio-tap-on-2026-11-30)

A separate 20-second sample of a generated 4K60 VP9/Opus WebM used 1920 × 965 windows on the same Mac. Flick's debug build used 4.73% of one core through AVFoundation and 9.43% through libmpv. VLC 3.0.24 used 61.77%. With the decoder services and WindowServer included, the figures were 36.03%, 44.49% and 88.34%, respectively. This run measured CPU time on a locked console. [Validation](VALIDATION.md#vp9-and-av1-playback-on-2026-11-30)

The rotation sample used a 90° turn and 2:1 zoom on a 4K60 H.264 MP4. CPU including the decoder service and WindowServer was 17.0% with AVFoundation, 22.9% with libmpv, and 116.9% with VLC's transform filter. VLC fit the turned picture inside a smaller window after receiving its zoom option. [Validation](VALIDATION.md#picture-geometry-on-avfoundation-on-2026-11-30)

Bitmap and styled subtitles were sampled the same way in about 1280 × 800 windows, by a debug build with Flick's and GPUI's code optimized, while other work ran on the Mac, so their figures are medians of three to eight runs. With Blu-ray PGS, Flick used 3.4% of a core through AVFoundation and 6.0% through libmpv, and VLC 4.3%; their decoder services used 1.2%, 2.7% and 2.8%. With animated ASS (a moving line and karaoke), Flick used 7.1% through AVFoundation and 7.2% through libmpv, and VLC 15.6%; decoder services used 1.0%, 2.6% and 3.3%. WindowServer added about 1.4–1.6 points over its idle rate for Flick on either engine and 12–14 for VLC. [Validation](VALIDATION.md#pgs-vobsub-and-styled-ass-on-avfoundation-on-2026-11-30)

MPEG-TS, AVI, and DVB-subtitled files were sampled the same way by a release build, as medians of three alternating 20-second rounds per player in 1280 × 800 Flick windows, with VLC zoomed to the same 1280 × 720 picture, while another session ran its own VLC benchmark on the Mac. Flick's figures include remuxing, which happens in its process. The hardware decoder service also used less for Flick on AVFoundation than for VLC in every case (1.3–3.0% against 2.4–7.2%). VLC showed every frame of these files; on an AVI that FFmpeg wrote with a 1 ms frame clock and empty filler chunks it showed 13 of every 30 frames, where Flick plays it in full. Opening a recording reads it through once to find its keyframes and clock jumps: 3.5 GB took 0.26 s with the file in the page cache. [Validation](VALIDATION.md#mpeg-ts-m2ts-avi-and-flv-through-avfoundation-on-2026-11-30)

The DTS, TrueHD, and FLAC rows are medians of eight alternating 20-second runs for DTS and TrueHD (three for FLAC) of a release build in 1920×965 windows, after a 10-second warm-up, on a Mac other agents were benchmarking on at the same time; single runs moved by up to 4 points. The audio decoding itself, in Flick's process, takes 0.4–0.6% of a core for DTS 5.1 and less for TrueHD and Vorbis. The muted AVPlayer still feeds `coreaudiod`, about 4% of a core; VLC with `--aout=adummy` sends it nothing, and VLC with its real output at zero volume costs `coreaudiod` the same 4% and its own process more (6.8% for 1080p DTS). With real output on both, Flick plus `coreaudiod` is 7.8% against VLC's 11.0%. WindowServer read 18–23% for every player on the shared, locked console, too noisy to compare. Switching such a file to another audio track now stays on AVFoundation (below). [Validation](VALIDATION.md#mkv-and-webm-audio-on-avfoundation-on-2026-11-30)

The M2TS, TS, and switched-track rows are medians of three alternating 20-second runs of a release build in 1280 × 800 windows, with VLC zoomed to the same 1280 × 720 picture, after a 10-second warm-up, while other sessions used the Mac. In M2TS files all three players decode the sound, and Flick on AVFoundation used 41–53% less CPU than VLC, and its hardware decoder service 53–58% less. VLC 3.0.24 decodes no sound from DTS and TrueHD in a plain transport stream as FFmpeg writes them (stream types 0x82 and 0x83 without Blu-ray's registration), which FFmpeg, and so libmpv and Flick, find by their content; it played those files silently, so its TS figures are video alone. It also crashed in 57 of 60 launches on the DTS transport streams and in none on the M2TS files; in the one 1080p DTS TS run it survived, it used 1.6% with its hardware decoder at 0.65%, against Flick's 2.8% with the sound. In the switched rows the second track is chosen 2.5 s in: AVFoundation switches its HLS rendition in place, libmpv its `aid`, and VLC starts on it. [Validation](VALIDATION.md#audio-track-switching-and-dts-truehd-and-lpcm-outside-mkv-on-avfoundation-on-2026-11-30)

The interlaced rows are medians of three alternating 20-second runs of a release build in an 1100 × 740 window, with VLC zoomed to the same picture, after a 14-second warm-up, counting each player's process and the hardware decoder processes it started. VideoToolbox decodes neither MPEG-2 nor interlaced H.264 in hardware on Apple silicon, and its software decoders, paced a picture at a time inside AVPlayer, cost two to three times what Flick's own FFmpeg decoding does in bursts; so for these files AVFoundation plays only the sound and Flick draws the picture. VLC decodes these files in software too. [Validation](VALIDATION.md#mpeg-2-and-interlaced-h264-decoded-by-flick-on-avfoundation-and-libmpvs-automatic-deinterlacing-on-2026-12-01)

For files only libmpv plays (Xvid AVI, VC-1, DVD and Blu-ray discs, and the effects Core Image lacks), Flick costs more than VLC on hardware-decoded video: 5.0% against 4.0% at 1080p30 and 10.4% against 5.6% at 4K60 H.264, with half VLC's GPU time. Where libmpv decodes interlaced video in software, as for DVDs, its automatic deinterlacing gives a picture per frame, as VLC's does, which brought 1080i MPEG-2 from 53% to 31% of a core in a first round. libmpv draws each frame through OpenGL, which Apple runs on Metal; most of the cost is mapping each VideoToolbox frame into OpenGL and compositing the result. mpv's own Metal (Vulkan) output measured more, 13.9%, and this libmpv has no AVFoundation video output. The WebM, effects, geometry, subtitles, transport stream, AVI, DVB, MKV audio, MPEG-2, and interlaced rows above were each that case before they moved to AVFoundation.

What changed to get here: Flick used to copy every decoded frame back to memory, scale it in software, and upload it to GPUI, which took **140%** of a core for 4K60 H.264. Video now stays on the GPU from VideoToolbox to the screen (`gpu_present.rs`), GPUI no longer repaints the window for each frame or for the position while the controls are hidden, standard-range video without effects is drawn in libmpv's single pass, and videos AVFoundation plays as they are go through it (`av_engine.rs`).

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
| SRT streams | Have | Flick receives `srt://` itself (caller or listener, stream ID, passphrase, latency) and passes the stream to libmpv, whose FFmpeg has no SRT. |
| SMB streams | Better | SMB shares are found and mounted from Network, then play as folders. VLC 3.0.24 for macOS has no SMB access module. |
| YouTube and other sites | Better | yt-dlp, kept current separately, where VLC's built-in Lua scripts often break. When a link needs yt-dlp and it isn't installed, Flick offers to install its official build, checked against the release's checksums, and retries. The macOS app carries FFmpeg, which yt-dlp needs to join YouTube's separate video and audio; on Windows and Linux, Flick installs yt-dlp's FFmpeg build the same way. |
| Torrents | Better | VLC has none; Flick downloads and plays while downloading. |
| Blu-ray folders and ISOs | Have | HDMV menus through libbluray, as in VLC: First Play, the Top Menu, and pop-up menus drawn over the video, with keys, the pointer, titles, and chapters. BD-J (Java) menus run when a Java runtime is installed, as in VLC for macOS: Flick ships libbluray's Java classes beside libbluray, not Java, draws the Java program's graphics over the video, and passes it keys and the pointer; without Java the disc plays its main title and Flick says its menus need Java. TextST text subtitles are drawn with the disc's own fonts and listed with their languages; VLC listed and showed none on the same disc. Flick follows the audio and subtitle streams the disc chooses, by its menus' commands or by language, names them from the disc's stream table, and passes the viewer's own choices back to libbluray, as VLC does; on a generated disc both chose the same streams. Only generated discs have been tried. On a locked screen with GPU presentation, menu and subtitle changes showed late, as libmpv's own on-screen text did; software presentation showed them at once. The Windows package carries libbluray and its Java classes; their check first runs in CI. Encrypted discs need libaacs and keys libbluray finds, in both. |
| DVD | Have | `VIDEO_TS` folders and DVD ISOs use the disc's menus, keyboard and mouse buttons, titles, chapters, and DVD subpictures. Flick follows the audio and subpicture streams the disc's menus choose, lists them with the disc's languages, and passes the viewer's own choices back to libdvdnav, as VLC does; on a generated disc both chose the same streams. CSS-encrypted discs read through libdvdcss where libdvdread links it, as Homebrew's and MSYS2's do; the Windows package carries it, as VLC's does. The Windows package now carries libdvdnav; its check first runs in CI. Without libdvdnav, a folder plays its main title. |
| Audio CD | Have | macOS mounts it as a folder, which plays. |
| Capture devices: cameras, microphones, screens | Have | On macOS, Flick runs its own AVFoundation capture sessions for screens, cameras, and microphones, with or without the cursor, and with the microphone's sound beside a video device. Screen capture played, recorded, and converted at 1080p30 here; cameras and microphones weren't tried, since none is attached. libmpv's own capture input stopped after the first frame on a still screen. |
| UPnP and DLNA media servers | Have | Network › Media Servers. |
| SMB, AFP, NFS, WebDAV, SFTP shares | Have | Network › Shared Folders finds them and mounts them through the system. |
| Internet radio | Have | Network › Internet Radio, from radio-browser.info, with favorites. |
| Podcasts | Have | Network › Podcasts: search, subscribe, stream. |
| Archives | Have | libmpv plays files inside ZIP, RAR, and 7z archives through libarchive. |

## Video

| VLC | Flick | Notes |
| --- | --- | --- |
| Hardware decoding | Better | VideoToolbox in both; Flick's AVFoundation engine uses half the decoder time and a third of the compositing time VLC does. |
| Aspect ratio, crop, zoom, pan | Have | Composited by Core Animation during AVFoundation playback. |
| Rotate, flip, mirror | Have | Quarter turns, flip, and mirror stay on AVFoundation. Rotation metadata is followed too. |
| Deinterlace and its modes | Have | Off, Auto, VideoToolbox GPU, Yadif, Yadif 2×, Bwdif, W3FDIF, Edge, Kernel, Film (IVTC), Discard. Auto deinterlaces only video flagged as interlaced, a picture per frame as VLC's default does: with VLC's method, X, on the GPU on AVFoundation, and with Bob Weaver on libmpv when it decodes in software (Yadif 2× and Bwdif give a picture per field). |
| Brightness, contrast, saturation, gamma, hue | Have | libmpv's own controls on the GPU. |
| Video effects | Have | Sharpen, denoise, deband, film grain, blur, grayscale, sepia, invert, posterize, edges, vignette, psychedelic, wave, ripple. GPU shaders; most also work on the software renderer. |
| 360° video | Have | Turned on for spherical panoramas named as 360°, or from the Video panel; drag to look around. libmpv reports no spherical metadata, so a panorama without the name needs the panel. |
| HDR | Have | HDR10 and HLG are tone-mapped on SDR displays by both engines, as VLC does. AVFoundation shows HDR as EDR on displays that have it; this test Mac's display has none, so that wasn't seen. |
| Screenshots | Have | To a file or the clipboard; Live Text too. |
| Logo and marquee overlays | Have | Settings › Overlays: text with the title, time, duration, or clock, and an image with its opacity, in a corner or the center. libmpv draws them on either renderer. |
| Magnifier, puzzle, video wall | Have | Zoom and pan cover the magnifier. The puzzle shuffles the picture into 16 tiles that two clicks swap, on the GPU. On macOS the video wall splits the picture across 2 × 1 to 3 × 3 windows, as VLC's wall filter does. Every window composites the same GPU frame, with no second decode. (VLC's wallpaper mode is Windows only.) |
| Quality | Better | High-quality scaling uses libmpv's Lanczos and linear-light downscaling. |

## Audio

| VLC | Flick | Notes |
| --- | --- | --- |
| Tracks, external audio, delay, output device | Have | Another track in a remuxed MKV, WebM, TS, M2TS, AVI, or FLV switches on AVFoundation, in place. |
| Equalizer with preamp and presets | Have | Ten bands, seven presets, saved presets. MP4 and MOV keep playing through AVFoundation with it, within 0.01 dB of libmpv's FFmpeg filters at each band. |
| Compressor, volume normalizer, spatializer, stereo widener | Have | Audio & subtitles › Effects. |
| Headphone virtualization | Have | Crossfeed. |
| Stereo mode: mono, left, right, reverse; karaoke | Have | On AVFoundation too, for stereo MP4 and MOV tracks. |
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
| Teletext and DVB subtitles | Have | Teletext subtitle pages in recordings (`.ts`, `.m2ts`, `.rec`) become subtitle tracks, named by page and language, and Audio & subtitles › Teletext browses every page as it was at the playing moment, with block graphics and national letters. Flick reads teletext itself, since this FFmpeg has no libzvbi. DVB bitmap subtitles are drawn over AVFoundation's picture where libmpv puts them, and teletext tracks are shown there too. Neither tunes DVB on a Mac. |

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
| Translations | Better | 86 languages, each fully translated, from the system's language or Settings › Appearance. VLC 3.0.24 for macOS ships 104 language files: 36 at least 90% translated, 52 at least 75%, and 68 at least half. Flick has all 68 of those (VLC's Bengali and Indian Bengali are both Flick's Bengali), and 18 that VLC hasn't half translated, among them Hindi, Tamil, Telugu, Persian, Urdu, and Swahili. Beyond Flick's first eleven, the translations were drafted by machine translation and reviewed by sampling. In right-to-left languages the window is mirrored, as VLC's is, while the player's controls and timeline stay left to right, as in VLC and Apple's players. |
| Screen readers | Have | On macOS, Flick exposes an AppKit accessibility tree for the library, player HUD and panels, Settings, dialogs, downloads, remote-library controls, and picture in picture. Buttons, seek and volume sliders, and editable fields support accessibility actions, and the native menu bar is available. On Windows (UI Automation, for Narrator, NVDA, and JAWS) and Linux (AT-SPI, for Orca on X11 and Wayland), AccessKit publishes the same tree with the same actions. Every screen reader hears the same announcements: the page when the library shows another one, the title when something starts, pausing and playing, the volume, status messages, and errors. VoiceOver gets them through AppKit, the others as live regions. The play button is read as a button named Play or Pause. CI runs NVDA 2026.3.1 on Windows and Orca 50 on Linux against the packaged app, silently, and fails unless, as the keyboard moves through Flick, they read the sidebar's tabs and a button by name and role, announce the page changes and the video starting, and say "Paused" and "Playing". Both passed on `main` at `f865d39` ([validation](VALIDATION.md#mpeg-2-and-interlaced-h264-decoded-by-flick-on-avfoundation-and-libmpvs-automatic-deinterlacing-on-2026-12-01)). JAWS, Narrator, Orca on Wayland, and braille haven't been tried. |

## Streaming, sharing, and control

| VLC | Flick | Notes |
| --- | --- | --- |
| Convert / Save | Better | H.264, HEVC, VP9, ProRes, AAC, MP3, FLAC, with VideoToolbox: 10× faster than VLC's default above. |
| Stream output | Have | The playing file over HTTP as it is, with seeking, or converted to H.264 and AAC in HLS from the current moment, with the hardware encoder; files and network streams alike. Opened in a browser, the link is a player page that plays the file, or a conversion made as the browser seeks, when the browser can't. VLC also sends RTP and UDP, which Flick doesn't. |
| Chromecast | Have | Plus DLNA TVs, which VLC 3 can't send to. |
| Web interface | Better | A phone remote, and VLC's own HTTP API, so VLC remote apps work too. |
| RC interface | Have | mpv's JSON IPC socket, in Settings › Advanced. |
| Lua extensions | Have | mpv's Lua and JavaScript scripts, a larger catalog. |
| Command-line options and one instance | Have | `flick --help`. |
| Sharing a library to other computers | Better | Remote libraries over Tailscale; VLC has none. |

## Platforms

| VLC | Flick | Notes |
| --- | --- | --- |
| macOS | Have | Apple silicon and Intel DMGs; the install script picks one by the Mac's hardware. CI builds both, and each plays a generated video with only its bundled libmpv. |
| Windows and Linux | Partial | A Windows installer with libmpv inside, and a Linux `.deb` and tarball on the system's libmpv, each built and played in CI and published with releases. On Windows, libmpv draws video with Direct3D 11 into a window beneath Flick's controls, decoding with D3D11VA without copying frames back, as VLC's Direct3D 11 output does (`windows_video.rs`). On Wayland, libmpv's OpenGL renderer draws through EGL into a sub-surface beneath Flick's window, with VAAPI frames imported without a copy (`wayland_video.rs`). On X11 nothing can sit beneath GPUI's drawing, so libmpv's OpenGL renderer draws through EGL into textures shared with GPUI's Vulkan context, and GPUI paints them with no per-frame copy or upload (`x11_video.rs`). CI runs all three on its runners' software renderers (WARP on Windows, Mesa's llvmpipe and lavapipe on Linux), each with screenshots of the picture and the controls over it. On Windows, Flick through Direct3D 11 used **56.6%** of a core to play a 1080p30 H.264 file, against 144.7% for VLC 3.0.24 through Direct3D 11 and 209.6% for Flick drawing in software. On current sway, VLC 3.0 can't open a Wayland window (it needs the old xdg-shell v6 protocol), so it shows no video there. Under Xvfb, an X11 server with no window manager, Flick's window used to draw nothing until the pointer moved; GPUI now handles the X11 events it had left queued (`vendor/gpui/FLICK_PATCH.md`, item 8), and CI's X11 capture shows the video playing before any input. None of these paths has been tried on real GPUs, where hardware decoding and the GPU change the numbers. |
| iOS, Android, tvOS | Partial | Flick for iPhone and iPad and Flick for Android phones and tablets build from source ([iOS](../apps/ios/README.md), [Android](../apps/android/README.md)) and play local videos and Flick remote libraries. An Apple TV app for Flick remote libraries builds from the iOS project. CI runs their unit tests, builds and tests Android's debug APK, and pairs with a local flick-serve, browses, and plays on the iPhone simulator (its captures show the picture's clock advancing, a remote 480p version, and a sidecar subtitle) and, with the Siri Remote, on the Apple TV simulator. Releases attach a signed Android APK once its signing key is set up as repository secrets (`docs/RELEASING.md`). None of the apps is in a store, which needs Apple and Google developer accounts, and neither the Apple TV app nor Android TV has been tried on a device. |

## What is left

Of 79 rows, Flick has or betters VLC in 77 and has a smaller version of 2: Windows and Linux, which need real GPUs to try, and the phone and TV apps, which need store accounts. What would take it past VLC everywhere, by what each needs:

1. **CPU for files and settings that require libmpv** (Xvid and DivX AVI, VC-1 video, DVD and Blu-ray discs, audio codecs the bundled FFmpeg doesn't decode or Flick doesn't frame (AC-4, Opus in transport streams), audio delay, VobSub with custom colors, restyled styled subtitles, libmpv-only effects, and among audio settings the compressor, normalizer, widener, crossfeed, spatializer, pitch, channel layouts, passthrough, custom filters, and boost, EQ, or stereo modes on MKV, WebM, and the other files AVFoundation plays as HLS without audio taps). Transport streams, AVI, and FLV now play on AVFoundation at about half VLC's CPU, MKV, WebM, transport streams, and AVI with DTS, TrueHD, Blu-ray LPCM, 7.1 E-AC-3, FLAC, Vorbis, and other audio stay on AVFoundation, and choosing another audio track in any of them switches AVFoundation's rendition in place (rows above); MPEG-2 and interlaced H.264 in them play on AVFoundation's clock with Flick decoding the picture at a third to a sixth of VLC's CPU; pictures that lead an open GOP's I-frame are left out at each 4-second cut (as for HEVC in MKV), which a stream of IDRs never has. Each case measured so far beats VLC, which runs those filters on the CPU, including the software-decoded MPEG-2 and interlaced broadcasts. A Metal render path in libmpv or handing its frames straight to Core Animation would cut its cost further. The Windows, Wayland, and X11 GPU paths have run in CI on software renderers and need a first run on real GPUs and a power measurement against VLC.
2. **Blu-ray checks**: Blu-ray now has everything VLC has, but has been tried only on generated discs. Left to do: a check on commercial discs (for DVDs too), including BD-J menus that play no video and TextST in other character sets; the first CI run of the Windows package's disc libraries and libbluray's Java classes; and why overlay and on-screen text changes showed late with GPU presentation on a locked screen, which needs a look on an unlocked one.
3. **More screen readers**: NVDA, Orca, and VoiceOver's tree are checked; JAWS, Narrator, Orca on Wayland, and braille still need a try.
4. **Store releases for iOS, tvOS, and Android** (or at least a signed APK on GitHub releases), and the Apple TV app and Android TV tried on devices.
