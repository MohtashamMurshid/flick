#!/usr/bin/env python3
"""Author a small Blu-ray folder, and a UDF image of it, for Flick's tests.

No free tool authors HDMV menus, so this writes the BDMV files from the
specification, as libbluray 1.5's parsers read them:

- ``index.bdmv``: First Play jumps to the Top Menu. Titles 1 and 2 are
  HDMV movie objects.
- ``MovieObject.bdmv``: the Top Menu plays the menu playlist. Title 1
  plays playlist 1 from chapter 1, or from chapter 2 when GPR 0 is 2.
  Title 2 plays the Extras playlist. Both return to the Top Menu.
- ``PLAYLIST``: the menu (a one-second clip that holds as an infinite
  still), title 1 (four seconds, two chapters as entry marks), and Extras.
- ``CLIPINF``: clip, sequence, program, and EP-map information. The EP map
  lists every IDR picture, so libbluray can start a chapter on its own
  keyframe.
- ``STREAM``: 192-byte BDAV packets. FFmpeg encodes H.264 and two AC-3
  streams as an MPEG-TS: English on PID 0x1100 at the clip's tone, and
  Japanese on 0x1101 an octave higher. This script adds the PAT and PMT
  before every keyframe, the 4-byte TP_extra_header, and an Interactive
  Graphics stream on PID 0x1400. The menu's always-on page has three
  buttons, "Play", "Chapter 2", and "Extras", whose commands jump to title
  1, set GPR 0 to 2 and jump to title 1, and jump to title 2. Below them,
  "Audio 2" selects the second audio stream and stays on the menu, and
  "Subtitles" turns the English subtitles on and plays title 1 (HDMV
  SetStream commands). Title 1 carries a pop-up page with "Top Menu" and
  "Extras". The titles carry a Presentation Graphics subtitle stream on PID
  0x1200, "Disc subtitles" on a cyan box, with a display set after every
  keyframe so a chapter shows it too. Playing the disc in English leaves
  the English subtitles off, as libbluray does when the audio is in the
  same language.
- Text subtitles (TextST) on the Extras title, which lasts four seconds:
  English and French streams after the PG stream (stream numbers 2 and 3),
  each a sub-path clip (``00003`` and ``00004``) on PID 0x1800 with a
  dialog style and three dialogs, the second in two lines whose second is
  yellow and bold. ``BDMV/AUXDATA/00000.otf`` is the font they name.
  libbluray chooses the French stream, and shows it, for a player whose
  subtitle language is French.

With ``--bdj``, First Play and the Top Menu are a BD-J object instead:
``BDMV/BDJO/00000.bdjo`` starts ``FlickMenu`` from ``BDMV/JAR/00000.jar``
(``scripts/bluray-bdj-xlet/FlickMenu.java``, compiled against libbluray's
Java classes, given with ``--bdj-classes``, by ``javac`` from JAVA_HOME or
the PATH). It plays the menu playlist and draws Play and Extras buttons;
Return or a click plays playlist 1 or 2, and the menu returns when it ends.
Titles 1 and 2 stay HDMV movie objects, so the main title plays without
Java. The menu clip has no HDMV menu graphics.

Requires FFmpeg with libx264, the AC-3 encoder, and drawtext; set FFMPEG to
choose the binary. On macOS, ``hdiutil`` also writes ``flick-test-bluray.iso``
(``flick-test-bluray-bdj.iso`` with ``--bdj``).
"""

import argparse
import os
import shutil
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

FFMPEG = os.environ.get("FFMPEG", "ffmpeg")
WIDTH, HEIGHT, FPS = 1920, 1080, 24
FRAME = 90000 // FPS  # 90 kHz ticks per frame
VIDEO_PID, IG_PID, PG_PID, PMT_PID = 0x1011, 0x1400, 0x1200, 0x0100
TEXT_PID = 0x1800
# Primary audio streams: PID, language, and tone relative to the clip's.
AUDIO = [(0x1100, b"eng", 1), (0x1101, b"jpn", 2)]
RECORDING_RATE = 6_000_000  # bytes per second, for arrival time stamps
UNIT = 32  # source packets per 6144-byte aligned unit

# Button colors (sRGB) and the transparency of each state's panel fill.
WHITE, GREY = (255, 255, 255), (150, 160, 175)
YELLOW, GREEN = (255, 202, 24), (51, 239, 155)
PANEL = (16, 24, 40)
# The subtitle's box, and where it is on the 1920 x 1080 picture.
CYAN = (0, 200, 220)
SUBTITLE = dict(x=560, y=960, w=800, h=100)
# Text subtitle streams on the Extras title: clip, language, and dialogs
# (start and end in seconds of the clip, and lines; a tuple is a yellow,
# bold line).
TEXT_STREAMS = [
    ("00003", b"eng", [(0.2, 1.4, ["Text subtitles"]), (1.6, 2.8, ["Line one", ("Line two",)]), (3.0, 3.8, ["Last line"])]),
    ("00004", b"fra", [(0.2, 1.4, ["Sous-titres texte"]), (1.6, 2.8, ["Ligne un", ("Ligne deux",)]), (3.0, 3.8, ["Dernière ligne"])]),
]


class Bits:
    """MSB-first bit writer for the BDMV structures."""

    def __init__(self):
        self.bytes = bytearray()
        self.used = 0

    def put(self, value, width):
        for bit in range(width - 1, -1, -1):
            if self.used == 0:
                self.bytes.append(0)
            if (value >> bit) & 1:
                self.bytes[-1] |= 0x80 >> self.used
            self.used = (self.used + 1) % 8
        return self

    def raw(self, data):
        assert self.used == 0, "unaligned byte write"
        self.bytes += data
        return self

    def done(self):
        assert self.used == 0, "unaligned structure"
        return bytes(self.bytes)


