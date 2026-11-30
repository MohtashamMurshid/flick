# GPUI 0.2.2, patched for Flick

This is the published `gpui` 0.2.2 crate from crates.io, without its examples, tests, docs, and lock file, used through `[patch.crates-io]` in the workspace's `Cargo.toml`. It is licensed under the Apache License 2.0 (`LICENSE-APACHE`).

Changes for Flick:

1. `src/text_system/line_wrapper.rs`: `LineWrapper::is_word_char` also counts the letters and digits of every script that puts spaces between words, and combining marks and joiners. The published crate counts only ASCII, Latin, and Cyrillic, so it wrapped lines in the middle of Greek, Vietnamese, Arabic, Hebrew, Armenian, Georgian, Ethiopic, and Indic words, and split vowel signs and viramas from their letters. CJK, kana, Hangul, Thai, Lao, Khmer, and Myanmar text may still break between characters, as before, but not before a combining mark. `test_is_word_char` covers both.
2. `src/text_system/line_layout.rs`: a paragraph with Hebrew or Arabic-script letters wraps in reading order (`wrap_in_reading_order`). The published crate shaped the whole paragraph as one line, which is in visual order, then broke it from left to right, so a wrapped Arabic paragraph showed its end on the first line and its start on the last. Now it breaks between words in reading order, shapes each line on its own, and lays the lines end to end with a wrap boundary at each line's first glyph, which is what painting expects. `has_right_to_left` takes the whole Arabic block, so Kashmiri's own letters and vowel signs count too; `detects_right_to_left_scripts` checks them.
3. `src/gpui.rs`: `#![allow(warnings, clippy::all, clippy::pedantic)]`, since a path dependency is linted with Flick's `-D warnings`.
4. `src/text_system/line.rs` includes the alignment area when batching centered and right-aligned text layers, so menus drawn above subtitles also cover their right edge.
5. `src/platform/linux/x11/window.rs`: `X11Window` implements `HasWindowHandle` and `HasDisplayHandle` from its XCB window, screen, and visual. The published crate had `unimplemented!()` there, so anything asking an X11 window for its handle (Flick's AccessKit bridge) panicked.

To update GPUI, replace this folder with the new release's crate (drop `examples`, `tests`, `docs`, `Cargo.lock`, `Cargo.toml.orig`, and the `[[example]]` and `[[test]]` tables in `Cargo.toml`), and apply the changes again where upstream hasn't made them.
