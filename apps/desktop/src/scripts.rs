//! Extensions, as VLC's Lua extensions and its RC interface: mpv's own
//! user scripts, and mpv's JSON IPC socket for other programs.
//!
//! Scripts are Lua (`.lua`) or JavaScript (`.js`) files, or folders with a
//! `main.lua` or `main.js`, in the scripts folder; the whole mpv script
//! ecosystem works, such as SponsorBlock, autoload, or quality menus.
//! libmpv runs them; Flick turns on libmpv's on-screen messages for them
//! and passes keys it doesn't use itself on to them, so their key bindings
//! work.

use std::path::{Path, PathBuf};

/// Where scripts are looked for unless Settings names another folder.
pub fn default_folder() -> PathBuf {
    crate::remote_client::default_data_dir().join("scripts")
}

/// The scripts in `folder`: Lua and JavaScript files, and folders holding
/// a `main.lua` or `main.js`, sorted by name. Hidden entries are skipped.
pub fn find(folder: &Path) -> Vec<PathBuf> {
    let mut scripts: Vec<PathBuf> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            let hidden = path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with('.'));
            let script = path
                .extension()
                .is_some_and(|extension| extension == "lua" || extension == "js");
            let package = path.is_dir()
                && (path.join("main.lua").is_file() || path.join("main.js").is_file());
            !hidden && ((script && path.is_file()) || package)
        })
        .collect();
    scripts.sort();
    scripts
}

/// mpv's JSON IPC socket, which programs such as remote controls and
/// `socat` can use to send mpv commands: a Unix socket in the data folder,
/// or a named pipe on Windows.
pub fn ipc_path() -> String {
    if cfg!(windows) {
        r"\\.\pipe\flick-mpv".to_owned()
    } else {
        crate::remote_client::default_data_dir()
            .join("mpv.sock")
            .to_string_lossy()
            .into_owned()
    }
}

/// mpv's name for a GPUI keystroke, such as `Ctrl+x`, `A` for Shift and
/// a, `SPACE`, or `F5`; None for keys mpv has no name for.
pub fn mpv_key(key: &str, control: bool, alt: bool, shift: bool, platform: bool) -> Option<String> {
    let named = match key {
        "space" => "SPACE",
        "enter" => "ENTER",
        "escape" => "ESC",
        "backspace" => "BS",
        "tab" => "TAB",
        "left" => "LEFT",
        "right" => "RIGHT",
        "up" => "UP",
        "down" => "DOWN",
        "pageup" => "PGUP",
        "pagedown" => "PGDWN",
        "home" => "HOME",
        "end" => "END",
        "delete" => "DEL",
        "insert" => "INS",
        "#" => "SHARP",
        _ => "",
    };
    let mut shift = shift;
    let base = if !named.is_empty() {
        named.to_owned()
    } else if let Some(number) = key
        .strip_prefix('f')
        .filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
    {
        format!("F{number}")
    } else if key.chars().count() == 1 {
        let c = key.chars().next()?;
        if c.is_ascii_alphabetic() && shift {
            // mpv names a shifted letter by its capital.
            shift = false;
            c.to_ascii_uppercase().to_string()
        } else {
            if !c.is_ascii_alphanumeric() {
                // A symbol already carries Shift, as GPUI reports it.
                shift = false;
            }
            c.to_string()
        }
    } else {
        return None;
    };
    let mut name = String::new();
    for (on, prefix) in [
        (control, "Ctrl+"),
        (alt, "Alt+"),
        (platform, "Meta+"),
        (shift, "Shift+"),
    ] {
        if on {
            name.push_str(prefix);
        }
    }
    name.push_str(&base);
    Some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_get_mpvs_names() {
        assert_eq!(
            mpv_key("a", false, false, false, false).as_deref(),
            Some("a")
        );
        assert_eq!(
            mpv_key("a", false, false, true, false).as_deref(),
            Some("A")
        );
        assert_eq!(
            mpv_key("x", true, false, false, false).as_deref(),
            Some("Ctrl+x")
        );
        assert_eq!(
            mpv_key("space", false, true, false, false).as_deref(),
            Some("Alt+SPACE")
        );
        assert_eq!(
            mpv_key("f5", false, false, false, false).as_deref(),
            Some("F5")
        );
        assert_eq!(
            mpv_key("left", false, false, true, false).as_deref(),
            Some("Shift+LEFT")
        );
        assert_eq!(
            mpv_key("?", false, false, true, false).as_deref(),
            Some("?")
        );
        assert_eq!(
            mpv_key("#", false, false, false, false).as_deref(),
            Some("SHARP")
        );
        assert_eq!(
            mpv_key("k", false, false, false, true).as_deref(),
            Some("Meta+k")
        );
        assert_eq!(mpv_key("unknownkey", false, false, false, false), None);
        assert_eq!(
            mpv_key("f", false, false, false, false).as_deref(),
            Some("f")
        );
    }

    #[test]
    fn scripts_are_files_and_packages_but_not_hidden_or_other_files() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        std::fs::write(root.join("b.lua"), "").unwrap();
        std::fs::write(root.join("a.js"), "").unwrap();
        std::fs::write(root.join(".hidden.lua"), "").unwrap();
        std::fs::write(root.join("notes.txt"), "").unwrap();
        std::fs::create_dir(root.join("menu")).unwrap();
        std::fs::write(root.join("menu/main.lua"), "").unwrap();
        std::fs::create_dir(root.join("empty")).unwrap();
        let found: Vec<_> = find(root)
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(found, ["a.js", "b.lua", "menu"]);
        assert!(find(&root.join("missing")).is_empty());
    }
}