def length32(body):
    return struct.pack(">I", len(body)) + body


def length16(body):
    return struct.pack(">H", len(body)) + body


def length8(body):
    return bytes([len(body)]) + body


# HDMV navigation commands: 4 bytes of opcode, then the destination and
# source operands (mobj_parse_cmd in libbluray).
def command(op_count, group, sub_group, *, imm1=0, imm2=0, branch=0, compare=0, set_option=0, dst=0, src=0):
    return (
        bytes(
            [
                op_count << 5 | group << 3 | sub_group,
                imm1 << 7 | imm2 << 6 | branch,
                compare,
                set_option,
            ]
        )
        + struct.pack(">II", dst, src)
    )


def play_pl(playlist):
    return command(1, 0, 2, imm1=1, branch=0, dst=playlist)


def play_pl_mark(playlist, mark):
    return command(2, 0, 2, imm1=1, imm2=1, branch=2, dst=playlist, src=mark)


def jump_title(title):
    return command(1, 0, 1, imm1=1, branch=1, dst=title)


def goto(pc):
    return command(1, 0, 0, imm1=1, branch=1, dst=pc)


def equal(register, value):
    return command(2, 1, 0, imm2=1, compare=2, dst=register, src=value)


def move(register, value):
    return command(2, 2, 0, imm2=1, set_option=1, dst=register, src=value)


def set_stream(audio=None, subtitles=None):
    """SetStream (hdmv_vm.c, _set_stream): the primary audio stream, and the
    PG stream with its display flag, which every SetStream writes."""
    dst = 0
    if audio:
        dst |= 0x80000000 | audio << 16
    if subtitles:
        dst |= 0x8000 | 0x4000 | subtitles
    return command(2, 2, 1, imm1=1, imm2=1, set_option=1, dst=dst, src=0)


# ---------------------------------------------------------------- index.bdmv


def index_bdmv(titles, bdj=False):
    def hdmv(kind, playback, object_id):
        return struct.pack(">IHHI", kind, playback << 14, object_id, 0)

    def bdj_object(name):
        # BD-J, interactive (index_parse.c, _parse_bdj_obj).
        return struct.pack(">IH", 2 << 30, 3 << 14) + name.encode() + b"\0"

    app_info = length32(bytes([0, 6 << 4 | 2]) + bytes(32))  # 1080p, 24 Hz
    if bdj:
        body = bdj_object("00000") * 2  # First Play, Top Menu
    else:
        body = hdmv(1 << 30, 0, 0) + hdmv(1 << 30, 1, 1)
    body += struct.pack(">H", len(titles))
    for object_id in titles:
        body += hdmv(1 << 30, 0, object_id)  # HDMV, access permitted, movie
    start = 40 + len(app_info)
    header = b"INDX0200" + struct.pack(">II", start, 0)
    return header.ljust(40, b"\0") + app_info + length32(body)


def movie_objects(objects):
    body = struct.pack(">IH", 0, len(objects))
    for commands in objects:
        body += struct.pack(">HH", 0, len(commands)) + b"".join(commands)
    return (b"MOBJ0200" + struct.pack(">I", 0)).ljust(40, b"\0") + length32(body)


# --------------------------------------------------------------- playlists


def stream_entry(pid):
    return length8(bytes([1]) + struct.pack(">H", pid) + bytes(6))


def sub_path_entry(sub_path, pid):
    """A stream in a sub-path's clip: stream type 2, sub-path, sub-clip."""
    return length8(bytes([2, sub_path, 0]) + struct.pack(">H", pid) + bytes(4))


def stn_table(ig, pg, texts=()):
    """Video, audio, PG and TextST, then IG, as mpls_parse.c reads them."""
    subtitles = int(pg) + len(texts)
    body = struct.pack(">H8B", 0, 1, len(AUDIO), subtitles, int(ig), 0, 0, 0, 0) + bytes(4)
    body += stream_entry(VIDEO_PID) + length8(bytes([0x1B, 6 << 4 | 2, 0, 0]))
    for pid, language, _ in AUDIO:
        body += stream_entry(pid) + length8(bytes([0x81, 3 << 4 | 1]) + language)
    if pg:
        body += stream_entry(PG_PID) + length8(bytes([0x90]) + b"eng")
    for index, (_, language, _) in enumerate(texts):
        # TextST, UTF-8.
        body += sub_path_entry(index, TEXT_PID) + length8(bytes([0x92, 1]) + language)
    if ig:
        body += stream_entry(IG_PID) + length8(bytes([0x91]) + b"eng")
    return length16(body)


def sub_path(clip, in_time, out_time):
    """A text subtitle sub-path (type 4) with one sub play item, in step
    with play item 0 from its start (mpls_parse.c, _parse_subpath)."""
    item = clip.encode() + b"M2TS" + struct.pack(">I", 1 << 1)  # connection 1
    item += bytes([0]) + struct.pack(">IIHI", in_time, out_time, 0, in_time)
    return length32(bytes([0, 4, 0, 0, 0, 1]) + length16(item))


def playlist(clip, in_time, out_time, marks, still, ig, pg, texts=()):
    """in_time, out_time, and marks are 45 kHz clip times."""
    app_info = length32(bytes([0, 1, 0, 0]) + bytes(8) + bytes(2))  # sequential
    item = clip.encode() + b"M2TS" + struct.pack(">HBII", 1, 0, in_time, out_time)
    item += bytes(8) + bytes([0, still]) + struct.pack(">H", 0) + stn_table(ig, pg, texts)
    sub_paths = b"".join(sub_path(name, in_time, out_time) for name, _, _ in texts)
    items = length32(struct.pack(">HHH", 0, 1, len(texts)) + length16(item) + sub_paths)
    mark_body = struct.pack(">H", len(marks))
    for time in marks:
        mark_body += struct.pack(">BBHIHI", 0, 1, 0, time, 0xFFFF, 0)
    list_pos = 40 + len(app_info)
    mark_pos = list_pos + len(items)
    header = b"MPLS0200" + struct.pack(">III", list_pos, mark_pos, 0)
    return header.ljust(40, b"\0") + app_info + items + length32(mark_body)


