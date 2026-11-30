#!/usr/bin/env python3
"""Runs Orca on a packaged Flick and checks what it says.

Run inside a fresh X server and session bus, as check-linux-accessibility.py
is:
    xvfb-run -a -s '-screen 0 1280x900x24' dbus-run-session -- \\
        python3 check-linux-screen-reader.py /usr/bin/flick VIDEO OUT_DIR

Orca runs with no speech server, so nothing is spoken aloud. Its debug log
records each utterance as "SPEECH OUTPUT: '...'" (Orca 46 to 50 alike), and
this script reads them the moment Orca says them. Flick starts on a
throwaway profile whose library holds
VIDEO, titled "Screen reader test". The script then uses Flick through the
keyboard (xdotool), as a blind user would, and listens after each key:

1. It focuses Flick's window, and Orca must name it.
2. It tabs until Orca has said the Home and Settings sidebar items as page
   tabs and some button by name and role.
3. It moves back to Settings and presses Return: Orca must announce the page.
4. It goes back to Home the same way, tabs to the video, and presses Return:
   Orca must say "Playing Screen reader test".
5. It presses Space: Orca must say "Paused". It tabs to the play button,
   which Orca must read as "Play (Space)", a button, and presses Space on it:
   Orca must say "Playing".

OUT_DIR gets speech.txt (every utterance in order), transcript.txt (each key
and what followed it), Orca's debug log and output, Flick's logs, and a
screenshot at the end. A failure prints the transcript, the end of Orca's log, and
Flick's AT-SPI tree.
"""

import json
import os
from pathlib import Path
import re
import runpy
import shutil
import signal
import subprocess
import sys
import tempfile
import time

TITLE = "Screen reader test"
# More than the library or the player has controls, so a missing item fails
# after a full cycle rather than never.
MAX_TABS = 60


class Failure(Exception):
    pass


def run_orca(debug_log):
    """Runs Orca in this process with its debug log written line by line.

    `orca --debug-file` opens the log block-buffered, so the last utterance
    could sit unwritten until more is logged. Opening it here, line-buffered,
    before Orca starts (and not passing --debug-file) writes each line as
    Orca logs it.
    """
    from orca import debug

    debug.debugLevel = debug.LEVEL_INFO
    debug.debugFile = open(debug_log, "w", encoding="utf-8", buffering=1)
    sys.argv = ["orca"]
    runpy.run_path(shutil.which("orca") or "/usr/bin/orca", run_name="__main__")


SPOKEN = re.compile(r"^\S+ - SPEECH OUTPUT: '(.*)'(?: (?:None|\{.*\}|\[.*\]))?$")


def utterance(line):
    """The text of one "HH:MM:SS.ffffff - SPEECH OUTPUT: 'text' voice" line
    of Orca's debug log, or None."""
    match = SPOKEN.match(line.rstrip("\n"))
    return match.group(1).strip() if match else None


class Speech:
    """Follows Orca's utterances as they are logged."""

    def __init__(self, path):
        self.path = path
        self.offset = 0
        self.heard = []

    def poll(self):
        try:
            with open(self.path, "rb") as log:
                log.seek(self.offset)
                data = log.read()
        except FileNotFoundError:
            return []
        # Keep a partly written last line for the next poll.
        end = data.rfind(b"\n") + 1
        self.offset += end
        lines = data[:end].decode("utf-8", errors="replace").splitlines()
        new = [said for said in map(utterance, lines) if said]
        self.heard.extend(new)
        return new

    def listen(self, quiet=0.8, first=3.0):
        """What Orca says next: waits up to `first` seconds for speech, then
        until it has been quiet for `quiet` seconds."""
        said = []
        start = last = time.monotonic()
        while True:
            new = self.poll()
            now = time.monotonic()
            if new:
                said.extend(new)
                last = now
            if said and now - last >= quiet:
                return said
            if not said and now - start >= first:
                return said
            if now - start >= 15:
                return said
            time.sleep(0.1)

    def wait_for(self, test, timeout):
        """Waits until an utterance passes `test`, returning it."""
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            for said in self.poll():
                if test(said):
                    return said
            time.sleep(0.1)
        return None


