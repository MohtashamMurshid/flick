---
default: minor
---

# Watch your library from any browser

- [flick.mohtasham.dev/watch](https://flick.mohtasham.dev/watch) lists a shared library and plays it in a browser on any device in your tailnet, laid out like Flick's own library with Continue Watching, Shows, and Films. The videos come straight from your computer over Tailscale; nothing is uploaded.
- Turn on **Allow browsers** under **Share my library on Tailscale** in **Settings → Remote Libraries**, or start `flick-serve` with `--web`. The browser pairs with the same six-digit code another Flick uses, and remembers it until **Sign Out**.
- Videos the browser can't play as they are play at a converted quality. The player switches qualities, audio tracks in a conversion, and subtitles, and Continue Watching follows you between browsers and Flicks.
- Browsers need HTTPS, so the library server also speaks HTTPS on its port with your computer's Tailscale certificate. Other Flicks keep using plain HTTP.