# --------------------------------------------------------------- clip info


def coding_info(data):
    return length8((data + bytes(12)).ljust(21, b"\0"))


def clip_info(packets, in_time, out_time, entry_points, ig, pg):
    clip = struct.pack(">HBBIII", 0, 1, 1, 0, RECORDING_RATE, packets) + bytes(128)
    clip += length16(b"\x80HDMV".ljust(30, b"\0"))
    clip = length32(clip)
    sequence = length32(
        bytes([0, 1]) + struct.pack(">IBB", 0, 1, 0) + struct.pack(">HIII", VIDEO_PID, 0, in_time, out_time)
    )
    streams = struct.pack(">H", VIDEO_PID) + coding_info(bytes([0x1B, 6 << 4 | 2, 3 << 4, 0, 0]))
    for pid, language, _ in AUDIO:
        streams += struct.pack(">H", pid) + coding_info(bytes([0x81, 3 << 4 | 1]) + language)
    count = 1 + len(AUDIO)
    if pg:
        streams += struct.pack(">H", PG_PID) + coding_info(bytes([0x90]) + b"eng\0")
        count += 1
    if ig:
        streams += struct.pack(">H", IG_PID) + coding_info(bytes([0x91]) + b"eng\0")
        count += 1
    program = length32(bytes([0, 1]) + struct.pack(">IHBB", 0, PMT_PID, count, 0) + streams)

    coarse, fine = b"", b""
    for index, (pts, spn) in enumerate(entry_points):
        coarse += Bits().put(index, 18).put((pts >> 19) & 0x3FFF, 14).put(spn, 32).done()
        fine += Bits().put(0, 1).put(1, 3).put((pts >> 9) & 0x7FF, 11).put(spn & 0x1FFFF, 17).done()
    ep_stream = struct.pack(">I", 4 + len(coarse)) + coarse + fine
    entries = len(entry_points)
    ep_map = bytes([0, 1]) + struct.pack(">H", VIDEO_PID)
    ep_map += Bits().put(0, 10).put(1, 4).put(entries, 16).put(entries, 18).done()
    ep_map += struct.pack(">I", 14) + ep_stream
    cpi = length32(struct.pack(">H", 1) + ep_map)
    clip_mark = struct.pack(">I", 0)

    sequence_at = 40 + len(clip)
    program_at = sequence_at + len(sequence)
    cpi_at = program_at + len(program)
    mark_at = cpi_at + len(cpi)
    header = b"HDMV0200" + struct.pack(">IIIII", sequence_at, program_at, cpi_at, mark_at, 0)
    return header.ljust(40, b"\0") + clip + sequence + program + cpi + clip_mark


def text_clip_info(packets, in_time, out_time, language, fonts):
    """Clip information for a TextST clip: application type 6, with the
    font files it names in BDMV/AUXDATA (clpi_parse.c)."""
    clip = struct.pack(">HBBIII", 0, 1, 6, 0, RECORDING_RATE, packets) + bytes(128)
    clip += length16(b"\x80HDMV".ljust(30, b"\0"))
    clip += bytes([0, len(fonts)]) + b"".join(name.encode() + b"\0" for name in fonts)
    clip = length32(clip)
    sequence = length32(
        bytes([0, 1]) + struct.pack(">IBB", 0, 1, 0) + struct.pack(">HIII", TEXT_PID, 0, in_time, out_time)
    )
    stream = struct.pack(">H", TEXT_PID) + coding_info(bytes([0x92, 1]) + language)
    program = length32(bytes([0, 1]) + struct.pack(">IHBB", 0, PMT_PID, 1, 0) + stream)
    cpi = struct.pack(">I", 0)  # no EP map
    clip_mark = struct.pack(">I", 0)
    sequence_at = 40 + len(clip)
    program_at = sequence_at + len(sequence)
    cpi_at = program_at + len(program)
    mark_at = cpi_at + len(cpi)
    header = b"HDMV0200" + struct.pack(">IIIII", sequence_at, program_at, cpi_at, mark_at, 0)
    return header.ljust(40, b"\0") + clip + sequence + program + cpi + clip_mark


# ---------------------------------------------------- interactive graphics


def ycrcb(rgb, alpha):
    """Limited-range BT.709, as HD graphics use."""
    r, g, b = (c / 255 for c in rgb)
    y = 0.2126 * r + 0.7152 * g + 0.0722 * b
    cb = (b - y) / 1.8556
    cr = (r - y) / 1.5748
    return (round(16 + 219 * y), round(128 + 224 * cr), round(128 + 224 * cb), alpha)


