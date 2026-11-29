---
default: minor
---

# Flick tells you when a new version is out

When a newer release is on GitHub, the library shows "Flick X is available" with **Download**, which opens the new DMG on a Mac with Apple silicon, and **What's New**, which opens the release notes. Closing the notice hides it until the next version. Flick checks when it opens and every 12 hours, with one request to GitHub's API. **Settings → Updates** turns that off and shows which version you have.
