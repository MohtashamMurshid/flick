# Changelog

Every release of Flick, newest first. Each section is written from the changesets merged since the release before it; [Releasing](docs/RELEASING.md) explains how.

## 0.1.5 (2026-12-21)

### Features

#### The macOS style looks like Raycast

The macOS style now follows Raycast's design. In dark mode it uses Raycast Dark's colors: the page and toolbar are one near-black surface (`#171717`), the sidebar glass is dimmed, and cards, buttons, borders, and text fields use white at Raycast's opacities.

In both light and dark mode:
- The interface is set in Inter.
- Buttons are 32 px with 8 px corners.
- Sidebar rows are taller.
- Hovered rows are tinted half as much as the current one.
- Section headings are small and gray.
- Shortcut hints show one outlined box per key.
- Menus, dialogs, and tooltips have Raycast's outline and soft layered shadow.
- Hovering a video draws a ring around its poster instead of dimming it.
- Hairlines separate the toolbar and the sidebar.
- The keyboard focus ring is neutral gray.
- Resolution badges are pills.

The other styles are unchanged.

#### Settings opens in categories, with a searchable language list

Settings now takes over the sidebar with its categories (General, Appearance, Accessibility, Playback, Audio, Subtitles, Sharing & Remote, Keyboard Shortcuts, and Advanced) instead of one long page, and the toolbar's search finds any setting by name. Language is a dropdown you can search by the language's own name, its English name, or its code, in place of 86 buttons. Long choices are dropdowns, less-used options are folded away, Subtitles shows a live preview, and subtitle search languages are added from OpenSubtitles' own list of languages. Pages now open at their top instead of where the last one was scrolled.

## 0.1.4 (2026-12-10)

### Features

#### Android: double-tap to seek and touch and hold for 2×, as on YouTube

- Double-tap the left or right side of the video to go back or forward 10 seconds. Keep tapping that side to add 10 seconds per tap. An arc on that side shows the total.
- Touch and hold the video to play at 2× until you let go. A paused video plays while you hold and pauses again when you let go. Your chosen speed comes back afterwards.
- A single tap still shows or hides the controls. A tap on either side now waits a moment to check for a second tap.
- TalkBack users can go back or forward 10 seconds from the video's actions menu.
- "Opening video…" and the buffering spinner appear only after 300 ms, then stay at least 400 ms, so quick loads no longer flash them.
- The gestures are off in Picture in Picture. With Remove animations on, the arc, arrows, and 2× label appear and disappear without motion.

#### Hold to play at 2×, volume on every step, and seeks that add up

- Holding Space (or whatever key plays and pauses), or holding the mouse button on the video, plays at 2× until you let go, then goes back to the speed you had. A "2×" badge shows at the top of the video while it lasts. A quick press still pauses, a click still does what it did, and dragging doesn't count as holding. The faster speed is never remembered for next time.
- ↑ and ↓ now show the volume on every step, not only above 100%, and muting shows "Muted". Screen readers still hear the level once.
- Pressing ← or → several times in a row now moves by all of the presses, even before the video catches up, and shows the total, such as "+30 s · 12:34".

#### Install Flick on Fedora with DNF

The x86_64 RPM adds Flick to the application menu and uses Fedora's system libraries.

#### Double-tap to skip and hold for 2× on iPhone and iPad

- Double-tap the left or right side of the video to go back or forward 10 seconds. Keep tapping the same side to add 10 seconds each time. A soft arc on that side shows "10 seconds", "20 seconds", and so on.
- While a video plays, press and hold it to watch at 2×. A "2×" label shows at the top while you hold, and the speed goes back to what it was when you let go.
- A single tap still shows and hides the controls. The middle of the video and the player's own buttons work as before. None of this applies in Picture in Picture.
- With VoiceOver, the video offers Skip Back 10 Seconds and Skip Forward 10 Seconds as actions.
- With Reduce Motion on, the side indicator fades in and out without the ripple or moving arrows.
- The player's full-screen button no longer leaves a black screen. The video keeps playing in full screen with its speed, captions, and the new gestures, and goes on playing when you leave full screen.
- "Opening video…" appears only once opening has taken 0.3 seconds, and then stays at least 0.4 seconds, so a video that opens quickly no longer flashes it.

#### Watch a streamed video in any browser

