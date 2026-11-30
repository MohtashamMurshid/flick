---
default: minor
---

# Teletext subtitles and pages

Teletext subtitle pages in TV recordings become subtitle tracks, named by page and language, with each language's national letters. Flick reads them itself, since its libmpv has no teletext decoder. Recordings with teletext or DVB subtitles play through libmpv rather than AVFoundation, which would skip them. Audio & subtitles › Teletext browses the recording's pages as they were at the playing moment.
