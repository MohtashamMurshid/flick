#!/usr/bin/env python3
"""Reads a packaged Flick's AT-SPI tree from outside the process.

Run inside a fresh X server and session bus, for example:
    xvfb-run -a dbus-run-session -- python3 check-linux-accessibility.py /usr/bin/flick

Flick starts on a throwaway profile showing its library. The script prints
the window's tree, fails unless it exposes search (the "Search library" field,
or the "Search" toggle that opens it in a narrower toolbar) and the "Home" and
"Settings" sidebar items, then clicks Settings through AT-SPI's Action interface
and waits for its Appearance section, proving actions reach Flick.
"""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

import pyatspi

REQUIRED = ("Home", "Settings")
# The toolbar shows the search field, or a toggle for it when it is narrow.
SEARCH = ("Search library", "Search")
TIMEOUT = 30


def walk(node, depth=0):
    yield node, depth
    for child in node:
        if child is not None:
            yield from walk(child, depth + 1)


def flick_window():
    # The session bus is private to this run, so Flick is its only app.
    for app in pyatspi.Registry.getDesktop(0):
        for window in app or []:
            if window is not None and window.name == "Flick":
                return window
    return None


def snapshot(window):
    return [(depth, node.getRoleName(), node.name, node) for node, depth in walk(window)]


def wait_for(process, names, what, timeout=TIMEOUT):
    """Polls the tree until it has every name, returning the last snapshot."""
    deadline = time.monotonic() + timeout
    tree = []
    while time.monotonic() < deadline:
        if process.poll() is not None:
            raise RuntimeError(f"Flick exited with status {process.returncode}")
        try:
            window = flick_window()
            if window is not None:
                tree = snapshot(window)
                if set(names) <= {name for _, _, name, _ in tree}:
                    return tree
        except Exception:
            # A frame can replace accessible objects while they are queried.
            pass
        time.sleep(0.25)
    print_tree(tree)
    found = {name for _, _, name, _ in tree}
    missing = ", ".join(name for name in names if name not in found)
    raise RuntimeError(f"Flick's AT-SPI tree is missing {missing} ({what})")


def print_tree(tree):
    for depth, role, name, _ in tree:
        print(f"{'  ' * depth}{role} {name}", flush=True)


def capture(name):
    """Saves the X screen to FLICK_ATSPI_OUT, when set, to show what Flick drew."""
    folder = os.environ.get("FLICK_ATSPI_OUT")
    if not folder:
        return
    Path(folder).mkdir(parents=True, exist_ok=True)
    subprocess.run(["import", "-window", "root", str(Path(folder, name))], check=False, timeout=20)


def check(process):
    tree = wait_for(process, REQUIRED, "the library window")
    print("AT-SPI tree of the Flick window:", flush=True)
    print_tree(tree)
    if not any(name in SEARCH for _, _, name, _ in tree):
        raise RuntimeError("Flick's AT-SPI tree has no search field or search toggle")

    # The sidebar item is a page tab; prefer it over any other "Settings".
    candidates = sorted(
        (node for _, role, name, node in tree if name == "Settings"),
        key=lambda node: node.getRoleName() != "page tab",
    )
    for settings in candidates:
        try:
            action = settings.queryAction()
        except NotImplementedError:
            continue
        names = [action.getName(i) for i in range(action.nActions)]
        print(f"Settings ({settings.getRoleName()}) actions: {names}", flush=True)
        if "click" in names:
            capture("1-before-click.png")
            action.doAction(names.index("click"))
            break
    else:
        raise RuntimeError("No Settings item offers a click action")
    try:
        try:
            wait_for(process, ("Appearance",), "Settings after the click action", timeout=10)
        except RuntimeError:
            # Diagnosis: does any input let the window draw again? If moving
            # the pointer brings Settings, frames stopped, not the action.
            capture("2-after-click.png")
            moved = subprocess.run(["xdotool", "mousemove", "20", "20"], check=False).returncode == 0
            print(f"No Settings after 10 s; moved the pointer: {moved}", flush=True)
            wait_for(process, ("Appearance",), "Settings after the click action and a pointer move", timeout=10)
            raise RuntimeError("Settings appeared only after the pointer moved: Flick stopped drawing")
    finally:
        capture("3-end.png")
    print("AT-SPI opened Settings.", flush=True)


def main(executable):
    # Turn AT-SPI on before Flick starts, as a screen reader would. AccessKit
    # reads this flag from the session bus.
    subprocess.run(
        ["gdbus", "call", "--session", "--dest", "org.a11y.Bus",
         "--object-path", "/org/a11y/bus", "--method", "org.freedesktop.DBus.Properties.Set",
         "org.a11y.Status", "IsEnabled", "<true>"],
        check=True,
        timeout=10,
    )
    with tempfile.TemporaryDirectory(prefix="flick-atspi-") as profile:
        settings = Path(profile, "settings.json")
        # Skip first-run setup and the seeding question so the library shows.
        settings.write_text(json.dumps({
            "remote": {"setup_done": True},
            "transfers": {"seed_completed": True},
            "appearance": {"language": "en"},
        }), encoding="utf-8")
        env = {
            **os.environ,
            "FLICK_SETTINGS_PATH": str(settings),
            "FLICK_DATA_DIR": str(Path(profile, "data")),
            "FLICK_DOWNLOAD_DIR": str(Path(profile, "downloads")),
            "FLICK_LOCAL_TRANSFERS": "1",
            "FLICK_AUDIO": "null",
            # Logs each action AT-SPI sends and what Flick did with it.
            "RUST_LOG": "flick=info,flick::a11y_accesskit=trace,flick::ui=debug,gpui::platform=debug",
        }
        with subprocess.Popen([executable], env=env) as process:
            try:
                check(process)
            finally:
                if process.poll() is None:
                    process.terminate()
                    try:
                        process.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        process.kill()
                logs = Path(profile, "data", "logs")
                for log in sorted(logs.glob("*")) if logs.is_dir() else []:
                    print(f"--- {log.name}", flush=True)
                    print("\n".join(log.read_text(errors="replace").splitlines()[-200:]), flush=True)


if __name__ == "__main__":
    main(sys.argv[1])