- Open a **Stream on this network** link in a browser on a phone, tablet, or computer to get a player page. VLC, TVs, and other Flicks still get the video itself from the same link.
- The page plays the file as it is when the browser can. Otherwise Flick converts it to H.264 and AAC as the browser plays, from wherever you seek, so AVI, MKV with DTS or TrueHD sound, HEVC, and other formats play in Chrome, Firefox, and Safari. The macOS app includes the FFmpeg this needs; elsewhere Flick uses an installed one.
- **Stream Converted** links open in a browser too, starting where streaming started, with a timeline that grows as Flick converts more.
- The page has the controls of Flick's own player: skips, the timeline, volume, speed, picture in picture, AirPlay in Safari, full screen, keyboard shortcuts, and double taps on a phone.
- When Flick stops streaming, an open page says so instead of spinning.

#### Watch your library from any browser

- [flick.mohtasham.dev/watch](https://flick.mohtasham.dev/watch) lists a shared library and plays it in a browser on any device in your tailnet, laid out like Flick's own library with Continue Watching, Shows, and Films. The videos come straight from your computer over Tailscale; nothing is uploaded.
- Turn on **Allow browsers** under **Share my library on Tailscale** in **Settings → Remote Libraries**, or start `flick-serve` with `--web`. The browser pairs with the same six-digit code another Flick uses, and remembers it until **Sign Out**.
- Videos the browser can't play as they are play at a converted quality. The player switches qualities, audio tracks in a conversion, and subtitles, and Continue Watching follows you between browsers and Flicks.
- Browsers need HTTPS, so the library server also speaks HTTPS on its port with your computer's Tailscale certificate. Other Flicks keep using plain HTTP.

### Fixes

- Keep Flick open when the Linux desktop changes its color scheme
- Wait for playback cleanup before exiting Flick

## 0.1.3 (2026-12-01)

### Features

- Browse media servers, shared folders, internet radio, and podcasts from Network
- Control Flick from a phone browser or VLC remote app

#### Audio effects, stereo modes, pitch, visualizations, and passthrough

The audio menu gains Effects: a compressor, a volume normalizer, a stereo widener, headphone crossfeed, a spatializer, stereo modes including karaoke, and visualizations for files without a picture. The equalizer gains a preamp and saved presets, the speed menu pitch in semitones, and Settings › Audio output channels and Dolby and DTS passthrough. Subtitles gain a frame-rate choice and sync by marking (Shift+H, Shift+J, Shift+K).

#### Switch audio tracks, and play DTS, TrueHD, and Blu-ray PCM recordings, on AVFoundation

On macOS, choosing another audio track in an MKV, WebM, TS, M2TS, AVI, or FLV video used to move playback to libmpv, which uses more power. Now AVFoundation switches tracks itself, in place: the picture, position, pause, and subtitles stay as they were. Transport streams, Blu-ray M2TS files, and AVIs with DTS (including DTS-HD), Dolby TrueHD, Blu-ray PCM, or 7.1 E-AC-3 audio also stay on AVFoundation now, decoded losslessly by the bundled FFmpeg, as MKV files already were. Tracks AVFoundation can't take, and audio delay, still move playback to libmpv on the track you chose.

#### Half the power of VLC for everyday videos

On macOS, MP4 and MOV videos in H.264, HEVC, or ProRes without subtitles play through AVFoundation, macOS's own video engine: a 4K60 video takes 2.7% of a core instead of VLC's 5.7%, with a third of the compositing work, and opens in under a second. Effects, subtitle files, audio effects, and volume over 100% move playback to Flick's own engine in place, at the same moment. Settings › Playback can turn it off.

#### Movie rips with DTS, TrueHD, FLAC, and Vorbis audio stay on AVFoundation

On macOS, MKV and WebM videos whose audio AVFoundation couldn't carry used to play through libmpv, at more CPU than VLC. FLAC, ALAC, MP3, and PCM tracks now reach AVFoundation bit for bit, and DTS (including DTS-HD Master Audio), Dolby TrueHD, Vorbis, and MPEG Layer II are decoded by the bundled FFmpeg into lossless PCM at their own rate and channel layout, up to 7.1. Seeking and the end of the file keep the audio sample-exact and in sync. Passthrough to a receiver, audio effects only libmpv has, and switching to another audio track still move playback to libmpv.

#### Blu-ray menus, titles, and chapters

Open Disc runs a Blu-ray's HDMV menus with libbluray, from a `BDMV` folder or an ISO image: First Play, the Top Menu, and pop-up menus, drawn over the video. Use the arrow keys and Enter, or hover and click, on a menu that shows. The Playback menu and command center call the Top Menu and pop-up menu and jump to a title or chapter. Flick says when a disc is encrypted.

#### Blu-ray text subtitles and Java menus

Blu-ray text subtitles (TextST) now show, drawn with the disc's own fonts, and appear in Audio & subtitles with their languages, such as "eng (text)". They follow the disc's choice and turn on, off, or to another language at once. Blu-ray menus written in Java (BD-J) now run when a Java runtime is installed, as in VLC: Flick ships libbluray's Java classes in the macOS and Windows packages, and the Linux package recommends them. Without Java, such a disc plays its main title and Flick says its menus need Java.

#### Stream converted to the network

Convert / Save's Stream Converted serves the playing video, or a network stream, as H.264 and AAC HLS from the current moment, encoded in hardware as it streams, for TVs and phones that can't play the original.

#### Flick in ten more languages

Flick now follows your system language when a translation is available. Choose a different language in Settings → Appearance → Language, then restart Flick.

#### Discs, capture devices, Open Recent, scripts, Messages, and command-line options

Open Disc plays Blu-ray folders and images, a DVD's main title, and audio CDs. Cameras and screens can be opened from the command center. File › Open Recent lists the last ten videos. Settings › Advanced runs mpv's Lua and JavaScript scripts and can open mpv's JSON IPC socket. Help › Messages shows Flick's and libmpv's log. `flick` takes VLC's options, such as `--fullscreen`, `--start`, `--sub-file`, and `--play-and-exit`, and a second launch hands its files to the running Flick.

#### DVD menus, titles, and chapters

Open Disc navigates DVD-Video folders and ISO images with libdvdnav. Use the arrow keys and Enter, or hover and click, to operate the disc's menu. The Playback menu and command center open the DVD's Title and Root menus and jump to a title or chapter.

#### FFmpeg for YouTube downloads

YouTube offers its best video and audio only as separate streams, which yt-dlp joins with FFmpeg. The macOS app now carries FFmpeg's `ffmpeg` and `ffprobe`, so YouTube downloads work without installing anything else. On Windows and Linux, **Install yt-dlp** also installs FFmpeg when none is found, and a video that fails for want of FFmpeg offers **Install FFmpeg**: Flick downloads yt-dlp's FFmpeg build, checks it against the release's checksums, and starts the download again. The Linux `.deb` recommends `ffmpeg`.

#### Play local and remote Flick videos on Android

The native Android app for phones and tablets is available to build from source. It plays videos picked from the device or opened from other apps, and pairs with a Flick library to play originals or server-transcoded streams, with subtitles, an audio choice, Picture in Picture, and synced resume positions.

#### Watch Flick remote libraries on Apple TV

A tvOS app is available to build from source. It pairs with a Flick library from the Siri Remote, shows films and shows as poster grids, and plays originals or server-transcoded streams in the system player with sidecar subtitles and synced resume positions.

#### Play local and remote Flick videos on iPhone and iPad

The native iOS app is available to build from source. It imports videos from Files and pairs with a Flick library to play originals or server-transcoded streams, with subtitles and synced resume positions.

#### Music, tag editing, and playlists

Import audio files and browse albums, artists, and songs in Music. Play through an album in track order and edit embedded tags on supported local files. Open playlists and CUE sheets, and save the player queue as M3U8.

#### Albums play without a gap

The next song in the queue opens before the current one ends, and the sound plays straight on from one to the other, as live albums and DJ mixes need. Before, each song stopped the audio output and the next started it again.

#### Control playback from any app

On macOS, Settings › Playback › Control playback from any app makes Control-Option-Command with Space, the arrow keys, the brackets, or M play, pause, seek, skip, change the volume, and mute while another app is in front, as VLC's global hotkeys do. No accessibility permission is needed.

#### Present video on the GPU on macOS

Video now goes from VideoToolbox to the screen without leaving the GPU: libmpv's OpenGL renderer draws into IOSurfaces that a Core Animation layer shows beneath the interface. Playing 4K60 H.264 takes about a tenth of the CPU it did. Settings › Playback › High-quality scaling chooses libmpv's sharper scalers over the efficient default. `FLICK_PRESENTATION=software` keeps the old path.

#### Install yt-dlp from a failed download

A video link that fails because yt-dlp isn't installed now offers **Install yt-dlp**. Flick downloads yt-dlp's official build, checks it against the release's checksums, and starts the download again. Adding the same link twice retries its row instead of adding another.

#### Browse and control Flick with VoiceOver

On macOS, VoiceOver can read the library, player controls, Settings, and dialogs. Open a video or song from the library, activate player buttons, and adjust the position and volume sliders directly with VoiceOver.

#### Faster MKV playback on macOS

Flick plays compatible H.264 and HEVC MKVs through AVFoundation, remuxing them on demand without re-encoding. Chapters and tracks are available in the player. Selecting an alternate track or taking a screenshot switches to libmpv at the current position.

#### Flick in 77 languages

Flick now speaks 66 more languages, from Arabic to Vietnamese, chosen from your system's language or in Settings → Appearance → Language. Text wraps between words in every script, and Arabic, Hebrew, Persian, and Urdu paragraphs wrap in reading order.

#### Releases for Intel Macs, Windows, and Linux

Releases now include a DMG for Intel Macs, a Windows zip with libmpv inside, and a Linux `.deb` and tarball that use the system's libmpv. The install script picks the DMG for the Mac's hardware, and the update notice offers each platform its own download.

#### Three more visualizations, on black

Songs without a picture can show glowing trails, a histogram, or the stereo field, besides the spectrum, waveform, frequencies, vectorscope, and meter. The waveform, vectorscope, and meter now draw on black instead of over a checkerboard.

#### Play MPEG-2 and interlaced broadcasts on AVFoundation

DVD-style `.mpg` and `.vob` files and broadcast recordings with MPEG-2 or interlaced H.264 now play on macOS through AVFoundation instead of libmpv, deinterlaced on the GPU with VLC's default method. Apple silicon has no hardware decoder for this video, and Apple's software decoders cost about twice what FFmpeg's does, so Flick decodes the picture with its bundled FFmpeg while AVFoundation plays the sound, switches audio tracks, and keeps time. A 1080i broadcast takes less than half the CPU VLC needs, and half what AVFoundation's own decoding did.

#### Image and styled subtitles on macOS’s video engine

Compatible local videos keep playing through AVFoundation with Blu-ray PGS, DVD VobSub, and styled SSA/ASS subtitles, from MKV tracks or from `.sup`, `.idx`/`.sub`, and `.ass` files. Flick draws them where libmpv would, in the player and in Picture in Picture, with your subtitle size and position, subtitle delay, and track switching. Styled subtitles keep their script’s positioning, animations, and fonts, including fonts attached to an MKV. **Restyle styled subtitles** still plays them through libmpv.

#### Picture adjustments without leaving AVFoundation

Brightness, contrast, saturation, gamma, hue, and the sharpen, denoise, blur, grayscale, sepia, invert, posterize, edges, and vignette effects no longer hand an AVFoundation video to libmpv. The compositor applies them with Core Image on the GPU, at a third of libmpv's CPU for the same picture.

#### Geometry adjustments on AVFoundation

Rotate, flip, mirror, crop, zoom, pan, and change the aspect ratio while a video keeps playing through AVFoundation on macOS. These adjustments work alongside the native color controls and Core Image effects, including in picture in picture.

#### Text subtitles on macOS’s video engine

Compatible local videos keep playing through AVFoundation with SRT or WebVTT files, plain SSA/ASS, and supported embedded text tracks. Flick draws both selected subtitle tracks in the player and in Picture in Picture, with the font, size, color, position, and delay you set. Image subtitles and advanced styling use libmpv.

#### Nine more languages

Flick now speaks Asturian, Aragonese, Corsican, Friulian, Walloon, Valencian, Bodo, Maithili, and Kashmiri, for 86 languages in all, including every language VLC ships at least half translated. A system set to Valencian (`ca-ES-valencia`) gets Valencian rather than Catalan, and Kashmiri, written in Perso-Arabic script, reads right to left.

#### Play videos on Google Cast and DLNA TVs

Choose Play on in the player title bar to send a video to a TV on your network. Seek, pause, or change the volume from Flick, and return to the computer at the TV's position.

#### TV recordings, Blu-ray rips, AVI, and FLV through AVFoundation

On macOS, MPEG transport streams (`.ts`, `.m2ts`, `.mts`, including Blu-ray rips, AVCHD camcorder files, and broadcast recordings), AVI, and FLV now play through AVFoundation instead of libmpv when they hold H.264 or HEVC video with AAC (including the LATM that DVB-T2 broadcasts send), AC-3, E-AC-3, MP3, or MP2 sound. Flick remuxes them on demand, as it does MKV, keeping the picture and sound in step across 33-bit clock wraps and spliced recordings. DVB subtitles and Blu-ray PGS subtitles in transport streams, and DVB subtitles in MKV, are drawn over AVFoundation's picture where libmpv puts them, and a recording's teletext subtitle pages are added as tracks there too. Choosing another audio track still moves playback to libmpv at the same moment, as do MPEG-2, VC-1, and Xvid video, and DTS, TrueHD, and PCM sound.

#### A mirrored window in right-to-left languages

In Arabic, Hebrew, Persian, Urdu, and Uyghur, Flick's window now reads from the right: the sidebar, toolbars, panels, and window buttons are mirrored, and the back button points right. The player's controls and timeline stay left to right.

#### NVDA, JAWS, Narrator, and Orca hear the player

On Windows and Linux, screen readers now hear what VoiceOver hears on macOS: the title when something starts, pausing and playing, the volume, status messages, and errors. On every system they also hear the page's name when the library shows another page. The play button is read as a button named Play or Pause, not as a check box, and the player's controls stay on screen while any screen reader is running.

#### SRT streams

`srt://` addresses play like other stream addresses, as a caller or a listener, with a stream ID, passphrase, and latency, as in VLC. Flick receives SRT itself, since its libmpv's FFmpeg has none.

#### Network streams, recording, bookmarks, sleep timer, and Convert / Save

Paste rtsp, rtmp, udp, mms, ftp, and other stream addresses into the command center to play them. Record (Shift+R) saves the playing stream without re-encoding. Bookmarks (Shift+B) keep named times in each video. The sleep timer pauses or quits after some minutes or at the end of the video or queue. Convert / Save turns a video into H.264, HEVC, VP9, ProRes, AAC, MP3, or FLAC with the hardware encoder, and streams the playing file to other devices on the network.

#### Teletext subtitles and pages

Teletext subtitle pages in TV recordings become subtitle tracks, named by page and language, with each language's national letters. Flick reads them itself, since its libmpv has no teletext decoder. Audio & subtitles › Teletext browses the recording's pages as they were at the playing moment.

#### Video effects, zoom, pan, deinterlacing modes, and 360° video

The Video panel gains zoom (fit, fill, 1:2, 1:1, 2:1) and pan, eleven deinterlacing modes including VideoToolbox's and inverse telecine, fourteen effects (sharpen, denoise, deband, film grain, blur, grayscale, sepia, invert, posterize, edges, vignette, psychedelic, wave, and ripple), and a 360° view for spherical video, which you drag to look around. On the GPU the color equalizer, rotation, crop, and effects cost no CPU. New keys jump 3 seconds, 1 minute, or 5 minutes, zoom, pan, and cycle the aspect ratio, crop, zoom, and deinterlacing.

#### Text and a logo over the video

Settings › Overlays puts text over every video, as VLC's Marquee does, with the title, time, duration, and clock filled in as it plays, and an image, as VLC's Logo, with its opacity. Each goes in a corner or the center.

#### Video wall

On macOS, Video › Video wall splits the picture across 2 × 1 to 3 × 3 windows, one part in each, as VLC's wall filter does. Each window can go on its own display. Every window draws the same GPU frames, with libmpv or AVFoundation, without decoding again.

#### VoiceOver speaks the player

With VoiceOver on, Flick speaks the title when something starts, pausing and playing, the volume, status messages, and errors. Every player command is in the menu bar, which VoiceOver reads.

#### Video on the GPU on Wayland

On Linux desktops that use Wayland, as GNOME and KDE do by default, Flick draws video on the GPU, as VLC does, instead of in software. libmpv's OpenGL renderer draws each frame beneath Flick's controls, and VAAPI-decoded frames go to the screen without being copied to memory, which uses much less power. Picture in picture takes the video with it. X11 sessions, and systems without EGL, keep drawing video in software. `FLICK_PRESENTATION=software` turns the GPU path off.

#### Hardware playback for WebM on macOS

Flick plays indexed VP9 and AV1 videos with Opus or AAC in WebM and MKV through AVFoundation when VideoToolbox supports hardware decoding. Files with Vorbis audio continue to play through libmpv.

#### Video on the GPU on Windows

On Windows, libmpv draws video with Direct3D 11 into a window beneath Flick's controls, and decodes with D3D11VA without copying frames back, as VLC's Direct3D 11 output does. Video no longer goes through a software renderer and an image upload for every frame, which cost more power. Flick still draws in software when Direct3D 11 output can't start, over remote desktop, or with `FLICK_PRESENTATION=software`.

#### Screen readers on Windows and Linux

Narrator, NVDA, and JAWS on Windows, and Orca on Linux, can read Flick and operate it: the library, player controls, Settings, dialogs, and picture in picture. They get the same labels, values, and states VoiceOver reads on macOS, and can press buttons, move the seek and volume sliders, type in fields, and scroll lists.

#### Present video on the GPU on X11

On X11, libmpv's OpenGL renderer now draws each frame into a texture it shares with Flick's interface, which paints it where the video goes, as VLC draws video on the GPU there. Frames are no longer scaled on the CPU and uploaded one at a time, and VAAPI frames stay on the GPU. Picture in picture shows the same textures. Where OpenGL and Vulkan can't share memory, video stays in software, as it does with `FLICK_PRESENTATION=software`.

### Fixes

#### Keep boosted and equalized audio on macOS's own engine

MP4 and MOV videos playing through AVFoundation now stay there when you raise the volume above 100%, use the equalizer or preamp, or pick a stereo mode on a stereo track. Before, these settings moved playback to libmpv, which uses more power. Peaks above full scale are rounded off instead of clipped. MKV and WebM videos still move to libmpv for these settings.

#### Deinterlace at the frame rate by default on libmpv

When libmpv decodes interlaced video in software (DVDs, MPEG-2 and VC-1 broadcasts, interlaced H.264 on Apple silicon), automatic deinterlacing now gives one picture per frame, as VLC's default and Flick's AVFoundation engine do, instead of one per field. A 1080i MPEG-2 broadcast takes about 40% less CPU. Bwdif and Yadif 2× in the Video panel still give one picture per field.

#### Keep macOS capture devices playing

Screen, camera, and microphone capture in the command center and File menu now uses a native macOS capture session. Screens support hiding the cursor, and you can include the default microphone with a screen or camera. Use Shift+R to record or Convert / Save to encode the capture while it plays.

#### The macOS style's sidebar shows the desktop through it, like Finder

- On macOS, the sidebar blurs the desktop behind the window, using macOS's own sidebar material. It turns solid while the window is inactive, when Reduce transparency or high contrast is on, and in the player. The page, toolbar, posters, video, menus, and dialogs stay opaque.
- The toolbar no longer has a line under it. Scrolled content fades out under the toolbar instead.
- Poster cards no longer show Remove and Delete… under every video. A "…" button appears over the poster's corner on hover or keyboard focus and opens the video's menu. List rows show it at their end the same way. Right-click and Tab still reach every action.

#### Half the GPU time for ordinary video

Standard-range video without effects is drawn in one pass, straight to the screen, which halves the GPU time and saves some CPU. HDR, wide-gamut color, effects, and high-quality scaling keep the full pipeline.

#### Puzzle effect

The Video panel's Puzzle shuffles the picture into 16 tiles, as VLC's does; click two tiles to swap them until the picture is whole.

## 0.1.2 (2026-11-29)

### Features

#### Library and Downloads pages say what's happening, with a way forward

- Adding videos to an empty library keeps the welcome screen up and shows the progress where you dropped them, instead of "No videos in your library yet" under "Adding videos…".
- A folder with no videos in it says "No supported videos in *folder*" and offers Choose Another Folder. A finished import confirms how many videos it added.
- Empty pages offer the next step: Add Folder… and Add Videos… for an empty library, Show All Videos when a filter or search matches nothing, Paste Link and Share Files… on an empty Downloads page. Home no longer shows "See All" over nothing.
- Downloads shows "Checking saved downloads…" while transfers are restored, and the reason with Retry when downloads are unavailable. It no longer says "No transfers yet" before it knows.
- Try Again on a failed link download keeps the row where it is and shows "Retrying…". Waits with no percentage, such as starting or processing, show a dashed bar instead of an empty one that looks stalled, and failed downloads are marked with an alert icon.

#### Smoother player controls, and clearer opening, buffering, and failed states

- The player's controls no longer blink when you move the pointer while they fade out. They fade back from where they are, and subtitles stay above them until they have fully gone. While they fade out they ignore clicks, and a click brings them back instead. A key press shows them at once.
- Opening a video shows nothing for a fast open. A slow one shows "Opening *title*…" with a spinner and Back.
- A video that can't be opened says why, with Try Again and Back. It stays that way after you dismiss the error message. Try Again shows "Retrying…" while it works, and a minor playback error no longer counts as a failed open.
- "Buffering…" has a spinner, fades in and out, and no longer flickers on network streams. Picture in picture shows it too.
- Picture in picture's controls fade in and out on hover, and opening it no longer shows a second "Playing in picture in picture" message.
- The timeline preview keeps its size while the first frame loads, stays inside the window at either end, and fades in and out. In the styles that hide the scrub knob until you press, the knob also shows while you hover the timeline.

#### Messages show in the library, and menus, panels, and dialogs fade in

Messages such as "Moved to Trash", "Plays next", "Preparing 720p…", and a
sleeping remote machine's queued download now show in the library too, at the
bottom of the window, not only over a video. Copy Magnet Link says it copied.
A run of volume steps updates one message instead of replaying it, and
messages over a video, such as volume and seeking, appear at once.

Player panels fade in beside the button that opened them; Queue, Media
Information, and Keyboard Shortcuts now open under the title bar. Right-click
menus fade in where you clicked, and dialogs fade in and out in place. A
closing dialog no longer takes clicks or keys. An error in the library stays
in view above the page however far down it is scrolled, and long details
scroll inside it. Dragging files over the window shows what dropping does,
only where the drop would land. Anything opened or closed from the keyboard,
or with Reduce Motion on, appears or goes at once.

### Fixes

#### The command center no longer says "No matches" while it is still searching online

The online section shows one thing at a time: searching, its results, nothing
found, or what went wrong with Try Again. The menu under the search field
does the same, so it no longer says "No videos found" beside "Still
searching…". A search that can't start ends with the reason instead of
searching forever, and the spinner waits a moment so a fast answer doesn't
flash it. Once it shows, it stays long enough not to flicker.

#### Posters no longer flash black, and switches and buttons respond to the pointer

- A poster that is still loading shows its placeholder instead of a black box.
- Clicking a switch slides its knob across. It stays still under Reduce motion and when toggled from the keyboard.
- Buttons show a pressed state while you hold them, in every interface style.

## 0.1.1 (2026-11-29)

### Features

#### The macOS style follows macOS 27's Liquid Glass

The sidebar now runs edge to edge beside a uniform toolbar, whose buttons and search field sit on glass capsules. Buttons, switches, sliders, segmented controls, grouped lists, and menus take macOS 27's sizes and shapes. The floating player controls are glass. Video posters now have rounded corners in every style.

#### Flick tells you when a new version is out

When a newer release is on GitHub, the library shows "Flick X is available" with **Download**, which opens the new DMG on a Mac with Apple silicon, and **What's New**, which opens the release notes. Closing the notice hides it until the next version. Flick checks when it opens and every 12 hours, with one request to GitHub's API. **Settings → Updates** turns that off and shows which version you have.

### Fixes

#### Pairing by code no longer fails with "Connection reset by peer"

A Flick serving its library sometimes refused a pairing code before reading the whole request, which reset the connection before the answer arrived.

## 0.1.0 (2026-11-29)

### Features

#### Prebuilt macOS download

Each release now has `Flick-macOS-arm64.dmg`, a self-contained app for Macs with Apple silicon that carries its own libmpv, and its SHA-256 checksum. The app is signed ad hoc and not notarized, so macOS blocks its first launch. Either allow it once in **System Settings → Privacy & Security → Open Anyway**, or install with `curl -fsSL https://flick.mohtasham.dev/install.sh | bash`, which checks the checksum and installs without the quarantine prompt. Intel Macs, Windows, and Linux still build from source.

#### `--version` for every program

`flick`, `flick-serve`, `flick-transfer`, and `flick-fetch` print their version with `--version` or `-V`.