def rle(pixels, width):
    """PGS/IG run-length coding (pg_decode.c, _decode_rle)."""
    out = bytearray()
    for row in range(len(pixels) // width):
        line = pixels[row * width : (row + 1) * width]
        x = 0
        while x < width:
            color = line[x]
            run = 1
            while x + run < width and line[x + run] == color and run < 16383:
                run += 1
            if color == 0:
                out += bytes([0, run]) if run < 64 else bytes([0, 0x40 | run >> 8, run & 0xFF])
            elif run < 3:
                out += bytes([color]) * run
            elif run < 64:
                out += bytes([0, 0x80 | run, color])
            else:
                out += bytes([0, 0xC0 | run >> 8, run & 0xFF, color])
            x += run
        out += b"\0\0"  # end of line
    return bytes(out)


class Palette:
    """Entry 0 is transparent. Each state gets text, outline, and fill."""

    LEVELS = 4

    def __init__(self):
        self.entries = []
        self.states = {}
        for state, (text, outline) in {
            "normal": (WHITE, GREY),
            "selected": (YELLOW, YELLOW),
            "activated": (GREEN, GREEN),
        }.items():
            first = len(self.entries) + 1
            for level in range(1, self.LEVELS + 1):
                self.entries.append(ycrcb(text, 255 * level // self.LEVELS))
            self.entries.append(ycrcb(outline, 255))
            self.entries.append(ycrcb(PANEL, 176))
            self.states[state] = first

    def segment(self):
        body = bytes([0, 0])  # palette 0, version 0
        for index, (y, cr, cb, t) in enumerate(self.entries, start=1):
            body += bytes([index, y, cr, cb, t])
        return segment(0x14, body)


def segment(kind, body):
    return bytes([kind]) + struct.pack(">H", len(body)) + body


def button_object(mask, width, height, palette, state, object_id):
    first = palette.states[state]
    outline, fill = first + Palette.LEVELS, first + Palette.LEVELS + 1
    border = 6 if state == "normal" else 10
    pixels = bytearray(width * height)
    for y in range(height):
        for x in range(width):
            alpha = mask[y * width + x]
            edge = x < border or y < border or x >= width - border or y >= height - border
            if edge:
                pixels[y * width + x] = outline
            elif alpha >= 32:
                level = min(Palette.LEVELS, 1 + alpha * Palette.LEVELS // 256)
                pixels[y * width + x] = first + level - 1
            else:
                pixels[y * width + x] = fill
    data = struct.pack(">HH", width, height) + rle(bytes(pixels), width)
    body = struct.pack(">HB", object_id, 0) + bytes([0xC0]) + data_length(data) + data
    assert len(body) < 65000, "object needs fragmenting"
    return segment(0x15, body)


def data_length(data):
    return struct.pack(">I", len(data))[1:]


def interactive_composition(buttons, popup, size):
    """One page; each button in its own overlap group (ig_decode.c)."""
    width, height = size
    page = struct.pack(">BB", 0, 0) + bytes(8)  # page 0, version 0, UO mask
    page += bytes([0, 0]) + bytes([0, 0])  # no in or out effects
    page += struct.pack(">BHHBB", 0, buttons[0]["id"], 0xFFFF, 0, len(buttons))
    for button in buttons:
        commands = button["commands"]
        page += struct.pack(">HB", button["id"], 1)
        page += struct.pack(">HHB", button["id"], button["number"], 0)
        page += struct.pack(">HH", button["x"], button["y"])
        page += struct.pack(">HHHH", *button["neighbors"])
        objects = button["objects"]
        page += struct.pack(">HHB", objects[0], objects[0], 0)
        page += struct.pack(">BHHB", 0xFF, objects[1], objects[1], 0)
        page += struct.pack(">BHH", 0xFF, objects[2], objects[2])
        page += struct.pack(">H", len(commands)) + b"".join(commands)
    composition = bytes([(0 << 7) | (int(popup) << 6)])
    composition += bytes(10)  # composition and selection time-outs (5 bytes each)
    composition += bytes(3) + bytes([1]) + page  # no user time-out, 1 page
    body = struct.pack(">HHB", width, height, 2 << 4)  # 24 Hz
    body += struct.pack(">HB", 0, 2 << 6)  # composition 0, epoch start
    body += bytes([0xC0])  # first and last in sequence
    body += data_length(composition) + composition
    return segment(0x18, body)


def render_label(text, width, height, work):
    """An 8-bit coverage mask of the label, drawn by FFmpeg."""
    output = work / "label.gray"
    escaped = text.replace("'", "")
    run(
        [
            FFMPEG, "-nostdin", "-loglevel", "error", "-y",
            "-f", "lavfi", "-i", f"color=c=black:s={width}x{height}:d=1",
            "-vf", f"drawtext=fontfile=font.ttf:text='{escaped}':fontsize={height * 2 // 5}:"
            "fontcolor=white:x=(w-text_w)/2:y=(h-text_h)/2",
            "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "gray", str(output),
        ],
        work,
    )
    mask = output.read_bytes()
    assert len(mask) == width * height
    return mask


def graphics(buttons, popup, work):
    palette = Palette()
    segments = [None, palette.segment()]
    object_id = 0
    for button in buttons:
        mask = render_label(button["label"], button["w"], button["h"], work)
        ids = []
        for state in ("normal", "selected", "activated"):
            segments.append(button_object(mask, button["w"], button["h"], palette, state, object_id))
            ids.append(object_id)
            object_id += 1
        button["objects"] = ids
    segments[0] = interactive_composition(buttons, popup, (WIDTH, HEIGHT))
    segments.append(segment(0x80, b""))
    return segments


# ------------------------------------------------- presentation graphics


def subtitle_segments(work):
    """A PG display set's palette and object: white text on a cyan box.
    Returns a function of the composition number giving the display set,
    in disc order: PCS, WDS, PDS, ODS, END (pg_decode.c, FFmpeg's
    pgssubdec)."""
    width, height = SUBTITLE["w"], SUBTITLE["h"]
    mask = render_label("Disc subtitles", width, height, work)
    levels = 4
    # Entry 1 is the box; 2 to 5 blend the text's edges into it.
    colors = [CYAN] + [
        tuple(round(c + (255 - c) * level / levels) for c in CYAN) for level in range(1, levels + 1)
    ]
    palette = bytes([0, 0])
    for index, color in enumerate(colors, start=1):
        palette += bytes([index, *ycrcb(color, 255)])
    pixels = bytes(
        1 if alpha < 32 else 1 + min(levels, 1 + alpha * levels // 256) for alpha in mask
    )
    data = struct.pack(">HH", width, height) + rle(pixels, width)
    ods = struct.pack(">HB", 0, 0) + bytes([0xC0]) + data_length(data) + data
    assert len(ods) < 65000, "object needs fragmenting"
    x, y = SUBTITLE["x"], SUBTITLE["y"]
    window = bytes([1]) + struct.pack(">BHHHH", 0, x, y, width, height)

    def display_set(composition):
        # An epoch start each time, so a display set stands on its own.
        pcs = struct.pack(">HHB", WIDTH, HEIGHT, 0x10) + struct.pack(">HB", composition, 0x80)
        pcs += bytes([0, 0, 1]) + struct.pack(">HBBHH", 0, 0, 0, x, y)
        return [
            segment(0x16, pcs),
            segment(0x17, window),
            segment(0x14, palette),
            segment(0x15, ods),
            segment(0x80, b""),
        ]

    return display_set


# ----------------------------------------------------------- text subtitles


def text_segments(dialogs, first):
    """A dialog style segment and a dialog presentation segment per dialog
    (textst_decode.c). One region in the lower third, above the clip's
    clock and the PG subtitles: centered, bottom-aligned white text with a
    black outline, 60 pixels, two lines of 72. Times are 90 kHz, from the
    clip's first video PTS."""
    region = struct.pack(">BHHHHBB", 0, 160, 640, 1600, 220, 0, 0)  # transparent
    region += struct.pack(">HHHH", 40, 20, 1520, 180)
    region += bytes([1, 2, 3, 72, 0, 4, 60, 1, 2, 2])  # flow, align, font, outline
    palette = [(1, (255, 255, 255)), (2, (0, 0, 0)), (3, (255, 220, 0))]
    entries = b"".join(bytes([index, *ycrcb(color, 255)]) for index, color in palette)
    style = bytes([0, 0, 1, 0]) + region + length16(entries) + struct.pack(">H", len(dialogs))
    segments = [segment(0x81, style)]

    def pts(seconds):
        value = first + round(seconds * 90000)
        return bytes([value >> 32 & 1]) + struct.pack(">I", value & 0xFFFFFFFF)

    def inline(kind, data):
        return bytes([0x1B, kind, len(data)]) + data

    for start, end, lines in dialogs:
        data = b""
        for number, line in enumerate(lines):
            if number:
                data += inline(0x0A, b"")
            if isinstance(line, tuple):
                # Yellow, bold with the outline, then the region's style.
                data += inline(5, bytes([3])) + inline(3, bytes([1 | 4, 2, 2]))
                data += inline(1, line[0].encode()) + inline(0x0B, b"")
            else:
                data += inline(1, line.encode())
        body = pts(start) + pts(end) + bytes([0, 1, 0, 0]) + length16(data)
        segments.append(segment(0x82, body))
    return segments


def text_m2ts(segments):
    """A TextST clip: PAT, PMT, and one private stream 2 PES per segment on
    PID 0x1800, as BDAV source packets in whole aligned units."""
    out = [pat(0)]
    info = bytes([0x05, 4]) + b"HDMV"
    body = struct.pack(">HBBB", 1, 0xC1, 0, 0) + struct.pack(">HH", 0xFFFF, 0xF000 | len(info)) + info
    body += bytes([0x92]) + struct.pack(">HH", 0xE000 | TEXT_PID, 0xF000)
    section = bytes([2]) + struct.pack(">H", 0xB000 | len(body) + 4) + body
    out.append(section_packet(PMT_PID, section, 0))
    counter = 0
    for payload in segments:
        pes = b"\0\0\1\xbf" + struct.pack(">H", len(payload)) + payload
        first = True
        while pes:
            chunk, pes = pes[:184], pes[184:]
            flags = 0x4000 if first else 0
            if len(chunk) < 184:
                stuffing = 184 - len(chunk) - 1
                adaptation = bytes([stuffing]) + (bytes([0]) + b"\xff" * (stuffing - 1) if stuffing else b"")
                packet = struct.pack(">BHB", 0x47, flags | TEXT_PID, 0x30 | counter & 15) + adaptation + chunk
            else:
                packet = struct.pack(">BHB", 0x47, flags | TEXT_PID, 0x10 | counter & 15) + chunk
            out.append(packet)
            counter += 1
            first = False
    while len(out) % UNIT:
        out.append(struct.pack(">BHB", 0x47, 0x1FFF, 0x10) + b"\xff" * 184)
    ticks = 27_000_000 * 192 // RECORDING_RATE
    stream = b"".join(struct.pack(">I", (index * ticks) & 0x3FFFFFFF) + packet for index, packet in enumerate(out))
    return stream, len(out)


# ------------------------------------------------------------------- BD-J


def bdjo(jar, initial_class):
    """A BD-J object that autostarts one Xlet from BDMV/JAR/<jar>.jar, with
    every playlist accessible (bdjo_parse.c)."""

    def app_string(text):
        data = text.encode()
        return bytes([len(data)]) + data + (b"\0" if len(data) % 2 == 0 else b"")

    terminal = length32(b"*****" + bytes([1 << 4, 0, 0, 0, 0]))  # 1920 x 1080
    cache = length32(bytes([1, 0]) + bytes([1]) + jar.encode() + b"*.*" + bytes(3))
    playlists = length32(struct.pack(">I", 1 << 20))  # access to all
    name = b"eng" + bytes([len(b"Flick menu")]) + b"Flick menu"
    names = struct.pack(">H", len(name)) + name + (b"\0" if len(name) % 2 else b"")
    app = bytes([1, 1 << 4]) + struct.pack(">IH", 0x00000001, 0x4000)  # autostart
    app += bytes(10)  # descriptor tag and length
    app += struct.pack(">H", 1 << 12) + struct.pack(">HBBBB", 1, 1, 0, 0, 0)  # profile 1.0.0
    app += bytes([0x10, 1 << 6 | 3 << 4])  # priority, title bound, visible
    app += names
    app += app_string("") + struct.pack(">H", 0)  # icon locator and flags
    app += app_string(jar) + app_string("") + app_string(initial_class)
    app += bytes([0, 0])  # no parameters
    apps = length32(bytes([1, 0]) + app)
    keys = struct.pack(">I", 0)
    files = struct.pack(">H", 0)
    body = terminal + cache + playlists + apps + keys + files
    return (b"BDJO0200").ljust(48, b"\0") + body


def build_xlet(classes, work):
    """Compile FlickMenu.java against libbluray's Java classes into a jar."""
    java_home = os.environ.get("JAVA_HOME")
    tool = lambda name: str(Path(java_home) / "bin" / name) if java_home else name  # noqa: E731
    source = Path(__file__).resolve().parent / "bluray-bdj-xlet" / "FlickMenu.java"
    build = work / "xlet"
    build.mkdir()
    run([tool("javac"), "--release", "8", "-nowarn", "-cp", str(classes), "-d", str(build), str(source)], work)
    jar = work / "00000.jar"
    run([tool("jar"), "cf", str(jar), "-C", str(build), "."], work)
    return jar


# ------------------------------------------------------------- transport


def crc32_mpeg(data):
    crc = 0xFFFFFFFF
    for byte in data:
        crc ^= byte << 24
        for _ in range(8):
            crc = (crc << 1) ^ 0x04C11DB7 if crc & 0x80000000 else crc << 1
            crc &= 0xFFFFFFFF
    return crc


def section_packet(pid, section, counter):
    payload = b"\0" + section + struct.pack(">I", crc32_mpeg(section))
    header = struct.pack(">BHB", 0x47, 0x4000 | pid, 0x10 | counter & 15)
    return (header + payload).ljust(188, b"\xff")


def pat(counter):
    body = struct.pack(">HBBB", 1, 0xC1, 0, 0) + struct.pack(">HH", 1, 0xE000 | PMT_PID)
    section = bytes([0]) + struct.pack(">H", 0xB000 | len(body) + 4) + body
    return section_packet(0, section, counter)


def pmt(counter, ig, pg):
    info = bytes([0x05, 4]) + b"HDMV"
    streams = bytes([0x1B]) + struct.pack(">HH", 0xE000 | VIDEO_PID, 0xF000)
    for pid, _, _ in AUDIO:
        streams += bytes([0x81]) + struct.pack(">HH", 0xE000 | pid, 0xF000)
    if pg:
        streams += bytes([0x90]) + struct.pack(">HH", 0xE000 | PG_PID, 0xF000)
    if ig:
        streams += bytes([0x91]) + struct.pack(">HH", 0xE000 | IG_PID, 0xF000)
    body = struct.pack(">HBBB", 1, 0xC1, 0, 0) + struct.pack(">HH", 0xE000 | VIDEO_PID, 0xF000 | len(info))
    body += info + streams
    section = bytes([2]) + struct.pack(">H", 0xB000 | len(body) + 4) + body
    return section_packet(PMT_PID, section, counter)


def pts_bytes(marker, pts):
    return bytes(
        [
            marker << 4 | (pts >> 29) & 0x0E | 1,
            (pts >> 22) & 0xFF,
            (pts >> 14) & 0xFE | 1,
            (pts >> 7) & 0xFF,
            (pts << 1) & 0xFE | 1,
        ]
    )


def pes_packets(pid, payload, pts, counter):
    """One graphics segment per private stream 1 PES, as on discs."""
    header = bytes([0x81, 0x80, 5]) + pts_bytes(2, pts)
    pes = b"\0\0\1\xbd" + struct.pack(">H", len(header) + len(payload)) + header + payload
    packets = []
    first = True
    while pes:
        chunk, pes = pes[:184], pes[184:]
        flags = 0x4000 if first else 0
        if len(chunk) < 184:
            stuffing = 184 - len(chunk) - 1
            adaptation = bytes([stuffing]) + (bytes([0]) + b"\xff" * (stuffing - 1) if stuffing else b"")
            packet = struct.pack(">BHB", 0x47, flags | pid, 0x30 | counter & 15) + adaptation + chunk
        else:
            packet = struct.pack(">BHB", 0x47, flags | pid, 0x10 | counter & 15) + chunk
        assert len(packet) == 188
        packets.append(packet)
        counter += 1
        first = False
    return packets, counter


def parse_pts(data):
    return (
        (data[0] & 0x0E) << 29 | data[1] << 22 | (data[2] & 0xFE) << 14 | data[3] << 7 | data[4] >> 1
    )


def read_ts(path):
    data = path.read_bytes()
    assert len(data) % 188 == 0 and data[0] == 0x47, "FFmpeg did not write a 188-byte TS"
    packets = []
    for at in range(0, len(data), 188):
        packet = data[at : at + 188]
        pid = (packet[1] & 0x1F) << 8 | packet[2]
        start = bool(packet[1] & 0x40)
        payload_at = 4
        random_access = False
        if packet[3] & 0x20:
            length = packet[4]
            if length and packet[5] & 0x40:
                random_access = True
            payload_at = 5 + length
        pts = None
        if start and packet[3] & 0x10:
            pes = packet[payload_at:]
            if pes[:3] == b"\0\0\1" and pes[7] & 0x80:
                pts = parse_pts(pes[9:14])
        packets.append((pid, start, random_access, pts, packet))
    return packets


def m2ts(packets, segments, ig_pts, subtitles=None):
    """Return BDAV source packets, entry points, and the video PTS range.

    ``subtitles``, a function of a composition number, gives a PG display
    set to show from each keyframe. It follows the keyframe's first packet,
    so a seek to the entry point still starts with the PAT and PMT."""
    out = []
    counters = {0: 0, PMT_PID: 0, IG_PID: 0, PG_PID: 0}
    entry_points = []
    ig = bool(segments)
    pg = subtitles is not None

    def tables():
        out.append(pat(counters[0]))
        out.append(pmt(counters[PMT_PID], ig, pg))
        counters[0] += 1
        counters[PMT_PID] += 1

    # The menu graphics lead the clip. libbluray rewinds a seek over the PAT
    # and PMT just before an entry point, so each keyframe follows its own.
    for body in segments:
        new, counters[IG_PID] = pes_packets(IG_PID, body, ig_pts, counters[IG_PID])
        out += new
    tables()
    for pid, start, random_access, pts, packet in packets:
        if pid in (0, 0x11, PMT_PID, 0x1000):
            continue
        keyframe = pid == VIDEO_PID and start and random_access
        if keyframe:
            if out[-1][1:3] != pmt(0, ig, pg)[1:3]:
                tables()
            entry_points.append((pts, len(out)))
        out.append(packet)
        if keyframe and pg:
            for body in subtitles(len(entry_points)):
                new, counters[PG_PID] = pes_packets(PG_PID, body, pts, counters[PG_PID])
                out += new
    while len(out) % UNIT:
        out.append(struct.pack(">BHB", 0x47, 0x1FFF, 0x10) + b"\xff" * 184)
    ticks = 27_000_000 * 192 // RECORDING_RATE
    stream = b"".join(struct.pack(">I", (index * ticks) & 0x3FFFFFFF) + packet for index, packet in enumerate(out))
    return stream, len(out), entry_points


# ---------------------------------------------------------------- authoring


def run(args, cwd):
    subprocess.run(args, cwd=cwd, check=True)


def encode(name, seconds, drawtext, color, tone, work):
    output = work / f"{name}.ts"
    audio_inputs, maps, ids = [], ["-map", "0:v"], ["-streamid", f"0:{VIDEO_PID}"]
    for index, (pid, _, factor) in enumerate(AUDIO, start=1):
        audio_inputs += [
            "-f", "lavfi", "-i", f"sine=frequency={tone * factor}:sample_rate=48000:duration={seconds}",
        ]
        maps += ["-map", f"{index}:a"]
        ids += ["-streamid", f"{index}:{pid}"]
    run(
        [
            FFMPEG, "-nostdin", "-loglevel", "error", "-y",
            "-f", "lavfi", "-i", f"color=c={color}:s={WIDTH}x{HEIGHT}:r={FPS}:d={seconds}",
            *audio_inputs,
            *maps,
            "-vf", drawtext,
            "-c:v", "libx264", "-preset", "veryfast", "-crf", "30", "-pix_fmt", "yuv420p",
            "-profile:v", "high", "-level", "4.1",
            "-x264-params", f"keyint={FPS}:min-keyint={FPS}:scenecut=0:bframes=0",
            "-c:a", "ac3", "-b:a", "128k", "-ac", "2", "-af", "volume=0.05",
            "-f", "mpegts", "-mpegts_pmt_start_pid", str(PMT_PID),
            *ids,
            str(output),
        ],
        work,
    )
    return read_ts(output)


def text(label, size, x, y, color="white", enable=None):
    escaped = label.replace(":", r"\:")
    filter_ = f"drawtext=fontfile=font.ttf:text='{escaped}':fontsize={size}:fontcolor={color}:x={x}:y={y}"
    return filter_ + (f":enable='{enable}'" if enable else "")


def author(output, font, bdj_classes=None):
    disc = output / "disc"
    work = Path(tempfile.mkdtemp(prefix=".bluray-work.", dir=output))
    try:
        shutil.copy(font, work / "font.ttf")
        jar = build_xlet(bdj_classes, work) if bdj_classes else None
        clock = text("%{pts:hms}", 44, "(w-text_w)/2", 900, "0xD0D8E0")
        clips = {
            "00000": dict(
                seconds=1,
                color="0x132942",
                tone=330,
                drawtext=",".join(
                    [
                        text("Flick Blu-ray", 110, "(w-text_w)/2", 220 if not jar else 80),
                        text(
                            "BD-J menu test disc" if jar else "HDMV menu test disc",
                            44, "(w-text_w)/2", 380 if not jar else 920, "0xB8C4D0",
                        ),
                    ]
                ),
            ),
            "00001": dict(
                seconds=4,
                color="0x3B1F4A",
                tone=440,
                drawtext=",".join(
                    [
                        text("Title 1 - Chapter 1", 96, "(w-text_w)/2", 420, enable="lt(t,2)"),
                        text("Title 1 - Chapter 2", 96, "(w-text_w)/2", 420, enable="gte(t,2)"),
                        clock,
                    ]
                ),
            ),
            "00002": dict(
                seconds=4,
                color="0x1F4A33",
                tone=550,
                drawtext=",".join([text("Title 2 - Extras", 96, "(w-text_w)/2", 420), clock]),
            ),
        }
        # Neighbors: upper, lower, left, right.
        menu_buttons = [
            dict(id=0, number=1, label="Play", x=200, y=620, w=440, h=150, neighbors=(0, 3, 2, 1),
                 commands=[move(0, 1), jump_title(1)]),
            dict(id=1, number=2, label="Chapter 2", x=740, y=620, w=440, h=150, neighbors=(1, 4, 0, 2),
                 commands=[move(0, 2), jump_title(1)]),
            dict(id=2, number=3, label="Extras", x=1280, y=620, w=440, h=150, neighbors=(2, 4, 1, 0),
                 commands=[jump_title(2)]),
            dict(id=3, number=4, label="Audio 2", x=200, y=830, w=440, h=120, neighbors=(0, 3, 4, 4),
                 commands=[set_stream(audio=2)]),
            dict(id=4, number=5, label="Subtitles", x=740, y=830, w=440, h=120, neighbors=(1, 4, 3, 3),
                 commands=[set_stream(subtitles=1), move(0, 1), jump_title(1)]),
        ]
        popup_buttons = [
            dict(id=0, number=1, label="Top Menu", x=120, y=860, w=360, h=110, neighbors=(0, 0, 1, 1),
                 commands=[jump_title(0)]),
            dict(id=1, number=2, label="Extras", x=520, y=860, w=360, h=110, neighbors=(1, 1, 0, 0),
                 commands=[jump_title(2)]),
        ]
        bdmv = disc / "BDMV"
        for folder in ("PLAYLIST", "CLIPINF", "STREAM", "AUXDATA", "BDJO", "JAR", "META", "BACKUP"):
            (bdmv / folder).mkdir(parents=True, exist_ok=True)
        (disc / "CERTIFICATE" / "BACKUP").mkdir(parents=True, exist_ok=True)
        subtitles = subtitle_segments(work)
        for name, clip in clips.items():
            packets = encode(name, clip["seconds"], clip["drawtext"], clip["color"], clip["tone"], work)
            video = sorted(pts for pid, _, _, pts, _ in packets if pid == VIDEO_PID and pts is not None)
            first, last = video[0], video[-1] + FRAME
            buttons = {"00000": (menu_buttons, False), "00001": (popup_buttons, True)}.get(name)
            if jar:
                buttons = None  # BD-J draws its own menu
            segments = graphics(*buttons, work) if buttons else []
            pg = name != "00000"  # the titles have subtitles; the menu has none
            stream, count, entry_points = m2ts(packets, segments, first, subtitles if pg else None)
            assert entry_points[0][0] == first, "the clip must start with an IDR picture"
            (bdmv / "STREAM" / f"{name}.m2ts").write_bytes(stream)
            (bdmv / "CLIPINF" / f"{name}.clpi").write_bytes(
                clip_info(count, first // 2, last // 2, entry_points, bool(segments), pg)
            )
            marks = [first // 2] + ([(first + 2 * 90000) // 2] if name == "00001" else [])
            still = 2 if name == "00000" else 0  # the menu holds as an infinite still
            texts = TEXT_STREAMS if name == "00002" else ()
            for text_clip, language, dialogs in texts:
                text_stream, text_count = text_m2ts(text_segments(dialogs, first))
                (bdmv / "STREAM" / f"{text_clip}.m2ts").write_bytes(text_stream)
                (bdmv / "CLIPINF" / f"{text_clip}.clpi").write_bytes(
                    text_clip_info(text_count, first // 2, last // 2, language, ["00000"])
                )
            (bdmv / "PLAYLIST" / f"{name}.mpls").write_bytes(
                playlist(name, first // 2, last // 2, marks, still, bool(segments), pg, texts)
            )
        shutil.copy(font, bdmv / "AUXDATA" / "00000.otf")
        (bdmv / "index.bdmv").write_bytes(index_bdmv([2, 3], bdj=bool(jar)))
        if jar:
            shutil.copy(jar, bdmv / "JAR" / "00000.jar")
            (bdmv / "BDJO" / "00000.bdjo").write_bytes(bdjo("00000", "FlickMenu"))
        (bdmv / "MovieObject.bdmv").write_bytes(
            movie_objects(
                [
                    [jump_title(0)],  # First Play: the Top Menu
                    [play_pl(0), goto(0)],  # Top Menu
                    [equal(0, 2), goto(4), play_pl(1), goto(5), play_pl_mark(1, 1), jump_title(0)],
                    [play_pl(2), jump_title(0)],  # Extras
                ]
            )
        )
        for name in ("index.bdmv", "MovieObject.bdmv"):
            shutil.copy(bdmv / name, bdmv / "BACKUP" / name)
        for folder in ("PLAYLIST", "CLIPINF") + (("BDJO",) if jar else ()):
            shutil.copytree(bdmv / folder, bdmv / "BACKUP" / folder)
    finally:
        shutil.rmtree(work)
    return disc


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("output", type=Path, help="directory for disc/ and flick-test-bluray.iso")
    parser.add_argument("--no-iso", action="store_true", help="write only the BDMV folder")
    parser.add_argument(
        "--bdj",
        dest="bdj_classes",
        type=Path,
        metavar="LIBBLURAY_J2SE_JAR",
        help="make First Play and the Top Menu a BD-J menu, compiled against this libbluray jar",
    )
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    output = args.output.resolve()
    iso = output / ("flick-test-bluray-bdj.iso" if args.bdj_classes else "flick-test-bluray.iso")
    if (output / "disc").exists() or iso.exists():
        sys.exit("Choose an output directory without disc or flick-test-bluray.iso")
    font = os.environ.get("FLICK_BD_FONT") or next(
        (
            candidate
            for candidate in (
                "/System/Library/Fonts/Supplemental/Arial.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            )
            if Path(candidate).is_file()
        ),
        None,
    )
    if not font:
        sys.exit("Set FLICK_BD_FONT to a TrueType font")
    disc = author(output, font, args.bdj_classes and args.bdj_classes.resolve())
    print(disc)
    if not args.no_iso and shutil.which("hdiutil"):
        run(
            ["hdiutil", "makehybrid", "-quiet", "-udf", "-udf-volume-name", "FLICK_BLURAY", "-o", str(iso), str(disc)],
            output,
        )
        print(iso)


if __name__ == "__main__":
    main()
