// @ts-check
import { defineConfig } from "astro/config";

// A static site: `npm run build` writes plain HTML, CSS, and JS to dist/.
export default defineConfig({
  site: "https://flick.mohtasham.dev",
  build: {
    // Keep CSS and JS in files, so the Content-Security-Policy in vercel.json
    // can forbid inline styles and scripts.
    inlineStylesheets: "never",
  },
  vite: {
    build: {
      assetsInlineLimit: 0,
    },
  },
  devToolbar: {
    enabled: false,
  },
});
