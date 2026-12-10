# Flick's browser player

`flick-player.js` and `flick-player.css` put the controls of Flick's own player around a `<video>` element: the title over the picture, and one floating bar with play and pause, 10-second skips, the timeline, volume, speed, subtitles, quality and audio, picture in picture, AirPlay in Safari, and full screen. It has the keyboard shortcuts of the desktop player, double taps on the sides of a phone's screen, the lock screen's media controls, and loads files or HLS, through hls.js where the browser has no HLS of its own. It has no dependencies.

Two pages use it:

- the page a **Stream on this network** link opens in a browser, served by `crates/flick-cast`, which compiles these files in;
- [flick.mohtasham.dev/watch](https://flick.mohtasham.dev/watch), in `apps/website`, which keeps a copy in `src/player/`, because the site deploys from its own folder.

After changing a file here, run `npm run sync-player` in `apps/website` and commit the copies. `cargo test -p flick-cast` fails while they differ. `flick-player.d.ts` gives the website's TypeScript the player's types.

The page decides what to play and what to do when it fails; the player reports failures after playback started (`onFailure`) and long waits for data (`onStall`) so the page can check whether its source is gone. The styles use no inline `style` attributes, so pages can forbid them in their Content-Security-Policy.