class Session:
    def __init__(self, out, speech, flick):
        self.out = out
        self.speech = speech
        self.flick = flick
        self.transcript = []

    def note(self, line):
        print(line, flush=True)
        self.transcript.append(line)

    def press(self, key, quiet=0.8, first=3.0):
        if self.flick.poll() is not None:
            raise Failure(f"Flick exited with status {self.flick.returncode}")
        subprocess.run(["xdotool", "key", "--clearmodifiers", key], check=True, timeout=10)
        said = self.speech.listen(quiet=quiet, first=first)
        self.note(f"[{key}] " + (" | ".join(said) if said else "(nothing)"))
        return said

    def tab_until(self, test, what, back=False):
        """Presses Tab (or Shift+Tab) until Orca says something that passes
        `test`, returning it. Orca reads a newly focused item in parts, such
        as "Settings page tab." then "9 of 9.", so any part may match."""
        for _ in range(MAX_TABS):
            said = self.press("shift+Tab" if back else "Tab")
            for part in candidates(said):
                if test(part):
                    return part
        raise Failure(f"Orca never read {what} after {MAX_TABS} presses of {'Shift+' if back else ''}Tab")

    def expect(self, said, test, what, timeout=10):
        """Fails unless Orca said, or now says within `timeout` seconds,
        something that passes `test`. Flick announces on its next tick,
        after the video loads for "Playing"."""
        if any(test(s) for s in said):
            return
        late = []
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            new = self.speech.poll()
            late.extend(new)
            if any(test(s) for s in new):
                break
            time.sleep(0.1)
        if late:
            self.note("  then: " + " | ".join(late))
        if not any(test(s) for s in late):
            raise Failure(f"Orca didn't say {what}")


def candidates(said):
    """Each utterance after a key, and all of them together: Orca 50 speaks
    a focused item's name and role apart ("Home", then "page tab."), after
    echoing the key ("tab")."""
    return ([" ".join(said)] if len(said) > 1 else []) + list(said)


def is_tab(name):
    pattern = re.compile(rf"(?:^|\W){re.escape(name)}\W+(?:page )?tab\b")
    return lambda said: pattern.search(said) is not None


def is_button(said):
    return re.search(r"\bbutton\b", said) is not None


def exactly(text):
    return lambda said: said.rstrip(".") == text


def drive(session):
    speech = session.speech
    wid = subprocess.run(
        ["xdotool", "search", "--sync", "--onlyvisible", "--name", "^Flick$"],
        check=True, capture_output=True, text=True, timeout=60,
    ).stdout.split()[0]
    subprocess.run(["xdotool", "windowfocus", "--sync", wid], check=True, timeout=20)
    window = speech.wait_for(lambda s: s.startswith("Flick"), 20)
    session.note(f"[focus window {wid}] {window or '(nothing)'}")
    if window is None:
        raise Failure("Orca didn't name Flick's window when it was focused")

    # 1. The sidebar and toolbar: Home and Settings as page tabs, and a button.
    heard = {"Home": None, "Settings": None, "button": None}
    for _ in range(MAX_TABS):
        for said in candidates(session.press("Tab")):
            for name in ("Home", "Settings"):
                if heard[name] is None and is_tab(name)(said):
                    heard[name] = said
            if heard["button"] is None and is_button(said):
                heard["button"] = said
        if all(heard.values()):
            break
    missing = [name for name, said in heard.items() if said is None]
    if missing:
        raise Failure("Tabbing through Flick, Orca never read " + ", ".join(
            "a button by name and role" if name == "button" else f"{name} as a page tab" for name in missing))
    session.note(f"Heard: Home as {heard['Home']!r}, Settings as {heard['Settings']!r}, "
                 f"a button as {heard['button']!r}")

    # 2. Settings, by Return on its sidebar item.
    session.tab_until(is_tab("Settings"), "the Settings page tab", back=True)
    said = session.press("Return", quiet=1.0, first=4.0)
    session.expect(said, exactly("Settings"), "the page change to Settings")

    # 3. Home, then the video.
    session.tab_until(is_tab("Home"), "the Home page tab", back=True)
    said = session.press("Return", quiet=1.0, first=4.0)
    session.expect(said, exactly("Home"), "the page change to Home")
    session.tab_until(lambda s: s.startswith(TITLE), f"the video {TITLE!r}")
    said = session.press("Return", quiet=1.5, first=8.0)
    session.expect(said, lambda s: f"Playing {TITLE}" in s, f"'Playing {TITLE}'", timeout=30)

    # 4. Pause with Space, then the play button.
    said = session.press("space", quiet=1.0, first=4.0)
    session.expect(said, exactly("Paused"), "'Paused'")
    button = session.tab_until(
        lambda s: "Play (Space)" in s or "Pause (Space)" in s, "the play button")
    if not ("Play (Space)" in button and is_button(button)):
        raise Failure(f"Orca read the paused player's play button as {button!r}, not 'Play (Space)' as a button")
    said = session.press("space", quiet=1.0, first=4.0)
    session.expect(said, exactly("Playing"), "'Playing' after Space on the play button")


def print_tree():
    """Prints Flick's AT-SPI tree, for a failure."""
    try:
        import pyatspi
    except ImportError:
        print("(pyatspi is missing; no tree)")
        return

    def walk(node, depth):
        try:
            states = node.getState()
            focused = " (focused)" if states.contains(pyatspi.STATE_FOCUSED) else ""
            print(f"{'  ' * depth}{node.getRoleName()} {node.name}{focused}")
            for child in node:
                if child is not None:
                    walk(child, depth + 1)
        except Exception as error:
            print(f"{'  ' * depth}(gone: {error})")

    for app in pyatspi.Registry.getDesktop(0):
        for window in app or []:
            if window is not None and window.name == "Flick":
                print("Flick's AT-SPI tree:")
                walk(window, 0)
                return
    print("(no Flick window on the AT-SPI bus)")


