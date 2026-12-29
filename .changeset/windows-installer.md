---
default: minor
---

# Windows per-user installer

Flick for Windows now ships as a per-user Inno Setup installer (`Flick-Windows-x86_64-setup.exe`) instead of a portable zip archive. It installs to `%LOCALAPPDATA%\Programs\Flick` without requiring administrator privileges, adds Start Menu (and optional Desktop) shortcuts, registers optional HKCU file and URL associations (`Open with Flick` for video, audio, torrent files, and `magnet:` / `flick:` links), and includes a standard Windows Apps & Features uninstaller.
