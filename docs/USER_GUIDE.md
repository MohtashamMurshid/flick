# Flick user guide

This guide covers everything Flick does, screen by screen. For installation, see the [README](../README.md#getting-started).

## First launch

A new Flick, with an empty library and no paired server, opens to setup: four screens, each with Back, Skip, and Next. Skip leaves that screen's settings as they were when you reached it. Each choice is saved as you make it, through the same controls as Settings.

1. **Where are your videos?** *On this Mac* (*On this computer* on Windows and Linux), or *On another machine on my Tailscale network*. Choosing another machine starts a search of your tailnet and lists the Flicks that answer, by name; choose **Pair** beside one and type the six-digit code it shows (see [Finding Flicks and pairing by code](#finding-flicks-and-pairing-by-code)). Or paste the pairing string that Flick shows in **Settings → Sharing & Remote → Remote Libraries** there, or that `flick-serve --print-pairing` prints, and choose **Test Connection**. Next is enabled once that server answers. Going on with *On this Mac* unpairs a server that was only tested here.
2. **Share this library?** The **Share my library on Tailscale** switch, off by default, with the pairing string, Copy, New Token, and **Show Pairing Code** once sharing starts. See [Remote libraries](#remote-libraries).
3. **Where should downloads go?** This Mac and every paired machine. A machine that is offline, or does not accept downloads, cannot be chosen; the others show their download folder and free space. Below it, **Keep sharing completed downloads?** asks the seeding question with *Keep sharing completed downloads* or *Stop sharing*. Next needs both answers.
4. **You're set.** One line each for Videos, Share this library, Downloads go to, and After downloading, with **Change** to go back to that screen. **Open Library** finishes setup and shows Home.

To run it again, open **Settings**, find **Setup**, and choose **Set Up Again…**. It starts at the first screen, with your first paired server already chosen. If you quit before the last screen, the next launch starts in setup again only when the library is empty and no server is paired.

A Flick that already had a library or a paired server before setup existed opens to its library as before.

## Languages

Flick follows your system's preferred language and uses English when no translation is available. To choose a language yourself, go to **Settings → General → Language**, search for it by its own name, its English name, or its code, and restart Flick. Flick has 86 languages: English, Spanish (Spain and Latin America), French, German, Portuguese (Brazil and Portugal), Italian, Dutch, Catalan, Valencian, Basque, Galician, Asturian, Aragonese, Occitan, Corsican, Friulian, Walloon, Swedish, Danish, Norwegian (Bokmål and Nynorsk), Icelandic, Finnish, Estonian, Latvian, Lithuanian, West Frisian, Irish, Welsh, Polish, Czech, Slovak, Slovenian, Croatian, Bosnian, Serbian, Macedonian, Bulgarian, Romanian, Hungarian, Albanian, Greek, Turkish, Russian, Ukrainian, Belarusian, Kazakh, Uzbek, Azerbaijani, Georgian, Armenian, Arabic, Hebrew, Persian, Urdu, Kashmiri, Uyghur, Hindi, Bengali, Marathi, Maithili, Bodo, Gujarati, Punjabi, Assamese, Nepali, Kannada, Malayalam, Tamil, Telugu, Sinhala, Thai, Khmer, Vietnamese, Malay, Indonesian, Filipino, Simplified and Traditional Chinese, Japanese, Korean, Swahili, Afrikaans, and Amharic. Beyond the first eleven, the translations were drafted by machine translation and reviewed by sampling, so some wording may read oddly; corrections are welcome. In Arabic, Hebrew, Persian, Urdu, Kashmiri, and Uyghur, the window is mirrored: the sidebar, toolbars, panels, and window buttons read from the right, while the player's controls and timeline stay left to right, as time runs.

## The library

Flick opens to your library, with Continue Watching, All Videos, Shows, Music, History, and Downloads. An empty library shows a welcome page with **Open File…**, **Add Folder…**, and **Paste Link**. Afterward, Flick opens to **Home**, with Continue Watching and Recently Added.

Use **Add Files…** or **Add Folder…** to build the library, or drop files and folders into it. Media files are read in place. Click a video to play or continue it. The back arrow returns to the library and pauses playback. Passing a local path on the command line opens that file directly.

**Shows** groups episodes named like `Show S01E02`, `Show 1x02`, or `Show/Season 1/02`, and the next episode starts after a short countdown.

Type in the search field to filter local videos. Press Enter for download results, or paste a magnet link or web address to see a download suggestion and press Enter to start it. Search queries TPB, Internet Archive, and YTS independently and reports sources that are unavailable.

The Linux file picker uses the desktop portal. Drag and drop and command-line paths still work when no portal service is running.

## Network

Open **Network** under **Library** in the sidebar.

- **Media Servers** finds UPnP and DLNA servers on your local network. Choose a server, browse its folders, then choose a video or song to stream. **Search Again** looks for servers that have joined the network.
- **Shared Folders** finds hosts that advertise SMB, AFP, NFS, WebDAV, or SFTP. **Connect** hands the address to your system. After the share mounts, add it to your library like any other folder.
- **Internet Radio** shows popular stations from Radio Browser. Search by station name or choose a station to listen. Use **Favorite** to save a station and keep it at the top of the list.
- **Podcasts** searches the iTunes directory. Choose **Subscribe** to save a feed. Clear the search to see your subscriptions, choose a podcast to open its episodes, then choose an episode to stream.

### Music and tags

Choose **Add Files…** or **Add Folder…**, or drop audio files into the library. Flick reads embedded tags and uses JPEG and PNG covers when available. Songs appear under **Music** and stay out of All Videos, Shows, and Continue Watching.

- **Albums** shows covers with album and artist names. Choose a cover to start from the first track.
- **Artists** lists credited album artists. Choose one to see their albums.
- **Songs** lists title, artist, album, and duration. Click a column heading to sort by it, and click it again to reverse the order. Choose a song to start there in its album queue.

Search on the Music page by title, artist, or album. Albums play in disc and track order without a gap: the next song in the queue, when it is a song on this computer, opens before the current one ends, and the sound plays straight on from one to the other, as live albums and DJ mixes need. Repeat one, an A–B loop, recording, and a sleep timer set for the end of the song keep the gap, since playback stops or turns back there.

Right-click a song or a video and choose **Edit Tags…**. Edit the title, artist, album, album artist, year, genre, track number, or comment and choose **Save**. Clear a field to remove its tag. Tag writing depends on the format and the file's permissions. Copy a torrent file outside its download folder before editing its tags.

### Playlists

Open a local M3U, M3U8, PLS, XSPF, ASX, WPL, or CUE file through **Open File…**, drop it into Flick, or pass its path on the command line. The playlist fills the queue and starts at its first entry. Relative paths are based on the playlist's folder, and supported network URLs play as streams.

In the player, open **Queue → Save Playlist…** to export the current order as M3U8. CUE playback seeks to each entry's start and advances when the player observes its end. The timeline shows the position in the underlying file, and a cut can land slightly after the cue point. M3U8 stores file and stream locations, titles, and durations. CUE start and end times are lost on export.

## Playback

Flick’s player supports play and pause, seeking, volume and mute, playback speed, frame stepping, chapters, an A–B loop, repeat, a queue, screenshots, fullscreen, picture in picture, audio and subtitle tracks with their delays, external subtitle and audio files, and resume positions. Playback controls appear after media loads. While a video plays, its controls hide after 2.5 seconds without pointer movement, and subtitles move above the controls whenever they show. Turn hiding off in **Settings → Playback**. [IINA parity](IINA_PARITY.md) and [VLC parity](VLC_PARITY.md) compare the player with IINA's and VLC's.

On macOS, a compatible local MP4, MOV, or MKV can play through AVFoundation, macOS's own video engine. Flick draws MP4/MOV text tracks, compatible MKV text tracks, and SRT and WebVTT files over AVFoundation's picture. It also draws Blu-ray PGS (`.sup`), DVD VobSub (`.idx` with its matching `.sub`), and styled SSA/ASS, as MKV tracks or sidecar files. These appear where libmpv would put them, with their authored colors, positions, animations, and fonts, including fonts attached to an MKV, and follow the subtitle size and position settings as libmpv does. Use **Audio & subtitles** to select primary and secondary tracks, switch them off, or load a subtitle file. The main player and Picture in Picture show these subtitles. As in libmpv, a second bitmap track keeps its authored position, so it can overlap the first, and a second SSA/ASS track shows as plain text. An IDX file with several languages shows the one its `langidx` line selects. Video wall windows show the picture alone. Screenshots written by AVFoundation omit subtitles. DVB subtitles, VobSub with custom colors, styled SSA/ASS while **Settings → Subtitles → Older and styled subtitle files → Restyle styled subtitles** is on, other subtitle formats, effects that need libmpv, and volume over 100% move playback to libmpv at its current position. **Settings → Playback → More playback options → Play with macOS's video engine when possible** turns this off, as does `FLICK_ENGINE=mpv`. Everything else plays through libmpv, where video stays on the GPU from the hardware decoder to the screen: libmpv's OpenGL renderer draws into IOSurfaces that a Core Animation layer shows beneath the controls, and VideoToolbox frames are never copied to memory. **Settings → Playback → More playback options → High-quality scaling** uses libmpv's sharper scalers, at about twice the GPU time; off, the picture is scaled in one bilinear pass, as other players do. Set `FLICK_PRESENTATION=software` to draw in software instead. On Linux under Wayland, video stays on the GPU too: libmpv's OpenGL renderer draws through EGL into a Wayland sub-surface beneath the controls, and VAAPI frames reach it without a copy (`hwdec=auto-safe`); `FLICK_PRESENTATION=software` works there as well. On Windows, libmpv draws video with Direct3D 11 into a child window beneath the controls, decoding with D3D11VA (`hwdec=d3d11va`) so frames stay on the GPU; `FLICK_PRESENTATION=software` works there as well. On Linux under X11, and wherever the Wayland or Direct3D 11 path can't start (no EGL, a compositor without sub-surfaces or viewports, or no Direct3D 11 device), libmpv decodes with the platform's hardware decoder when available (`hwdec=auto-copy`), renders into the frame GPUI uploads, and scales on the CPU. Set `FLICK_HWDEC=no` to compare against software decoding.

The display stays awake while a video plays, and may sleep once it pauses or ends. Media keys, headphone buttons, and the system's Now Playing controls play, pause, seek, and move through the queue: Control Center on macOS, the media overlay on Windows, and MPRIS on Linux desktops. On macOS the menu bar has Playback, Video, Audio, and Subtitles menus with the player's commands.

### Panels

The buttons above and beside the timeline open panels:

- **Audio & subtitles** (captions icon) selects audio and subtitle tracks, a second subtitle track shown with the first, and the audio output; adjusts the audio and subtitle delays and the subtitle file's frame rate; loads subtitle and audio files; finds subtitles on OpenSubtitles.com; and opens the **Equalizer**, ten bands with presets, a preamp, and presets you save, which stays set from one video to the next, and **Effects** (see below). Subtitle files named like the video, such as `Film.en.srt` beside `Film.mkv`, load on their own, as do those in a `Subs` or `Subtitles` folder beside it.
- **Video** (sliders icon) sets the aspect ratio, a crop, zoom (fit, fill, 1:2, 1:1, 2:1, and steps), the 360° view, a quarter turn, flip upside down, mirror, deinterlacing (Auto, VideoToolbox's on the GPU, Yadif, Yadif 2×, Bwdif, W3FDIF, Edge, Kernel, Film inverse telecine, or Discard), effects (sharpen, denoise, deband, film grain, blur, grayscale, sepia, invert, posterize, edges, vignette, psychedelic, wave, ripple), and brightness, contrast, saturation, gamma, and hue, with **Reset All**. On macOS these run on the GPU; deinterlacing other than VideoToolbox's, and on Windows and Linux most of the others, are FFmpeg filters, which use more CPU on large videos while they are on.
- **Speed** (the speed button) chooses from 0.25× to 16×, changes the pitch in semitones, and keeps the pitch at other speeds or not.
- **Queue** (list icon, in the title bar) lists the video's chapters and the queue. Opening a video queues its show's episodes, or else the rest of its folder; turn that off in **Settings → Playback**. Choose a video to play it, move it up or down, or remove it, and turn on **Shuffle** or **Repeat all**. While a video plays, a library video's menu has **Play Next** and **Add to Queue**.
- **Media information** (info icon, in the title bar, or I) shows the container, codecs, size, frame rate, bitrates, decoder, dropped frames, buffered time, and A/V sync.

Repeat, the subtitle delays, the second subtitle track, and the Video panel last until another video opens; reopening the same video, or a quality switch on a remote video, keeps them. Videos with rotation metadata, such as phone recordings, play upright.

### Audio effects

**Audio & subtitles → Effects** has a compressor, a volume normalizer, a stereo widener, headphone crossfeed, and a spatializer; the stereo mode (stereo, mono, left, right, reverse, or karaoke, which removes the center where vocals usually are); and what a file with sound but no picture shows: its cover art, or a spectrum, waveform, frequencies, vectorscope, level meter, glowing trails, histogram, or stereo field. They stay set from one file to the next. **Settings → Audio** sets the output channels (Auto, Stereo, 5.1, 7.1, Mono) and passes Dolby and DTS through to a receiver over HDMI or optical.

### 360° video

A video that is a 2:1 panorama with 360, VR, or spherical in its name opens in the 360° view; **Video → 360° view** turns it on or off for any video. Drag on the video, or press the pan keys (Ctrl+Alt with the arrows), to look around, and the zoom keys (Alt with = and -) to change the field of view.

### Video wall

On macOS, **Video → Video wall** splits the picture across a grid of windows, 2 × 1, 2 × 2, 3 × 2, or 3 × 3, as VLC's wall filter does. Each window shows its part, so you can move the windows to separate displays, or make each one full screen on its own display, to show one large picture. The player keeps the whole picture, and its controls still work. All the windows draw the same frames, without decoding the video again. Choose **Off** or close any wall window to end the wall. Stopping playback also ends it.

### Bookmarks, recording, and the sleep timer

**Shift+B** adds a bookmark at the current time, named after the chapter; **Playback → Bookmarks…** lists a video's bookmarks to jump to or remove. **Shift+R** records the playing stream into **Movies/Flick Recordings**, as it plays and without re-encoding, until pressed again; REC shows in the title bar. **Playback → Sleep Timer…** pauses playback, or quits Flick, after 15 to 120 minutes, at the end of this video, or at the end of the queue.

### Convert / Save and streaming to the network

**File → Convert / Save…** converts the playing video or stream to H.264, HEVC, VP9, or ProRes video, or to AAC, MP3, or FLAC sound, and saves it where you choose. On macOS the video formats use the hardware encoder, many times faster than playback. It runs while you watch and can be cancelled. **Stream on this network**, in the same panel, serves the playing file at a link that VLC, a browser, a TV, or another Flick on the network can open, with seeking, until **Stop** or another video. **Stream Converted** converts it to H.264 and AAC as it streams, from the current moment, for devices that can't play the original; it works for network streams too.

Open either link in a browser on a phone, tablet, or another computer to watch there. The page has the same controls as Flick's own player: play and pause, 10-second skips, the timeline, volume, speed, picture in picture, AirPlay in Safari, and full screen. The keyboard works as in Flick, and on a phone a double tap on either side skips 10 seconds. The page plays the file as it is when that browser can. Otherwise Flick converts it for the browser to H.264 and AAC at 1080p as it plays, so AVI, MKV with DTS or TrueHD sound, HEVC in browsers without it, and other formats play too, and seeking anywhere starts the conversion there. This conversion uses FFmpeg: the macOS app includes it, and elsewhere Flick finds an FFmpeg you've installed. Without one, the page says the browser can't play the file; choose **Stream Converted** and open its link instead. A Stream Converted link starts at the moment you started it, and you can seek back and forth in what's been converted so far. Browsers usually block sound from starting on its own, so press play if the video waits. The link has no password, so share it only on a network you trust.

### Discs, archives, and capture devices

**File → Open Disc…** opens a DVD's `VIDEO_TS` folder, its parent folder, or a DVD ISO image. Use the arrow keys and Enter to operate DVD menu buttons, or move the pointer over a button and click it. On macOS, **Playback → DVD Title Menu** and **DVD Root Menu** call the disc's authored menus, and the Playback menu lists the available titles and chapters. These commands are also searchable in the command center. The current title's chapters also appear under **Queue and Chapters**.

DVD navigation uses libdvdnav, which ships in the macOS app and the Windows package and is a dependency of the Linux Debian package. The Linux portable download uses the system's `libdvdnav4`. A folder falls back to the main title whenever libdvdnav is unavailable.

Open Disc also opens a Blu-ray: a folder holding `BDMV`, the `BDMV` folder itself, or an ISO image. Flick runs the disc's menus, as VLC does: First Play, the Top Menu, and pop-up menus drawn over the video. While a menu shows, use the arrow keys and Enter, or move the pointer over a button and click it. **Playback → Blu-ray Top Menu** and **Blu-ray Pop-up Menu** call the disc's menus, and the Playback menu lists its titles and the playing title's chapters. The command center has the same commands, and the chapters appear under **Queue and Chapters**. Flick follows the audio and subtitle tracks the disc's menus choose, and **Audio & subtitles** lists the disc's tracks with their languages. A disc's text subtitles appear there as, for example, **eng (text)**; Flick draws them with the disc's own fonts.

Menus written in Java (BD-J) need a Java runtime, as in VLC. Flick includes libbluray's Java classes, but not Java itself. Without Java, such a disc plays its main title, and Flick says its menus need Java. To use them, install a Java runtime, version 8 or later:

- **macOS:** install a JDK or JRE that macOS lists, such as Eclipse Temurin's installer, which puts it in `/Library/Java/JavaVirtualMachines`. Flick finds it through `/usr/libexec/java_home`. Homebrew's `openjdk` is found only once linked there as Homebrew's notes describe, or when Flick starts with `JAVA_HOME` set.
- **Windows:** install Java with an installer that registers it (Oracle's, or Temurin's with its JavaSoft registry keys option), or set `JAVA_HOME`.
- **Linux:** install `libbluray-bdj`, libbluray's Java classes, which brings a Java runtime; the Debian package recommends it.

Any disc plays its main title when libbluray is missing. Encrypted Blu-rays need libaacs and a key for the disc, which Flick doesn't include; without them Flick says the disc is encrypted. libbluray ships in the macOS app and the Windows package and is a dependency of the Linux Debian package (`libbluray3`, or `libbluray2` on older releases).

Open Disc also opens an audio CD's mounted folder. Opening a ZIP, RAR, 7z, or tar archive plays the first video or song in it and queues the rest.

On macOS, open **File → Open Capture Device…** or search the command center for **Capture from**. Choose a screen, camera, or microphone. Screens have an entry with and without the cursor. If a default microphone is available, choose a screen or camera entry with its name appended to capture both together. If macOS asks for permission, allow Screen Recording, Camera, or Microphone access in **System Settings → Privacy & Security**.

Press **Shift+R** to start or stop recording the live capture. The MKV recording copies the capture and can be large, especially for a high-resolution screen. **File → Convert / Save…** can save the live capture into a compressed format such as H.264 MP4 while you watch. Choose **Stop** in the conversion panel to finish and save it. Choose **Stop Capture** in the command center to release the device. Opening another source or quitting Flick also releases it.

### Play on a TV

Open a video, then choose **Play on** (monitor icon in the title bar). Flick looks for Google Cast and DLNA TVs on the local network. Choose a TV to start from the current position, or choose **Search Again** to scan again.

The timeline and the play, pause, seek, and volume controls follow the TV. Choose **This Mac** or **This PC** to stop casting and continue on the computer. Going back to the library stops casting and saves the last reported position.

For Google Cast, an MP4 with H.264 video and AAC audio works on most receivers. Flick can send an external SRT or WebVTT subtitle file when you load it before casting or put it beside the video. DLNA format support varies by TV.

The TV can also open direct HTTP or HTTPS media links it can reach. For a video on a paired Flick library or a web page such as YouTube, keep a local copy and play that file on the TV.

### Screenshots, repeat, and going to a time

**S** saves a screenshot of the frame on screen, at the video's own size and with its subtitles, in **Pictures/Flick**, named after the video and the time, such as `Sintel at 12.34.png`. The camera button in the player controls does the same. **Settings → Playback → Screenshots** shows or hides that button and chooses PNG or JPEG, whether subtitles are included, and the folder. **Shift+S** copies the frame instead, and **Shift+T** copies the text in it, subtitles included, using macOS's text recognition.

**Shift+L** repeats the video until pressed again. To go to a time, open the command center and type it, such as `12:34` or `1:02:03`.

### Text and a logo over the video

**Settings → Advanced → Overlays** puts text over every video, as VLC's Marquee, and an image, as its Logo. The text can include `$t` for the title, `$T` for the time, `$D` for the duration, and `$H` for the clock, such as `$t · $H`, and changes as you type. Each sits in a corner or the center; the logo has an opacity from 30% to 100%.

### Teletext subtitles

Recordings from European TV (`.ts`, `.m2ts`, `.mts`, `.rec`) often carry subtitles as teletext pages, such as page 888 or 777. Flick reads them when the recording opens and adds each page with subtitles to **Audio & subtitles** as a track named by its page and language, such as **Teletext 691 (nor)**. **Audio & subtitles → Teletext…** shows the recording's teletext pages as they were at the playing moment; **Previous page** and **Next page** go through the pages it carries.

### Streaming links

Paste a YouTube, X, or other video link into the command center and choose **Play without downloading** to stream it; pages need [yt-dlp](https://github.com/yt-dlp/yt-dlp), found as link downloads find it. A `flick://open?url=` link does the same from a browser bookmarklet or another app, for `http` and `https` links only.

Stream addresses play the same way, as VLC's Open Network Stream: `rtsp://` cameras, `rtmp://`, `rtp://`, and `udp://` feeds, `srt://` streams, `mms://`, `ftp://`, WebDAV, and IPFS. An SRT address calls the sender by default; `srt://:9000` or `?mode=listener` waits for it, and `streamid=`, `passphrase=`, and `latency=` (in milliseconds) work as in VLC and ffmpeg. **File → Open URL…** opens the command center for one.

### Control from a phone

**Settings → Sharing & Remote → Remote Control → Control from a phone** serves a remote on port 8080 with a generated password. Open the address it shows in a browser on the same network, or add it to a VLC remote app, which works through VLC's own HTTP interface (any user name, the password). The remote plays, pauses, seeks, changes the volume, speed, tracks, and chapters, and plays from the queue and the library.

### Scripts and other programs

**Settings → Advanced → mpv scripts** runs the Lua and JavaScript mpv scripts in its folder (**Show Folder**), as VLC's extensions; their on-screen messages show, and keys Flick doesn't use go to them. **Control by other programs** opens mpv's JSON IPC socket, which programs such as `socat` and remote tools use to send mpv commands.

### Messages

**Help → Messages** shows what Flick and libmpv report, filtered by errors, warnings, info, or debug, and by which of the two; **Copy** copies what is shown.

### Command line

`flick [OPTIONS] [MEDIA...]` plays the first file, folder, playlist, link, or stream and queues the rest. The options are VLC's: `--fullscreen`, `--start 1:30`, `--volume 150`, `--speed 1.5`, `--mute`, `--sub-file FILE`, `--audio-file FILE`, `--repeat`, `--pip`, and `--play-and-exit`. A second `flick` hands its media to the one already running, unless given `--new-instance`. `flick --help` lists them.

### Window

The Video menu has **Float on Top**, and **Half Size**, **Actual Size**, **Double Size**, and **Fit to Screen**, which size the window to the video. **Settings → Playback → Float on top while playing** floats the window only while a video plays. Floating works on macOS and Windows.

Finding subtitles needs a free personal API key from OpenSubtitles, entered in **Settings → Subtitles** or set with `FLICK_OPENSUBTITLES_KEY`. A key entered in Settings is stored in `settings.json`; the environment variable overrides it and is never stored.

## Torrents and Watch Now

Choose torrent files and a destination; completed, verified videos join the library.

**Watch Now** plays a video while it downloads. It reads only verified pieces and fetches the pieces near the playhead first. Seeking into missing pieces shows Buffering until they arrive.

**Downloads** shows torrent download and upload rates, verification progress, and Pause All / Resume All. Export exact metainfo with **Export .torrent…**. Removing a transfer keeps its files unless you choose **Remove and Delete Files…** and confirm the listed paths.

Setup's third screen asks whether completed downloads keep sharing; until you answer, the welcome page and Downloads ask too, and completed downloads pause. Change this, and the live torrent bandwidth limits, in **Settings → Sharing & Remote → Transfers**. Explicit shares keep sharing regardless of that preference, and all transfers stop when Flick closes. Verified torrent videos save their resume position by infohash and file index, so downloading the same video again into another folder keeps your place.

To share a file or folder, choose it and copy its magnet link. See [transfer controls](TRANSFERS.md#desktop-transfer-controls) for details, and the [transfer diagnostic](TRANSFERS.md), which uses the same native transfer backend without the desktop.

Torrent peers can see your IP address. Download and share only content you have the right to.

## Downloading from web links

Paste an `http` or `https` address into the command center or the search field. Flick names the site (YouTube, X, Vimeo, Internet Archive, or the host) and offers the download, which Enter starts. You can also copy the address and choose **Paste Link** on the Downloads page. Downloads appear under **Link Downloads** with progress, speed, Cancel, errors, Try Again, and Play. Completed videos join the library.

Files are saved to the current download folder: `FLICK_DOWNLOAD_DIR` if set, otherwise `Downloads/Flick` in your home folder. Download only videos you have the right to save.

- **Video pages** such as YouTube or X posts need [yt-dlp](https://github.com/yt-dlp/yt-dlp#installation), an optional program that Flick runs separately. Keep it current; sites change often, and outdated releases fail. Flick uses `FLICK_YTDLP` if it is set to the program's full path, then `yt-dlp` (`yt-dlp.exe` on Windows) on `PATH`, then common install folders that apps opened from the desktop may not have on `PATH`: `/opt/homebrew/bin`, `/usr/local/bin`, and `/opt/local/bin` on macOS; `/usr/local/bin`, `/usr/bin`, `/snap/bin`, and `~/.local/bin` on Linux; and `%LOCALAPPDATA%\Microsoft\WinGet\Links` on Windows. When a link needs yt-dlp and Flick can't find it, the failed download offers **Install yt-dlp**: Flick downloads yt-dlp's official standalone build from its GitHub releases, checks it against the release's SHA-256 checksums, puts it in the `tools` folder of Flick's data folder, and starts the waiting downloads again. Flick looks there last, so a yt-dlp you installed and keep updated yourself comes first. You can also install it with `brew install yt-dlp`, `winget install yt-dlp.yt-dlp`, or `pipx install yt-dlp`. Distribution packages are often too old. A whole-playlist address downloads every entry.
- **FFmpeg** lets yt-dlp join the separate video and audio that sites such as YouTube offer for their best quality. Without it, Flick asks for the best single file that has both, which on YouTube is 360p at most, and often there is none, so the download fails.
  - **macOS:** the app carries its own `ffmpeg` and `ffprobe`, so nothing needs installing.
  - **Windows and Linux:** **Install yt-dlp** also installs FFmpeg when Flick finds none, and a video that fails for want of FFmpeg offers **Install FFmpeg**. Flick downloads `ffmpeg` and `ffprobe` from yt-dlp's [FFmpeg builds](https://github.com/yt-dlp/FFmpeg-Builds) (about 65 MB on Linux and 200 MB on Windows), checks the archive against the release's SHA-256 checksums, unpacks it with the system's `tar`, starts each program once, and puts them in the `tools` folder. Then it starts the waiting downloads again. Those builds exist for 64-bit x86 and Arm Linux, and for 64-bit, Arm, and 32-bit Windows. Elsewhere, install FFmpeg yourself. The Linux `.deb` recommends the distribution's `ffmpeg` package, which Flick finds on `PATH`.
  - Flick looks for FFmpeg on `PATH`, then beside Flick itself, then beside yt-dlp, then in the install folders above, and last in its `tools` folder, and passes the one it finds to yt-dlp.
- **Direct HTTPS video links**, whose address ends in a video file name, download without yt-dlp. If the address turns out to be a web page, yt-dlp handles it instead.
- **Internet Archive** search results and `archive.org/details/…` links list the item's video files first, preselecting one copy of each video and preferring the uploaded original. Downloads go over HTTPS from archive.org into a folder named after the item and are checked against the published size and SHA-1.

Flick never overwrites an existing file: a different file with the same name gets a numbered name, and an identical Archive file is reused. Partial files use dot-prefixed names until a download finishes. Cancelling, a failure, or closing Flick removes them. An HTTPS download resumes after a dropped connection, and continues from a leftover partial file when the same download starts again.

## Remote libraries

A remote library lets one computer keep the videos and another watch them. A Mac mini with the storage runs `flick-serve`; Flick on a MacBook on the same [Tailscale](https://tailscale.com) network pairs with it and streams the original files. Nothing is copied to the MacBook, and nothing is reachable from the Internet or the LAN: the server listens only on its Tailscale address and every request needs the pairing token. [Serving a Flick library](REMOTE.md) explains how to set up the server.

Each paired server has its own section in the library, and its videos play like local ones, with Continue Watching. It has been played from a MacBook at Original and through a transcode tier; see [validation](VALIDATION.md#remote-playback-from-the-macbook-pro-on-2026-11-10).

To pair by pasting, run `flick-serve --print-pairing` on the server and copy the `flick-remote://…` string. In Flick, open **Settings → Sharing & Remote**, find **Remote Libraries**, choose **Add Server…**, paste the string, and choose **Add**. Each paired server has a row with its address and status: Online with its number of videos, Offline, or Wrong token. The row can rename the server, refresh it, change its default quality, turn [automatic quality](#automatic-quality) off, and remove it. The token is saved in `settings.json`; treat the pairing string like a password.

The features below (finding Flicks, pairing codes, automatic quality, Continue Watching across machines, Keep on this Mac, Wake, audio tracks in transcodes, queued downloads, and notifications) are covered by unit and loopback tests, and the server side was checked with `curl` on a real Tailscale address. None of them has been used from the app's own screens or from a second machine yet; see [validation](VALIDATION.md#remote-library-polish-on-2026-11-11).

### Finding Flicks and pairing by code

**Add Server…** and the first setup screen search your tailnet for Flicks. They ask Tailscale for the machines on it and list each one that answers on Flick's port, by its name, with its Tailscale name and address. A Flick already paired says **Paired**; one whose owner has a code open says "showing a pairing code". **Search Again** repeats the search. If nothing answers, the list says that Tailscale must be running on this computer and the other Flick must be sharing its library on Tailscale.

Choose **Pair** beside a Flick, type the six-digit code shown on it, and choose **Pair** again. Spaces and dashes in the code are ignored. On success the server is added like a pasted pairing string. A wrong code shows the server's answer, with how many attempts are left; after five wrong codes, or ten minutes, the code closes and the owner must show a new one.

To show a code on the machine that shares, turn on **Share my library on Tailscale** in **Settings → Sharing & Remote → Remote Libraries** and choose **Show Pairing Code**. The code appears in large digits with its time left, **Copy**, and **New Code**, which replaces it. With `flick-serve`, run `flick-serve pair-code` while it runs, or start it with `--pair-code`; see [pairing](REMOTE.md#pairing).

Pasting the full pairing string still works, and is the way to pair a server on another port or one that discovery does not find.

### Watching in a browser

[flick.mohtasham.dev/watch](https://flick.mohtasham.dev/watch) shows a shared library in any browser, laid out like Flick's library, with Continue Watching, Shows, and Films, and plays its videos with Flick's player controls. The page comes from the website, but the list and the videos come straight from the computer that shares them, over Tailscale. Nothing is uploaded, and the browser's device must be on the same tailnet.

1. On the computer with the videos, open **Settings → Sharing & Remote → Remote Libraries**, turn on **Share my library on Tailscale**, then **Allow browsers**. With `flick-serve`, start it with `--web`; see [browsers](REMOTE.md#browsers).
2. Once the row says so, choose **Copy Link** and open the link on the other device; it fills in the computer's name. You can also open flick.mohtasham.dev/watch and type the computer's full Tailscale name, such as `mac-mini.tail1234.ts.net`.
3. Choose **Show Pairing Code** and type the code on the page.

The browser remembers the pairing until **Sign Out**. **New Token** signs out every browser along with every paired Flick. Where you stop, a paired Flick continues, and the other way round. A video the browser can't play as it is plays at a converted quality, chosen to fit the picture; the quality button in the player switches between them, and between audio tracks in a conversion. Subtitle files next to a video (SubRip or WebVTT) and text subtitles inside it show under the subtitles button.

**Allow browsers** is off until you turn it on, because browsers need HTTPS: Flick asks Tailscale for a certificate for this computer's Tailscale name, and every such certificate is listed in public Certificate Transparency logs, so the name, such as `mac-mini.tail1234.ts.net`, becomes public. The tailnet must have HTTPS certificates turned on, in the DNS page of Tailscale's admin console; if it doesn't, the row says so. Other Flicks keep using plain HTTP on the same port. Chrome may ask whether flick.mohtasham.dev may look for devices on your local network the first time; allow it.

### Quality

Original sends the file as it is: every audio and subtitle track, HDR, and the full bit rate. Use it at home, or on any direct path with room to spare. The lower tiers are live H.264 transcodes made on the server: 1080p High (12 Mbit/s) for fast fibre upload, 1080p (6 Mbit/s) for ordinary home upload, 720p (3 Mbit/s) for hotel Wi-Fi and relayed paths, and 480p (1.5 Mbit/s) for cellular. A server offers them only when it has FFmpeg. **Quality**, at the top of the player's Audio & subtitles menu, switches tiers for a remote video and reloads at the current position.

Before relying on it:

- **Home upload speed is the limit away from home.** A 4K remux at original quality needs more than most home connections upload.
- **Direct or relayed.** `tailscale ping <server>` shows `via <address>` for a direct path and `via DERP(…)` for a relay. Relayed paths are slower and vary; expect 720p there.
- **FFmpeg on the server** is needed for any tier but Original.
- **Transcodes are lossy.** They tone-map HDR to SDR, carry one audio track at a time, and cannot show bitmap subtitles such as PGS. Original keeps all of these.
- **Keep the server awake.** The Mac mini must stay awake, logged in, and connected to Tailscale. The launchd agent from `scripts/install-flick-serve.sh` runs the server inside `caffeinate`, and the desktop app's own server does the same while **Keep this Mac awake while sharing** is on; see [Wake](#wake) and [keeping the Mac mini awake](REMOTE.md#keep-the-mac-mini-awake-and-reachable).

#### Automatic quality

While a remote video plays on a server that offers transcode tiers, Flick watches for buffering. Two stalls within the first minute on a tier, or one stall longer than five seconds at any time, drop it one tier and reload at the current position, with a message on the video such as "Dropped to 720p after buffering twice." A short stall right after a seek is not counted. It never drops below the lowest tier the server offers, and never raises the tier again.

Choosing a tier yourself in **Quality** turns automatic quality off until that video is closed. To turn it off for a server for good, switch off **Automatic quality** under that server in **Settings → Sharing & Remote → Remote Libraries**. It is on by default, and does nothing for a server without FFmpeg or for a download that has not finished, since those play only at Original.

#### Audio tracks in transcodes

A transcode carries one audio track. When the server has read the file, the player's audio menu lists the file's audio tracks by language, title, and channels (for example "eng · 5.1"), and choosing one reloads the tier at the current position with that track. Without a choice, a transcode uses the file's first audio track. At Original, the menu lists the file's own tracks, as for a local video.

### Continue Watching across machines

Each Flick saves its position in a remote video to the server as it plays, and the server's listing carries the last position any Flick saved there. When a listing arrives, Flick keeps whichever position is newer, its own or the server's. Stop watching on one Mac, and any other Flick paired with the same server resumes from there. A video finished on one machine counts as finished on the others.

### Keep on this Mac

A remote video's menu (right-click its card, or Shift+F10) has **Keep on this Mac** (**Keep on this PC** on Windows, **Keep on this computer** on Linux). It copies the original file to this computer, for watching without the server, such as when travelling. It is offered only while the server answers and the video has finished downloading there.

- The copy goes into Flick's download folder, in a folder named `From <server name>`. Downloads shows it under **Copies to this Mac**, with its progress, speed, and **Cancel**. A copy that fails stays there with its reason, **Retry**, and **Dismiss**; Retry continues from the bytes already copied.
- When the copy finishes, it joins the library as a local video marked "Kept from Mac mini", and the server's card is marked **On this Mac**. It plays from this computer.
- While copying, the server card's menu has **Cancel Copy**. Once kept, it has **Show Local Copy in Folder** and **Remove Local Copy…**, which asks before moving the copy to the Trash, like Delete File. The file on the server is never touched.

### Wake

A server that told this Flick its hardware addresses while it was online, and has stopped answering, gets a **Wake** button: on its row in **Settings → Sharing & Remote → Remote Libraries**, beside its section title in the library, and in its Downloads section. Wake sends a Wake-on-LAN packet and says "Wake packet sent; give it a minute." Then the row updates when the server answers again.

- It works only from the same local network as the sleeping machine. Over Tailscale from elsewhere, the packet cannot reach it.
- The machine must allow waking for network access, and a Mac on Wi-Fi may not wake from a packet. Ethernet is the reliable case.
- A server started with `flick-serve --no-wake-info` does not share its addresses, so no Wake button appears for it.

To avoid needing Wake, keep the sharing machine awake. In the desktop app, **Keep this Mac awake while sharing** in **Settings → Sharing & Remote → Remote Libraries** (macOS only, on by default) stops idle sleep while the server runs; the display can still sleep. The launchd agent for `flick-serve` does the same with `caffeinate`.

### Notifications

Flick shows a system notification when a torrent or link download it is following on another machine finishes ("Sintel finished downloading on Mac mini"), when a kept copy finishes ("… is now on this Mac"), and when queued downloads are sent to a machine that woke up. Flick must be running to notice. Notifications use the system's own tool, `osascript` on macOS and `notify-send` on Linux; Windows shows none yet. They never include paths or tokens.

## Downloading to another machine

A paired machine that allows it can run downloads for you. From the MacBook, start a torrent or a link download on the Mac mini: it uses the Mac mini's disk and connection, and the finished video joins the Mac mini's library, where every paired Flick sees it. The design is in [the remote downloads plan](REMOTE_DOWNLOADS_PLAN.md).

This has been checked with loopback tests and with `curl` against a real Tailscale address. It has not yet been used from a second machine; see [validation](VALIDATION.md#download-to-another-machine-and-onboarding-on-2026-11-10).

**On the machine that keeps the files.** Nothing is accepted until its owner allows it:

- In Flick, open **Settings → Sharing & Remote**, find **Remote Libraries**, turn on **Share my library on Tailscale**, then turn on **Let paired Flicks download to this Mac** in the group below it. Choose the **Downloads folder** (the default is Flick's download folder) and, to let others seed from this machine, add folders under **Folders others may seed from**. Turning the switch off refuses new commands at once.
- With `flick-serve`, pass `--allow-downloads`, and `--download-dir`, `--share-root`, and `--links` as needed. See [accepting downloads](REMOTE.md#accepting-downloads-from-other-flicks).

The owner's own preferences govern what it downloads for others: keep sharing completed downloads, bandwidth limits, and public peer discovery. Another Flick cannot change them, and never chooses a folder; the server saves into its download folder. Link downloads need yt-dlp on that machine.

**Save to.** When a paired machine accepts that kind of download, a **Save to** row appears in the torrent file-selection sheet and the paste-link sheet, and **Seed from** in the Share sheet. It has one segment for this Mac and one for each paired machine, each showing its free space. A machine that cannot be chosen is dimmed and says why: Offline, Connecting…, Pair again, Not accepting downloads, Not accepting links, or Not sharing folders. A sheet opens with the machine chosen last time in this session, else the default from setup, else this Mac. A torrent sent to another machine shows "Finding peers on Mac mini…" with Cancel until the server has the file list.

The command center lists **Download to Mac mini…** for each machine that accepts downloads, and, after you paste a link, **Download to Mac mini** beside the usual download.

**Downloads by machine.** Downloads shows this Mac's section first, then one section per paired machine that accepts downloads or links, by its name. A remote torrent row shows verified progress, download and upload rates, peers, and Checking files, with **Pause** or **Resume**, **Remove · Keep Files**, and **Remove and Delete Files…**. Deleting lists every file the server will delete and needs your confirmation; if the list changed on the server in the meantime, nothing is deleted and the new list is shown. Link downloads on that machine have **Cancel download**, and **Play** when done. **Pause All** and **Resume All** cover every machine. Rows refresh every second while Downloads is open and every minute otherwise. A machine that stops answering keeps its last rows with a line saying so; nothing disappears because a machine is asleep.

**Watch Now before it finishes.** While a remote torrent downloads, its row offers **Watch Now** when the server allows streaming unfinished downloads. The video streams from the server at Original quality, from verified pieces only. A seek into pieces the server does not have yet shows Buffering; the server waits up to 30 seconds for a piece before the player asks again. Lower quality tiers become available once the download completes. When it completes, the row offers **Play**, and the video appears in that machine's library section without a restart.

**Seed from.** Choosing another machine in the Share sheet browses only the folders its owner allowed. **Share This Folder** seeds from there; the magnet link is the server's, and sharing keeps going after this Mac closes.

**Queued for a sleeping machine.** If a torrent or link download sent to another machine gets no answer, because it went to sleep or lost its connection in the meantime, Flick keeps it and says "Mac mini is not answering; queued until it does." Downloads shows it in that machine's section as "Download · Waiting for Mac mini to answer", with **Cancel**. The queue is saved, so it survives quitting Flick. When the machine answers again, Flick sends its queued downloads in order and shows one notification for the batch. A download the machine refuses then is dropped from the queue. Pause, Resume, Remove, and the other commands on existing transfers are never queued.

Limits:

- Only paired machines on your tailnet, with the same pairing token as the library. Nothing is reachable from the Internet or the LAN.
- A download cannot move between machines once started. A machine already shown as offline cannot be chosen under Save to; only a download it did not answer is queued.
- A server looks up at most three torrents and runs at most three link downloads at once; more are refused until one finishes. A lookup waits at most five minutes for peers.
- Unfinished downloads play at Original only; the transcode tiers need the finished file.

## Command center

Press ⌘K on macOS or Ctrl+K elsewhere, from the library or the player. One large field finds library videos and plays them, searches online and lists the results, offers to download a pasted YouTube, X, web, or magnet link, and runs commands such as Open Video, Add Folder, Downloads, Open Settings, Fullscreen, Picture in Picture, Video Adjustments, Queue and Chapters, Media Information, Audio Equalizer, Playback Speed, Save a Screenshot, Copy the Frame, Repeat This Video, Load Audio File, and Quit. In the player, type a time such as `12:34` to go there. A pasted web link also offers **Play without downloading**. Arrow keys choose a row, Enter runs it, and Escape or a click outside closes it. The library's search field shows the shortcut; clicking it opens the command center too.

## Keyboard and mouse

Player keys can be changed in **Settings → Keyboard Shortcuts**, which also lists them. **Keys like** there switches every player key to mpv's and IINA's, or VLC's, as a starting point. Press `?` to show them in the player. Tab, Escape, Enter, number keys, and Ctrl or ⌘ with O, K, comma, L, or Q keep their fixed jobs and can't be reassigned.

On macOS, **Settings → Playback → More playback options → Control playback from any app** makes ⌃⌥⌘ with a key work while another app is in front: Space plays or pauses, ← and → seek, [ and ] go to the previous and next video, ↑ and ↓ change the volume, and M mutes. They need no accessibility permission. Media keys work everywhere without it.

| Key | Action |
| --- | --- |
| Space | Play or pause |
| Left / Right | Seek backward or forward 10 seconds |
| Up / Down | Raise or lower volume |
| M | Mute or unmute |
| F | Toggle fullscreen |
| P | Picture in picture |
| , / . | Previous or next frame |
| J / K / L | Slower or back 10 seconds / pause at normal speed / play, then faster |
| 0–9 | Jump to 0–90% of the video |
| Page Up / Page Down | Previous or next chapter |
| B | Set the A–B loop start, then its end, then clear it |
| [ / ] | Move audio 50 ms earlier or later |
| Z / X | Move subtitles 100 ms earlier or later |
| - / = / Backspace | Slower, faster, normal speed |
| Shift+L | Repeat this video, or stop repeating |
| S | Save a screenshot to Pictures/Flick |
| Shift+S | Copy the frame |
| Shift+T | Copy the text in the frame (macOS) |
| I | Media information |
| Shift+N / Shift+P | Next or previous episode |
| Escape | Exit fullscreen or close a menu |
| Ctrl+O / Cmd+O | Add videos in the library or open a video in the player |
| Ctrl+K / Cmd+K | Open the command center |
| Ctrl+F / Cmd+F | Focus the library search field |
| Ctrl+, / Cmd+, | Open Settings |
| Ctrl+L / Cmd+L | Load a subtitle file |
| Ctrl+Q / Cmd+Q | Quit Flick |
| ? | Show keyboard shortcuts |

Tab and Shift+Tab move between controls, with a focus ring and the control's tooltip. Enter or Space activates the focused control. Arrow keys move between video cards and list rows, and Shift+F10 or the Menu key opens a video's menu: Play, Show in Folder, Mark as Watched or Unwatched, and Remove from Continue Watching. Right-click opens the same menu. Icon controls have descriptive tooltips.

Click or drag the timeline to seek, or the volume slider to adjust sound. Hover the timeline to preview that moment. Scroll up or down on the video to change the volume, or left or right to seek, as in IINA. **Settings → Playback** sets how far the arrow keys seek and whether seeking is exact, and **Player controls** chooses floating, bar, or compact controls in any style. Double-click the video to toggle fullscreen. Chapters and an A–B loop are marked on the timeline.

## Appearance

Flick draws its interface in a macOS, Windows 11, or GNOME style and matches the running system by default. Each style has its own window chrome, sidebar, controls, typography, and player: macOS 27's Liquid Glass with a floating glass HUD on macOS, a transport bar on Windows, and a rounded OSD on GNOME. Choose the style, a light or dark scheme, and an accent color in the **Appearance** group of **Settings**. The native style uses the platform UI font; other styles use the closest installed font or the bundled Inter. Icons come from the free Hugeicons set. See [asset sources and licenses](../assets/README.md).

**Settings** also sets text size, contrast, and button labels under **Accessibility**, and subtitle size, color, background, and position under **Subtitles**. Auto contrast follows the system's increased-contrast setting on macOS, Windows, and GNOME. Colors meet WCAG AA contrast in every style, scheme, and accent.

On macOS, VoiceOver can browse the Flick window, including the library sidebar, search, video and song rows, player controls, Settings, dialogs, and picture in picture. Use **VO–Space** to activate a button or open a library item. Interact with the position or volume slider to adjust it. Position uses the seek step from **Settings → Playback**, and volume changes by five percentage points. Flick keeps the player controls visible while VoiceOver is running.

Flick also announces when a video or song starts, pauses, or resumes. It speaks volume changes once they settle, along with status messages and errors. Player commands are also available in the native menu bar.

## Updates

When a newer Flick is out, the library shows **Flick X is available** above the page. **Download** opens the new version's file for this computer in your browser: the DMG for Apple silicon or Intel Macs, the installer for Windows, or the tarball for Linux. Where a release has no file for this computer, use **What's New** for the release page. Closing the notice hides it until a later version comes out. A downloaded DMG needs **Open Anyway** again, as described in [Install on macOS](../README.md#install-on-macos); the `curl` install command avoids that.

To find out, Flick asks GitHub for the latest release when it opens and every 12 hours while it stays open. That is one request to `api.github.com`, which sees your IP address and Flick's version. Nothing is downloaded or installed on its own. Turn it off in **Settings → General → Check for updates**, which also shows the version you have. `flick --version` prints it too.

## Settings and environment variables

Preferences are saved to `settings.json` in the operating system's per-user application configuration directory. If the file can't be read or parsed, Flick starts with default settings.

Settings takes over the sidebar with its categories: **General**, **Appearance**, **Accessibility**, **Playback**, **Audio**, **Subtitles**, **Sharing & Remote**, **Keyboard Shortcuts**, and **Advanced**. **Library** at the top goes back to the page you came from. The toolbar's search field finds a setting by its name or description and opens its category, and Return opens the first one found. Less-used options are folded away under **More styles**, **More playback options**, and **Older and styled subtitle files**, and the options of a feature that is off stay hidden until it is turned on.

Besides appearance, playback, subtitles, and sharing, Settings has **Audio** (maximum volume up to 200%, ReplayGain, and Spatial Audio on macOS), **Screenshots** under **Playback**, and **Advanced**: video and audio filters in mpv's syntax, extra mpv options as `name=value` separated by semicolons (put a value that contains one in double quotes), and **Show Log**, which opens `flick.log` and libmpv's `mpv.log`. Each launch starts both logs again and keeps the previous Flick log as `flick.previous.log`.

| Variable | Effect |
| --- | --- |
| `FLICK_SETTINGS_PATH` | Full path to a settings file to use instead of `settings.json` in the configuration directory. |
| `FLICK_DATA_DIR` | Base folder for torrent state (in `transfers`), remote library listings and subtitles (in `remote`), log files (in `logs`), and cached posters (in `thumbnails`). By default, torrent state and remote library files go in the platform's data directory and posters in its cache directory. `flick-serve` also keeps its token in `remote` here unless given `--state-dir`. |
| `FLICK_DOWNLOAD_DIR` | Folder for link downloads. Default: `Downloads/Flick` in your home folder. |
| `FLICK_YTDLP` | Full path to yt-dlp, checked before `PATH`. |
| `FLICK_OPENSUBTITLES_KEY` | OpenSubtitles API key. It overrides a key entered in Settings and is never written to `settings.json`. |
| `FLICK_MPV_LIBRARY` | Full path to the libmpv shared library, used instead of searching the usual locations. |
| `FLICK_HWDEC` | Set to `no` to turn off hardware decoding. |
| `FLICK_FFMPEG` | Full path to the FFmpeg that the remote library server uses for quality tiers below Original, checked before `PATH`. |
| `FLICK_REMOTE_TOKEN` | Pairing token for remote libraries. It overrides the token of every paired server and is never written to `settings.json`. |


These variables exist for development and testing:

| Variable | Effect |
| --- | --- |
| `FLICK_AUDIO` | Set to `null` to play without an audio device. |
| `FLICK_LOCAL_TRANSFERS` | Set to any value to keep torrent transfers on this computer: Flick listens on `127.0.0.1` over TCP only and turns off public discovery. |
| `FLICK_INITIAL_PEERS` | Comma-separated `ip:port` peers to add at startup. Entries that don't parse are skipped. |
| `FLICK_DOWNLOAD_LIMIT` | Torrent download limit in bytes per second, overriding the saved limit. Zero and values that aren't whole numbers are ignored. |
| `FLICK_UPDATE_URL` | Address to ask for the latest release instead of GitHub's API, such as a loopback server returning a release listing, to see the update notice. |