def stop(process, name):
    if process is None or process.poll() is not None:
        return
    process.send_signal(signal.SIGTERM)
    try:
        process.wait(timeout=10)
    except subprocess.TimeoutExpired:
        print(f"{name} didn't stop; killing it", flush=True)
        process.kill()
        process.wait()


def main(executable, video, out):
    out = Path(out)
    out.mkdir(parents=True, exist_ok=True)
    orca_log = out / "orca-debug.log"
    work = Path(tempfile.mkdtemp(prefix="flick-orca-"))
    # Turn AT-SPI on before Flick starts, as check-linux-accessibility.py does.
    subprocess.run(
        ["gdbus", "call", "--session", "--dest", "org.a11y.Bus",
         "--object-path", "/org/a11y/bus", "--method", "org.freedesktop.DBus.Properties.Set",
         "org.a11y.Status", "IsEnabled", "<true>"],
        check=True, timeout=10,
    )
    for folder in ("config", "data"):
        (work / folder).mkdir()
    orca_env = {
        **os.environ,
        # No speech server: an address nothing listens on, and a spawn
        # command that fails, so speech-dispatcher never starts.
        "SPEECHD_ADDRESS": f"unix_socket:{work / 'no-speech-dispatcher'}",
        "SPEECHD_CMD": "/bin/false",
        # Orca's default settings, as a new user has them, kept in memory.
        "GSETTINGS_BACKEND": "memory",
        "XDG_CONFIG_HOME": str(work / "config"),
        "XDG_DATA_HOME": str(work / "data"),
    }
    orca = flick = None
    session = None
    status = 1
    try:
        orca = subprocess.Popen(
            [sys.executable, os.path.abspath(__file__), "--run-orca", str(orca_log)],
            env=orca_env, stdout=open(out / "orca-stdout.log", "w"), stderr=subprocess.STDOUT,
        )
        speech = Speech(orca_log)
        if speech.wait_for(lambda s: "Screen reader on" in s, 60) is None:
            raise Failure("Orca didn't start (it never said 'Screen reader on')")
        print("Orca is running.", flush=True)

        settings = work / "settings.json"
        # Skip first-run setup and the seeding question so the library
        # shows, with the test video in it.
        settings.write_text(json.dumps({
            "remote": {"setup_done": True},
            "transfers": {"seed_completed": True},
            "appearance": {"language": "en"},
            "library": [{"path": str(Path(video).resolve()), "title": TITLE}],
        }), encoding="utf-8")
        flick_env = {
            **os.environ,
            "FLICK_SETTINGS_PATH": str(settings),
            "FLICK_DATA_DIR": str(work / "flick"),
            "FLICK_DOWNLOAD_DIR": str(work / "downloads"),
            "FLICK_LOCAL_TRANSFERS": "1",
            "FLICK_AUDIO": "null",
            "RUST_LOG": "flick=info,flick::a11y=debug,flick::a11y_accesskit=debug,flick::ui=debug",
        }
        flick = subprocess.Popen([executable], env=flick_env,
                                 stdout=open(out / "flick-stderr.log", "w"), stderr=subprocess.STDOUT)
        session = Session(out, speech, flick)
        drive(session)
        print("Orca read Flick's sidebar, toolbar, page changes, video, and playback state.", flush=True)
        status = 0
    except (Failure, subprocess.SubprocessError) as error:
        print(f"::error::{error}", flush=True)
        print_tree()
    finally:
        subprocess.run(["import", "-window", "root", str(out / "screen.png")], check=False, timeout=20)
        stop(flick, "Flick")
        stop(orca, "Orca")
        if session is not None:
            (out / "transcript.txt").write_text("\n".join(session.transcript) + "\n", encoding="utf-8")
        speech = Speech(orca_log)
        speech.poll()
        (out / "speech.txt").write_text("\n".join(speech.heard) + "\n", encoding="utf-8")
        print("--- Everything Orca said", flush=True)
        print("\n".join(speech.heard), flush=True)
        if status and orca_log.exists():
            print("--- end of Orca's debug log", flush=True)
            print("\n".join(orca_log.read_text(errors="replace").splitlines()[-150:]), flush=True)
        logs = work / "flick" / "logs"
        for log in sorted(logs.glob("*")) if logs.is_dir() else []:
            shutil.copy(log, out / f"flick-{log.name}")
            if status:
                print(f"--- end of Flick's {log.name}", flush=True)
                print("\n".join(log.read_text(errors="replace").splitlines()[-120:]), flush=True)
        shutil.rmtree(work, ignore_errors=True)
    return status


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--run-orca":
        run_orca(sys.argv[2])
    elif len(sys.argv) == 4:
        sys.exit(main(*sys.argv[1:]))
    else:
        print(__doc__)
        sys.exit(2)
