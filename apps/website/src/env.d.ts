interface ImportMetaEnv {
  /** Optional, build time only: raises GitHub's API limit for the stats. */
  readonly GITHUB_TOKEN?: string;
}

interface ImportMeta {
  readonly env: ImportMetaEnv;
}

// hls.js names no types for its light build; it has the same API.
declare module "hls.js/light" {
  export { default } from "hls.js";
}
