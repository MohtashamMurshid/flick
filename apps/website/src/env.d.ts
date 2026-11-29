interface ImportMetaEnv {
  /** Optional, build time only: raises GitHub's API limit for the stats. */
  readonly GITHUB_TOKEN?: string;
}

interface ImportMeta {
  readonly env: ImportMetaEnv;
}
