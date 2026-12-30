"""Scribe's Windows end-to-end test.

Drives a Scribe Dev build made with the `e2e-audio` feature the way a person
would: global hotkeys pressed with injected keystrokes, dictation into stand-in
app windows (target.ps1), the clipboard, and app switches. Hosted runners have
no microphone, so the app records a WAV file in place of one (see
crates/scribe-core/src/test_audio.rs); hotkeys, recording, Whisper and output all
run for real.

Every check reads real state: the target window's text, the clipboard,
status.json, the app's database and its log. Waits poll for a state, never a
fixed sleep.

Python standard library only. Usage:
    python run.py --exe "path\\Scribe Dev.exe" --fixtures DIR --out DIR
"""

from __future__ import annotations

import argparse
import base64
import ctypes
import json
import math
import os
import random
import re
import shutil
import socket
import sqlite3
import struct
import subprocess
import sys
import threading
import time
import traceback
import urllib.parse
import urllib.request
import wave
import winreg
import zlib
from ctypes import wintypes
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import folder_mismatch  # noqa: E402  (app/e2e/folder_mismatch.py, shared with the Linux and macOS smoke scripts)

IDENTIFIER = "com.natkins.scribe.dev"
DATA_DIR = Path(os.environ.get("APPDATA", "")) / IDENTIFIER
CACHE_DIR = Path(os.environ.get("LOCALAPPDATA", "")) / IDENTIFIER
DB_PATH = DATA_DIR / "scribe.sqlite3"
STATUS_PATH = CACHE_DIR / "status.json"
LOG_DIR = CACHE_DIR / "logs"
# With --native: the native Windows shell (native/, docs/NATIVE-PHASE3.md,
# Stage 6) in a data folder of its own, which holds data/, cache/ and logs/.
NATIVE: Path | None = None
CLIP_FINISHED_LOG = "E2E test audio: clip finished"
TEST_AUDIO_ON_LOG = "E2E test audio is on"

# Test-only hotkeys nothing else on a runner uses.
VK_CONTROL, VK_MENU = 0x11, 0x12
HOTKEYS = {
    "holdToTalk": ("Ctrl+Alt+F7", 0x76),
    "toggleDictation": ("Ctrl+Alt+F8", 0x77),
    "pasteLastTranscript": ("Ctrl+Alt+F9", 0x78),
    "discardDictation": ("Ctrl+Alt+F10", 0x79),
    "transformSelection": ("Ctrl+Alt+F11", 0x7A),
    "openDashboard": ("Ctrl+Alt+F12", 0x7B),
}
# The default hotkeys as stored in the settings, for the native shell, which
# has no hotkey commands to load them (the Tauri app's
# load_production_hotkey_defaults and reset_hotkeys_to_defaults): Windows'
# shipped defaults (HotkeySettings::default) and this build's own, Scribe
# Dev's (HotkeySettings::dev_defaults), from crates/scribe-core/src/settings.rs.
# .github/scripts/native-ci.test.mjs checks each value is still there.
SHIPPED_HOTKEYS = {
    "holdToTalk": "Ctrl+Win",
    "toggleDictation": "Backquote",
    "toggleDictationTrigger": "release",
    "pasteLastTranscript": "Ctrl+Alt+V",
    "pasteLastTranscriptTrigger": "press",
    "pasteLastAudio": "Ctrl+Alt+A",
    "pasteLastAudioTrigger": "press",
    "pasteLastNote": "Ctrl+Alt+Q",
    "pasteLastNoteTrigger": "press",
    "openDashboard": "Ctrl+Alt+F",
    "openDashboardTrigger": "press",
    "discardDictation": "Ctrl+Alt+X",
    "discardDictationTrigger": "press",
    "transformSelection": "Ctrl+Alt+R",
    "transformSelectionTrigger": "press",
}
DEV_HOTKEYS = {
    "holdToTalk": "Ctrl+Shift+Win",
    "toggleDictation": "Ctrl+Shift+Backquote",
    "toggleDictationTrigger": "release",
    "pasteLastTranscript": "Ctrl+Alt+Shift+V",
    "pasteLastTranscriptTrigger": "press",
    "pasteLastAudio": "Ctrl+Alt+Shift+A",
    "pasteLastAudioTrigger": "press",
    "pasteLastNote": "Ctrl+Alt+Shift+Q",
    "pasteLastNoteTrigger": "press",
    "openDashboard": "Ctrl+Alt+Shift+F",
    "openDashboardTrigger": "press",
    "discardDictation": "Ctrl+Alt+Shift+X",
    "discardDictationTrigger": "press",
    "transformSelection": "Ctrl+Alt+Shift+R",
    "transformSelectionTrigger": "press",
}

PARAKEET_ID = "parakeet-tdt-0.6b-v3"
JFK_WORDS = ["fellow", "americans", "ask", "country", "can", "do", "for", "you"]
CLIPS = {
    "hold": "Please schedule the meeting for next Tuesday afternoon.",
    "save_only": "Remember to water the garden this evening.",
    "copy_clipboard": "The library opens at nine in the morning.",
    "copy_and_paste": "Our team finished the quarterly report early.",
    "direct_insert": "Fresh coffee tastes better with warm milk.",
    "switch": "Send the invoice to the accounting department today.",
    "switch_after_stop": "Move the dentist appointment to Friday morning.",
    "pill_stop": "Pick up the dry cleaning before six tonight.",
    "scribe_window_stop": "Water the tomato plants on the back porch.",
    "discard": "This sentence should never be pasted anywhere at all.",
    "instruction": "Make this text uppercase, please.",
    "slow_app": "The busy spreadsheet finally opened after lunch.",
    "ignored_paste": "Nobody reads the clipboard in this window today.",
    "watched_clipboard": "The orange bicycle leaned against the old barn.",
    "held_clipboard": "My sister bought three yellow umbrellas yesterday.",
    "second_window": "The museum closes early on public holidays.",
    "owned_dialog": "Save the budget under a different name please.",
    # The default-style hotkey group.
    "dev_hold": "Bring a warm jacket because the evening gets cold.",
    "bare_toggle": "Please book a table for four people tonight.",
    "note_chord": "Buy fresh bread and green apples on the way home.",
    "paste_again_note": "Ask the neighbor about the broken garden fence.",
    "paste_again_text": "The kitchen window faces the quiet river valley.",
    "chord_hold": "The train leaves the station at half past seven.",
    "press_trigger": "Our garden needs more sunflowers next spring.",
    "rebind_key": "Call the plumber about the leaking kitchen sink.",
    # The rebind and taken-key scenario.
    "rebound_combo": "Please water the tomato plants before the weekend.",
}
# The keys that scenario moves the toggle to, and takes from Scribe on purpose.
REBOUND_TOGGLE = "Ctrl+Alt+Shift+F8"
TAKEN_PASTE = "Ctrl+Alt+Shift+F9"
RUNNER_HOTKEY_ID = 0xB0E5
# The hotkey service's own sentence for a key another program holds
# (crates/scribe-desktop/src/hotkeys.rs, HotkeyError::Taken), in the log.
TAKEN_LOG = "is already in use by another app."
# Log lines of the Windows toggle-key watcher and the note chord
# (crates/scribe-core/src/hotkeys.rs); the chord watcher logs nothing.
TOGGLE_WATCHER_PREFIX = "Toggle key watcher active"
# Logged when Scribe tells the user the microphone is off
# (crates/scribe-core/src/mic_check.rs), followed by "(<error code>)".
MIC_OFF_LOG = "Microphone off"
# Logged when a dictation's paste waits for `<clip>.paste-gate` to go
# (crates/scribe-core/src/test_audio.rs, PASTE_GATE_LOG).
PASTE_GATE_LOG = "E2E test audio: the paste waits for its gate"
MIC_OFF_TITLES = {
    "start": "Scribe didn't record",
    "silent": "Scribe can't hear your microphone",
    "lost": "Scribe lost your microphone",
}
# Logged when the start cue waits for a watched microphone's first sound
# (crates/scribe-core/src/audio.rs, START_CUE_HELD_LOG), and when Scribe has
# learned a microphone answers at once (mic_check::MicMemory).
START_CUE_HELD_LOG = "Start cue held until the microphone sends sound"
START_CUE_PLAYED_LOG = "The microphone sent sound: playing the start cue"
MIC_WATCHED_LOG = "is now watched for a mute switch"
# Logged when the test audio's microphone goes away (test_audio::UNPLUGGED_LOG).
UNPLUGGED_LOG = "E2E test audio: the microphone went away"
TOGGLE_WATCHER_LOG = TOGGLE_WATCHER_PREFIX + " (vk 0x{vk:X}, trigger {trigger})"
TOGGLE_PRESSED_LOG = "Toggle key pressed (trigger Press)"
TOGGLE_RELEASED_LOG = "Toggle key released (note chord fired: {fired})"
NOTE_CHORD_LOG = "Note chord (Q) pressed during toggle hold"
NOTE_CHORD_UNAVAILABLE_LOG = "Note chord unavailable"
# The title of the notification for a paste that did not happen
# (crates/scribe-core/src/output.rs).
NOT_PASTED_TITLE = "Scribe didn't paste"
# The chord watcher's arming delay (windows_chord::ARMING_DELAY): a
# modifier-only chord released sooner starts nothing.
CHORD_ARMING_DELAY = 0.150
# When the runner probes whether Scribe holds Q (wait_q_grabbed says why).
Q_PROBE_FIRST_DELAY = 0.05
Q_PROBE_INTERVAL = 0.1
# How long a held toggle key on Release is watched for a recording that
# must not start before the key comes up: a start takes well under this.
RELEASE_HOLD_OBSERVATION = 0.5
# How long the slow stand-in app is busy before it reads the clipboard on
# Ctrl+V (target.ps1 -PasteDelayMs); well past Scribe's old fixed 180 ms wait.
SLOW_APP_PASTE_DELAY_MS = 1000
TRANSFORM_SOURCE = "scribe turns this selection into capitals"
# A held key repeats like this at Windows' default settings.
KEY_REPEAT_DELAY = 0.5
KEY_REPEAT_INTERVAL = 0.033
# The formats that keep a clipboard item out of clipboard managers, Windows'
# clipboard history and the cloud clipboard.
PRIVATE_FORMATS = (
    "ExcludeClipboardContentFromMonitorProcessing",
    "CanIncludeInClipboardHistory",
    "CanUploadToCloudClipboard",
)

BUSY = {"Recording", "Stopping", "Transcribing", "Pasting"}
# Logged each time the pill starts or stops letting clicks through, as a
# full-screen app comes to the front or leaves (app/src-tauri/src/pill_window.rs).
PILL_MODE_LOG = ("The pill lets clicks through", "The pill takes clicks again")
# The stand-in game's background (target.ps1 -Game), as (R, G, B).
GAME_BACKGROUND = (16, 40, 24)

# --------------------------------------------------------------------------
# Win32
# --------------------------------------------------------------------------

user32 = ctypes.WinDLL("user32", use_last_error=True)
kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
kernel32.CreateToolhelp32Snapshot.restype = wintypes.HANDLE
kernel32.CreateToolhelp32Snapshot.argtypes = [wintypes.DWORD, wintypes.DWORD]
kernel32.Process32FirstW.argtypes = [wintypes.HANDLE, ctypes.c_void_p]
kernel32.Process32NextW.argtypes = [wintypes.HANDLE, ctypes.c_void_p]
kernel32.CloseHandle.argtypes = [wintypes.HANDLE]
gdi32 = ctypes.WinDLL("gdi32", use_last_error=True)

ULONG_PTR = ctypes.c_size_t


class KEYBDINPUT(ctypes.Structure):
    _fields_ = [
        ("wVk", wintypes.WORD),
        ("wScan", wintypes.WORD),
        ("dwFlags", wintypes.DWORD),
        ("time", wintypes.DWORD),
        ("dwExtraInfo", ULONG_PTR),
    ]


class MOUSEINPUT(ctypes.Structure):
    _fields_ = [
        ("dx", wintypes.LONG),
        ("dy", wintypes.LONG),
        ("mouseData", wintypes.DWORD),
        ("dwFlags", wintypes.DWORD),
        ("time", wintypes.DWORD),
        ("dwExtraInfo", ULONG_PTR),
    ]


class HARDWAREINPUT(ctypes.Structure):
    _fields_ = [
        ("uMsg", wintypes.DWORD),
        ("wParamL", wintypes.WORD),
        ("wParamH", wintypes.WORD),
    ]


class _INPUTUNION(ctypes.Union):
    _fields_ = [("mi", MOUSEINPUT), ("ki", KEYBDINPUT), ("hi", HARDWAREINPUT)]


class INPUT(ctypes.Structure):
    _fields_ = [("type", wintypes.DWORD), ("u", _INPUTUNION)]


class GUITHREADINFO(ctypes.Structure):
    _fields_ = [
        ("cbSize", wintypes.DWORD),
        ("flags", wintypes.DWORD),
        ("hwndActive", wintypes.HWND),
        ("hwndFocus", wintypes.HWND),
        ("hwndCapture", wintypes.HWND),
        ("hwndMenuOwner", wintypes.HWND),
        ("hwndMoveSize", wintypes.HWND),
        ("hwndCaret", wintypes.HWND),
        ("rcCaret", wintypes.RECT),
    ]


class BITMAPINFOHEADER(ctypes.Structure):
    _fields_ = [
        ("biSize", wintypes.DWORD),
        ("biWidth", wintypes.LONG),
        ("biHeight", wintypes.LONG),
        ("biPlanes", wintypes.WORD),
        ("biBitCount", wintypes.WORD),
        ("biCompression", wintypes.DWORD),
        ("biSizeImage", wintypes.DWORD),
        ("biXPelsPerMeter", wintypes.LONG),
        ("biYPelsPerMeter", wintypes.LONG),
        ("biClrUsed", wintypes.DWORD),
        ("biClrImportant", wintypes.DWORD),
    ]


INPUT_MOUSE, INPUT_KEYBOARD = 0, 1
KEYEVENTF_KEYUP, KEYEVENTF_UNICODE = 0x2, 0x4
MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP = 0x2, 0x4
WM_SETTEXT, WM_GETTEXT, WM_GETTEXTLENGTH, WM_CLOSE = 0x000C, 0x000D, 0x000E, 0x0010
EM_SETSEL = 0x00B1
SMTO_ABORTIFHUNG = 0x2
CF_UNICODETEXT = 13
GMEM_MOVEABLE = 0x2

WNDENUMPROC = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)

user32.SendInput.argtypes = [wintypes.UINT, ctypes.POINTER(INPUT), ctypes.c_int]
user32.SendInput.restype = wintypes.UINT
user32.GetForegroundWindow.restype = wintypes.HWND
user32.SetForegroundWindow.argtypes = [wintypes.HWND]
user32.GetWindowThreadProcessId.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.DWORD)]
user32.GetWindowThreadProcessId.restype = wintypes.DWORD
user32.GetGUIThreadInfo.argtypes = [wintypes.DWORD, ctypes.POINTER(GUITHREADINFO)]
user32.GetWindowRect.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.RECT)]
user32.SetCursorPos.argtypes = [ctypes.c_int, ctypes.c_int]
# Without these, -1 (topmost) is passed as 32 bits and the call fails.
user32.SetWindowPos.argtypes = [wintypes.HWND, wintypes.HWND, *[ctypes.c_int] * 4, wintypes.UINT]
user32.IsWindowVisible.argtypes = [wintypes.HWND]
user32.IsWindow.argtypes = [wintypes.HWND]
user32.EnumWindows.argtypes = [WNDENUMPROC, wintypes.LPARAM]
user32.GetWindowTextW.argtypes = [wintypes.HWND, wintypes.LPWSTR, ctypes.c_int]
user32.GetClassNameW.argtypes = [wintypes.HWND, wintypes.LPWSTR, ctypes.c_int]
user32.PostMessageW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM]
user32.SendMessageTimeoutW.argtypes = [
    wintypes.HWND,
    wintypes.UINT,
    wintypes.WPARAM,
    wintypes.LPARAM,
    wintypes.UINT,
    wintypes.UINT,
    ctypes.POINTER(ULONG_PTR),
]
user32.SendMessageTimeoutW.restype = wintypes.LPARAM
user32.OpenClipboard.argtypes = [wintypes.HWND]
user32.GetClipboardData.argtypes = [wintypes.UINT]
user32.GetClipboardData.restype = wintypes.HANDLE
user32.SetClipboardData.argtypes = [wintypes.UINT, wintypes.HANDLE]
user32.SetClipboardData.restype = wintypes.HANDLE
user32.GetClipboardSequenceNumber.restype = wintypes.DWORD
user32.RegisterClipboardFormatW.argtypes = [wintypes.LPCWSTR]
user32.RegisterClipboardFormatW.restype = wintypes.UINT
user32.IsClipboardFormatAvailable.argtypes = [wintypes.UINT]
user32.CreateWindowExW.argtypes = [
    wintypes.DWORD,
    wintypes.LPCWSTR,
    wintypes.LPCWSTR,
    wintypes.DWORD,
    ctypes.c_int,
    ctypes.c_int,
    ctypes.c_int,
    ctypes.c_int,
    wintypes.HWND,
    wintypes.HMENU,
    wintypes.HINSTANCE,
    wintypes.LPVOID,
]
user32.CreateWindowExW.restype = wintypes.HWND
user32.GetMessageW.argtypes = [ctypes.POINTER(wintypes.MSG), wintypes.HWND, wintypes.UINT, wintypes.UINT]
user32.TranslateMessage.argtypes = [ctypes.POINTER(wintypes.MSG)]
user32.DispatchMessageW.argtypes = [ctypes.POINTER(wintypes.MSG)]
user32.GetDC.argtypes = [wintypes.HWND]
user32.GetDC.restype = wintypes.HDC
user32.ReleaseDC.argtypes = [wintypes.HWND, wintypes.HDC]
user32.GetSystemMetrics.argtypes = [ctypes.c_int]
kernel32.GlobalAlloc.argtypes = [wintypes.UINT, ctypes.c_size_t]
kernel32.GlobalAlloc.restype = wintypes.HGLOBAL
kernel32.GlobalLock.argtypes = [wintypes.HGLOBAL]
kernel32.GlobalLock.restype = wintypes.LPVOID
kernel32.GlobalUnlock.argtypes = [wintypes.HGLOBAL]
gdi32.CreateCompatibleDC.argtypes = [wintypes.HDC]
gdi32.CreateCompatibleDC.restype = wintypes.HDC
gdi32.CreateCompatibleBitmap.argtypes = [wintypes.HDC, ctypes.c_int, ctypes.c_int]
gdi32.CreateCompatibleBitmap.restype = wintypes.HBITMAP
gdi32.SelectObject.argtypes = [wintypes.HDC, wintypes.HGDIOBJ]
gdi32.SelectObject.restype = wintypes.HGDIOBJ
gdi32.BitBlt.argtypes = [
    wintypes.HDC,
    ctypes.c_int,
    ctypes.c_int,
    ctypes.c_int,
    ctypes.c_int,
    wintypes.HDC,
    ctypes.c_int,
    ctypes.c_int,
    wintypes.DWORD,
]
gdi32.GetDIBits.argtypes = [
    wintypes.HDC,
    wintypes.HBITMAP,
    wintypes.UINT,
    wintypes.UINT,
    wintypes.LPVOID,
    ctypes.c_void_p,
    wintypes.UINT,
]
gdi32.DeleteObject.argtypes = [wintypes.HGDIOBJ]
gdi32.DeleteDC.argtypes = [wintypes.HDC]
user32.RegisterHotKey.argtypes = [wintypes.HWND, ctypes.c_int, wintypes.UINT, wintypes.UINT]
user32.UnregisterHotKey.argtypes = [wintypes.HWND, ctypes.c_int]
user32.MapVirtualKeyW.argtypes = [wintypes.UINT, wintypes.UINT]
user32.MapVirtualKeyW.restype = wintypes.UINT

user32.SetProcessDPIAware()


def send_inputs(inputs: list[INPUT]) -> None:
    array = (INPUT * len(inputs))(*inputs)
    sent = user32.SendInput(len(inputs), array, ctypes.sizeof(INPUT))
    if sent != len(inputs):
        raise OSError(f"SendInput sent {sent} of {len(inputs)} events: {ctypes.get_last_error()}")


def key(vk: int, up: bool) -> None:
    event = INPUT(type=INPUT_KEYBOARD)
    event.u.ki = KEYBDINPUT(wVk=vk, dwFlags=KEYEVENTF_KEYUP if up else 0)
    send_inputs([event])


def chord_down(action: str) -> None:
    for vk in (VK_CONTROL, VK_MENU, HOTKEYS[action][1]):
        key(vk, False)
        time.sleep(0.03)


def chord_up(action: str) -> None:
    for vk in (HOTKEYS[action][1], VK_MENU, VK_CONTROL):
        key(vk, True)
        time.sleep(0.03)


def press(action: str) -> None:
    """Presses and releases a Scribe hotkey, like a person tapping the chord."""
    chord_down(action)
    time.sleep(0.05)
    chord_up(action)


# Keys as a hardware keyboard sends them, for the default-style hotkeys. Scribe's
# Windows watchers poll GetAsyncKeyState (the chord watcher every 30 ms, the
# toggle-key watcher every 10 ms) and Scribe's hotkey service uses
# RegisterHotKey. SendInput with scan codes goes through the same raw input
# path as a keyboard: it updates the async key state, trips RegisterHotKey and
# low-level hooks, and the focused window types the character through its
# keyboard layout. Messages posted to a window would reach none of these.
KEYEVENTF_EXTENDEDKEY, KEYEVENTF_SCANCODE = 0x1, 0x8
MAPVK_VK_TO_VSC = 0
VK_LSHIFT, VK_LCONTROL, VK_LMENU, VK_LWIN = 0xA0, 0xA2, 0xA4, 0x5B
VK_Q, VK_OEM_3 = 0x51, 0xC0
# Keys whose scan code carries the E0 prefix.
EXTENDED_VKS = {0x5B, 0x5C, 0xA3, 0xA5, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x2D, 0x2E, 0x6F}
MODIFIER_NAMES = {
    "ctrl": VK_LCONTROL,
    "control": VK_LCONTROL,
    "shift": VK_LSHIFT,
    "alt": VK_LMENU,
    "option": VK_LMENU,
    "win": VK_LWIN,
    "windows": VK_LWIN,
    "super": VK_LWIN,
    "meta": VK_LWIN,
    "cmd": VK_LWIN,
    "command": VK_LWIN,
}
# RegisterHotKey's modifier flags for each modifier key.
MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN, MOD_NOREPEAT = 0x1, 0x2, 0x4, 0x8, 0x4000
HOTKEY_MOD_FLAGS = {VK_LCONTROL: MOD_CONTROL, VK_LSHIFT: MOD_SHIFT, VK_LMENU: MOD_ALT, VK_LWIN: MOD_WIN}
KEY_NAMES = {
    "backquote": VK_OEM_3,
    "`": VK_OEM_3,
    "~": VK_OEM_3,
    "tilde": VK_OEM_3,
    "space": 0x20,
    "minus": 0xBD,
    "equal": 0xBB,
    "bracketleft": 0xDB,
    "bracketright": 0xDD,
    "backslash": 0xDC,
    "semicolon": 0xBA,
    "quote": 0xDE,
    "comma": 0xBC,
    "period": 0xBE,
    "slash": 0xBF,
    **{chr(c).lower(): c for c in range(ord("A"), ord("Z") + 1)},
    **{f"key{chr(c).lower()}": c for c in range(ord("A"), ord("Z") + 1)},
    **{str(d): 0x30 + d for d in range(10)},
    **{f"digit{d}": 0x30 + d for d in range(10)},
    **{f"f{n}": 0x6F + n for n in range(1, 25)},
}


class Chord:
    """A hotkey as Scribe stores it ("Ctrl+Win", "Backquote", "Ctrl+Alt+F"),
    as the keys that press it."""

    def __init__(self, text: str) -> None:
        self.text = text
        self.modifiers: list[int] = []
        self.key: int | None = None
        for token in (part.strip().lower() for part in text.split("+")):
            if token in MODIFIER_NAMES:
                self.modifiers.append(MODIFIER_NAMES[token])
            elif token in KEY_NAMES and self.key is None:
                self.key = KEY_NAMES[token]
            else:
                raise CheckFailed(f"The runner cannot press {text!r} (no key for {token!r})")

    @property
    def modifier_only(self) -> bool:
        return self.key is None and bool(self.modifiers)

    @property
    def bare_key(self) -> bool:
        return self.key is not None and not self.modifiers

    def __repr__(self) -> str:
        return self.text


def key_input(vk: int, up: bool) -> INPUT:
    flags = KEYEVENTF_SCANCODE | (KEYEVENTF_KEYUP if up else 0)
    if vk in EXTENDED_VKS:
        flags |= KEYEVENTF_EXTENDEDKEY
    event = INPUT(type=INPUT_KEYBOARD)
    event.u.ki = KEYBDINPUT(wVk=0, wScan=user32.MapVirtualKeyW(vk, MAPVK_VK_TO_VSC), dwFlags=flags)
    return event


class Keyboard:
    """Sends keys by scan code and remembers which are down, so a failed
    scenario can let go of every key it held."""

    def __init__(self) -> None:
        self.held: list[int] = []

    def send(self, vks: list[int], up: bool) -> None:
        # A key counts as held before its down event is sent, so a SendInput
        # that fails part-way still gets every key it may have pressed let go;
        # it stops counting only once its up event went through.
        if not up:
            self.held += [vk for vk in vks if vk not in self.held]
        send_inputs([key_input(vk, up) for vk in vks])
        if up:
            self.held = [vk for vk in self.held if vk not in vks]

    def down(self, vk: int) -> None:
        self.send([vk], False)

    def up(self, vk: int) -> None:
        self.send([vk], True)

    def tap(self, vk: int) -> None:
        self.down(vk)
        time.sleep(0.03)
        self.up(vk)

    def hold(self, chord: Chord) -> None:
        """Presses a chord the way a hand does: modifiers first, a beat apart."""
        for vk in chord.modifiers + ([chord.key] if chord.key is not None else []):
            self.down(vk)
            time.sleep(0.03)

    def repeat(self, vk: int, seconds: float) -> None:
        """Keeps a key that is already down held for `seconds`, as a keyboard
        does: nothing for the repeat delay, then a key-down about 30 times a
        second until it is let go."""
        deadline = time.monotonic() + seconds
        time.sleep(min(KEY_REPEAT_DELAY, seconds))
        while time.monotonic() < deadline:
            self.down(vk)
            time.sleep(KEY_REPEAT_INTERVAL)

    def release(self, chord: Chord) -> None:
        for vk in ([chord.key] if chord.key is not None else []) + chord.modifiers[::-1]:
            self.up(vk)
            time.sleep(0.03)

    def press(self, chord: Chord) -> None:
        self.hold(chord)
        time.sleep(0.05)
        self.release(chord)

    def release_all(self) -> list[int]:
        held = list(self.held)
        for vk in held[::-1]:
            try:
                self.up(vk)
            except OSError as error:
                print(f"Could not release key 0x{vk:X}: {error}")
        return held


PROBE_HOTKEY_ID = 0xB0E2


def hotkey_grabbed(chord: Chord) -> bool:
    """Whether some program holds `chord` as a global hotkey (RegisterHotKey).
    The runner tries to register the same keys itself: Windows refuses with
    ERROR_HOTKEY_ALREADY_REGISTERED while Scribe holds them, and a successful
    probe is released again at once."""
    if chord.key is None:
        raise CheckFailed(f"{chord} has no key to probe")
    mods = MOD_NOREPEAT
    for vk in chord.modifiers:
        mods |= HOTKEY_MOD_FLAGS[vk]
    if user32.RegisterHotKey(None, PROBE_HOTKEY_ID, mods, chord.key):
        user32.UnregisterHotKey(None, PROBE_HOTKEY_ID)
        return False
    error = ctypes.get_last_error()
    if error == 1409:  # ERROR_HOTKEY_ALREADY_REGISTERED
        return True
    raise OSError(f"Probing {chord} with RegisterHotKey failed: {error}")


def hold_as_another_program(chord: Chord) -> None:
    """Takes `chord` as a global hotkey for the runner (this thread), as
    another program on the user's PC would; release_runner_hotkey gives it back."""
    mods = MOD_NOREPEAT
    for vk in chord.modifiers:
        mods |= HOTKEY_MOD_FLAGS[vk]
    if not user32.RegisterHotKey(None, RUNNER_HOTKEY_ID, mods, chord.key):
        raise OSError(f"The runner could not take {chord}: {ctypes.get_last_error()}")


def release_runner_hotkey() -> None:
    user32.UnregisterHotKey(None, RUNNER_HOTKEY_ID)


Q_KEY = Chord("Q")


def click(x: int, y: int) -> None:
    user32.SetCursorPos(x, y)
    events = []
    for flag in (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP):
        event = INPUT(type=INPUT_MOUSE)
        event.u.mi = MOUSEINPUT(dwFlags=flag)
        events.append(event)
    send_inputs(events)


def window_pid(hwnd: int) -> int:
    pid = wintypes.DWORD()
    user32.GetWindowThreadProcessId(hwnd, ctypes.byref(pid))
    return pid.value


def focused_control(hwnd: int) -> int | None:
    """The control with keyboard focus in the thread that owns `hwnd`."""
    thread = user32.GetWindowThreadProcessId(hwnd, None)
    info = GUITHREADINFO(cbSize=ctypes.sizeof(GUITHREADINFO))
    if not user32.GetGUIThreadInfo(thread, ctypes.byref(info)):
        return None
    return info.hwndFocus


def send_message(hwnd: int, message: int, wparam: int = 0, lparam=0) -> int:
    result = ULONG_PTR()
    if not user32.SendMessageTimeoutW(
        hwnd, message, wparam, lparam, SMTO_ABORTIFHUNG, 5000, ctypes.byref(result)
    ):
        raise OSError(f"Message 0x{message:X} to window {hwnd} timed out")
    return result.value


def window_title(hwnd: int) -> str:
    buffer = ctypes.create_unicode_buffer(512)
    user32.GetWindowTextW(hwnd, buffer, 512)
    return buffer.value


def file_explorer_windows(folder_name: str) -> list[int]:
    """Visible File Explorer windows (class `CabinetWClass`, or `ExploreWClass` for
    the older kind) that show the folder: titled with its name, or its name and
    ` - File Explorer`, or its full path (Explorer's "full path in the title bar"
    setting)."""
    return [hwnd for hwnd, _, _ in explorer_window_titles(folder_name)]


def explorer_window_titles(folder_name: str) -> list[tuple[int, str, str]]:
    wanted = folder_name.lower()
    return [
        (hwnd, kind, title)
        for hwnd, kind, title in visible_windows()
        if kind in ("CabinetWClass", "ExploreWClass")
        and (
            title.lower() == wanted
            or title.lower().startswith(wanted + " - ")
            or title.lower().replace("/", "\\").rstrip("\\").endswith("\\" + wanted)
        )
    ]


def visible_windows() -> list[tuple[int, str, str]]:
    """Every visible top-level window as (handle, class name, title)."""
    found: list[tuple[int, str, str]] = []

    def visit(hwnd, _):
        if user32.IsWindowVisible(hwnd):
            kind = ctypes.create_unicode_buffer(256)
            user32.GetClassNameW(hwnd, kind, 256)
            found.append((hwnd, kind.value, window_title(hwnd)))
        return True

    user32.EnumWindows(WNDENUMPROC(visit), 0)
    return found


def top_windows(pid: int) -> list[int]:
    found: list[int] = []

    def visit(hwnd, _):
        if window_pid(hwnd) == pid:
            found.append(hwnd)
        return True

    user32.EnumWindows(WNDENUMPROC(visit), 0)
    return found


class Clipboard:
    """The system clipboard, owned through a hidden window of our own (a null
    owner makes SetClipboardData fail). The window lives on a thread that
    pumps messages, because the next app to empty the clipboard sends its
    owner WM_DESTROYCLIPBOARD and waits for the answer."""

    def __init__(self) -> None:
        self.owner = None
        ready = threading.Event()
        threading.Thread(target=self._pump, args=(ready,), daemon=True).start()
        ready.wait(10)
        if not self.owner:
            raise OSError("Could not create the clipboard window")

    def _pump(self, ready: threading.Event) -> None:
        self.owner = user32.CreateWindowExW(0, "STATIC", "scribe-e2e-clipboard", 0, 0, 0, 0, 0, None, None, None, None)
        ready.set()
        message = wintypes.MSG()
        while user32.GetMessageW(ctypes.byref(message), None, 0, 0) > 0:
            user32.TranslateMessage(ctypes.byref(message))
            user32.DispatchMessageW(ctypes.byref(message))

    def _open(self) -> None:
        deadline = time.monotonic() + 5
        while not user32.OpenClipboard(self.owner):
            if time.monotonic() > deadline:
                raise OSError("Could not open the clipboard")
            time.sleep(0.02)

    def read(self) -> str | None:
        self._open()
        try:
            handle = user32.GetClipboardData(CF_UNICODETEXT)
            if not handle:
                return None
            pointer = kernel32.GlobalLock(handle)
            try:
                return ctypes.wstring_at(pointer)
            finally:
                kernel32.GlobalUnlock(handle)
        finally:
            user32.CloseClipboard()

    def write(self, text: str) -> None:
        data = ctypes.create_unicode_buffer(text)
        size = ctypes.sizeof(data)
        handle = kernel32.GlobalAlloc(GMEM_MOVEABLE, size)
        pointer = kernel32.GlobalLock(handle)
        ctypes.memmove(pointer, data, size)
        kernel32.GlobalUnlock(handle)
        self._open()
        try:
            user32.EmptyClipboard()
            if not user32.SetClipboardData(CF_UNICODETEXT, handle):
                raise OSError(f"SetClipboardData failed: {ctypes.get_last_error()}")
        finally:
            user32.CloseClipboard()

    def hold(self, release: threading.Event) -> threading.Thread:
        """Keeps the clipboard open, as a program that is slow to let go of
        it does, until `release` is set. Returns once it is held."""
        held = threading.Event()

        def body() -> None:
            self._open()
            held.set()
            release.wait(60)
            user32.CloseClipboard()

        thread = threading.Thread(target=body, daemon=True)
        thread.start()
        if not held.wait(10):
            raise OSError("Could not hold the clipboard")
        return thread

    @staticmethod
    def private() -> bool:
        """Whether what is on the clipboard is marked to stay out of the
        clipboard history, the cloud clipboard and clipboard managers."""
        return all(
            user32.IsClipboardFormatAvailable(user32.RegisterClipboardFormatW(name)) for name in PRIVATE_FORMATS
        )

    @staticmethod
    def sequence() -> int:
        return user32.GetClipboardSequenceNumber()


def screen_region(left: int, top: int, width: int, height: int) -> bytes:
    """The screen's pixels in a rectangle, as BGRA bytes, captured the way
    `screenshot` does (layered windows included)."""
    screen = user32.GetDC(None)
    memory = gdi32.CreateCompatibleDC(screen)
    bitmap = gdi32.CreateCompatibleBitmap(screen, width, height)
    gdi32.SelectObject(memory, bitmap)
    gdi32.BitBlt(memory, 0, 0, width, height, screen, left, top, 0x00CC0020 | 0x40000000)
    header = BITMAPINFOHEADER(
        biSize=ctypes.sizeof(BITMAPINFOHEADER), biWidth=width, biHeight=-height, biPlanes=1, biBitCount=32
    )
    pixels = ctypes.create_string_buffer(width * height * 4)
    gdi32.GetDIBits(memory, bitmap, 0, height, pixels, ctypes.byref(header), 0)
    gdi32.DeleteObject(bitmap)
    gdi32.DeleteDC(memory)
    user32.ReleaseDC(None, screen)
    return pixels.raw


def screenshot(path: Path) -> None:
    """Saves the whole screen as a PNG (GDI capture, no dependencies)."""
    width, height = user32.GetSystemMetrics(0), user32.GetSystemMetrics(1)
    screen = user32.GetDC(None)
    memory = gdi32.CreateCompatibleDC(screen)
    bitmap = gdi32.CreateCompatibleBitmap(screen, width, height)
    gdi32.SelectObject(memory, bitmap)
    gdi32.BitBlt(memory, 0, 0, width, height, screen, 0, 0, 0x00CC0020 | 0x40000000)
    header = BITMAPINFOHEADER(
        biSize=ctypes.sizeof(BITMAPINFOHEADER), biWidth=width, biHeight=-height, biPlanes=1, biBitCount=32
    )
    pixels = ctypes.create_string_buffer(width * height * 4)
    gdi32.GetDIBits(memory, bitmap, 0, height, pixels, ctypes.byref(header), 0)
    gdi32.DeleteObject(bitmap)
    gdi32.DeleteDC(memory)
    user32.ReleaseDC(None, screen)

    bgra = pixels.raw
    rgb = bytearray(width * height * 3)
    rgb[0::3], rgb[1::3], rgb[2::3] = bgra[2::4], bgra[1::4], bgra[0::4]
    stride = width * 3
    raw = b"".join(b"\x00" + bytes(rgb[row * stride : (row + 1) * stride]) for row in range(height))

    def chunk(kind: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(raw, 6)) + chunk(b"IEND", b"")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(png)


# --------------------------------------------------------------------------
# Helpers
# --------------------------------------------------------------------------


class CheckFailed(Exception):
    pass


def wait_until(describe: str, predicate, timeout: float = 30.0, interval: float = 0.05):
    """Polls `predicate` until it returns something truthy; fails with
    `describe` and the app's status when it never does."""
    deadline = time.monotonic() + timeout
    while True:
        value = predicate()
        if value:
            return value
        if time.monotonic() > deadline:
            raise CheckFailed(f"Timed out after {timeout:.0f} s waiting for {describe} (app status: {read_status()})")
        time.sleep(interval)


def stays(describe: str, predicate, seconds: float = 1.5, seen=None) -> None:
    """Checks that `predicate` holds for a short observation window. Used only
    for "nothing happened" checks, which have no event to wait for. `seen`,
    when given, returns what was observed, for the failure message."""
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if not predicate():
            detail = f" (saw: {seen()})" if seen else ""
            raise CheckFailed(f"Expected {describe}{detail}")
        time.sleep(0.05)


def check(condition: bool, message: str) -> None:
    if not condition:
        raise CheckFailed(message)


def words(text: str) -> list[str]:
    return re.findall(r"[a-z0-9']+", text.lower())


def check_words(text: str, expected: list[str], what: str) -> None:
    """Transcripts are checked by key-word overlap, not exact text."""
    heard = set(words(text))
    hits = [word for word in expected if word in heard]
    check(
        len(hits) >= max(1, round(len(expected) * 0.6)),
        f"{what} {text!r} shares only {hits} with the expected words {expected}",
    )


def key_words(sentence: str) -> list[str]:
    return [word for word in words(sentence) if len(word) > 3]


def read_status() -> dict | None:
    try:
        return json.loads(STATUS_PATH.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None


def log_text() -> str:
    parts = []
    for path in sorted(LOG_DIR.glob("*.log")):
        try:
            parts.append(path.read_text(encoding="utf-8", errors="replace"))
        except OSError:
            pass
    return "\n".join(parts)


# Logged when a dictation ends with nothing heard: no voice in the recording
# (crates/scribe-core/src/dictation.rs, before any speech model runs), or the
# model's text came back empty.
NOTHING_HEARD_LOGS = (
    "No voice in session",
    "Transcription empty",
    "the model wrote only its words for silence",
)
# The last "Nothing heard" recording, kept for Transcribe anyway
# (crates/scribe-core/src/nothing_heard.rs).
NOTHING_HEARD_AUDIO = DATA_DIR / "nothing-heard" / "last.wav"


def nothing_heard_count() -> int:
    text = log_text()
    return sum(text.count(marker) for marker in NOTHING_HEARD_LOGS)


CURRENT_LOG = LOG_DIR / "Scribe Dev.log"


def use_native_folder(root: Path) -> None:
    """Points every path above at the native shell's data folder (its
    `--data-dir`, native/src/data_folder.rs: data/, cache/ and logs/)."""
    global NATIVE, DATA_DIR, CACHE_DIR, DB_PATH, STATUS_PATH, LOG_DIR, NOTHING_HEARD_AUDIO, CURRENT_LOG
    NATIVE = root
    DATA_DIR = root / "data"
    CACHE_DIR = root / "cache"
    DB_PATH = DATA_DIR / "scribe.sqlite3"
    STATUS_PATH = CACHE_DIR / "status.json"
    LOG_DIR = root / "logs"
    NOTHING_HEARD_AUDIO = DATA_DIR / "nothing-heard" / "last.wav"
    CURRENT_LOG = LOG_DIR / "Scribe Dev.log"


# The scenarios a native run leaves out, and why: each is listed as SKIP in
# the results. The rest run against the native exe as they run against the
# Tauri app (the pill over a full-screen game with the native expectation,
# see mouse_on_the_pill_over_a_game).
NATIVE_SKIPS = {
    "close_to_tray": "the native window is destroyed on close by design (docs/PARITY.md, close to tray); native/scripts/frame.ps1 proves it",
    "second_launch_brings_the_window_forward": "it closes the window to the tray, which the native shell destroys by design; frame.ps1 proves a second launch",
    "launch_at_startup_entry": "the native shell writes the sign-in entry only as the installed copy (native/README.md)",
    "plugin_sign_in_entry_is_migrated": "it migrates the entry Tauri's autostart plugin wrote, and the native shell writes its entry only as the installed copy; native coverage gap (docs/NATIVE-PHASE3.md)",
    "notify_and_link_commands": "it calls the web view's notify and open_link commands, which the native shell does not have (its notices are its own, tests/toasts.rs); a Windows notification from the native shell is a native coverage gap",
    "windows_is_not_paused": "it reads the Tauri dashboard and calls its commands; the paused notice is the Tauri app's on macOS and Linux only, and the native shell is Windows only (docs/PARITY.md)",
    "open_logs_folder_shows_a_window": "it calls the web view's open_logs_folder command; on the native shell the only way in is the Your data page's button, and this runner presses keys and reads windows but drives no UI Automation to reach a button; native coverage gap",
    "hotkeys_connect": "it reaches the web view's hotkey commands and state stream; the default hotkeys below load into the native shell through its settings and a restart instead",
    "rebind_and_taken_key": "it rebinds through the web view's rebind_hotkey command; rebinding to a key another app holds is a native coverage gap (hotkeys.ps1 does not press one)",
    "parakeet_engine": "the native jobs build no Parakeet sidecar and fetch no Parakeet model (e2e-windows.yml does both for the Tauri app; the native e2e job would need that build and download, not only runner changes); native coverage gap",
    # The default hotkey group runs on the native shell: the bindings are
    # written into its settings and the shell started again (set_bindings).
    # Only a live rebind needs the hotkey commands.
    "rebind_while_watching": "it rebinds while the toggle-key watcher runs, through the web view's rebind_hotkey; the native shell rebinds on its Hotkeys page (native/scripts/hotkeys.ps1), and through the settings a rebind needs a restart, which is not a rebind while watching; native coverage gap",
    "no_folder_mismatch": "it compares the Tauri app's folders",
    "installed_copy_sends_as_the_app": "the native shell sends notifications under its own name until the switch (native/README.md)",
    "update_waits_for_the_dictation": "it installs a signed test update of the Tauri app (built by e2e-windows.yml with its updater key), and the native shell acts on updates only when started with --updates (native/README.md); the native e2e job would need its own signed test update, not only runner changes; native coverage gap",
}
# Scenarios that fail on the native shell for a fault recorded elsewhere:
# (why, words its failure must all contain, words that refuse it). Reported
# as KNOWN only while they fail with every required word and none of the
# refused ones; any other failure is a FAIL (a worse shape of the same
# fault included), and a pass is a FAIL until the entry is taken off.
NATIVE_KNOWN: dict[str, tuple[str, tuple[str, ...], tuple[str, ...]]] = {}


def known_fault(known: tuple[str, tuple[str, ...], tuple[str, ...]] | None, error: BaseException) -> bool:
    """Whether `error` is the known fault: a failed check whose words hold
    every required word and none of the refused ones."""
    if not known or not isinstance(error, CheckFailed):
        return False
    text = str(error)
    return all(word in text for word in known[1]) and not any(word in text for word in known[2])


def log_mark() -> int:
    """Where the current log file (`Scribe Dev.log`) ends now, for log_since.
    Only that file is measured: log_text joins every file in name order, and
    `Scribe Dev.log` sorts before the rotated `Scribe Dev_<date>.log` files,
    so an offset into the joined text can land in the wrong file."""
    try:
        return CURRENT_LOG.stat().st_size
    except OSError:
        return 0


def log_since(mark: int) -> str:
    """What the app logged after log_mark() returned `mark`. When the file
    rotated in between (it is now shorter than the mark), the rest of the
    rotated file (the newest `Scribe Dev_*.log`) comes first."""
    try:
        current = CURRENT_LOG.read_bytes()
    except OSError:
        current = b""
    if len(current) >= mark:
        return current[mark:].decode("utf-8", errors="replace")
    rotated = sorted(LOG_DIR.glob("Scribe Dev_*.log"), key=lambda path: path.stat().st_mtime)
    earlier = b""
    if rotated:
        try:
            earlier = rotated[-1].read_bytes()[mark:]
        except OSError:
            pass
    return (earlier + current).decode("utf-8", errors="replace")


def db() -> sqlite3.Connection:
    return sqlite3.connect(DB_PATH, timeout=10)


def setting_value(key_name: str) -> str | None:
    with db() as connection:
        row = connection.execute("SELECT value FROM settings WHERE key = ?", (key_name,)).fetchone()
    return row[0] if row else None


def patch_settings(patch: dict) -> None:
    """Changes stored settings the way the app's own patch does: named fields
    only, straight in the database. Only while Scribe is not running (setup,
    between a stop and a launch, the native shell): with the app running, use
    Run.patch_settings, which goes through the app's own patch."""
    with db() as connection:
        row = connection.execute("SELECT value FROM settings WHERE key = 'app_settings'").fetchone()
        if not row:
            raise CheckFailed("The app saved no settings on its first run")
        settings = json.loads(row[0])
        for name, value in patch.items():
            if name not in settings:
                raise CheckFailed(f"{name} is not a setting")
            if isinstance(value, dict):
                settings[name].update(value)
            else:
                settings[name] = value
        connection.execute(
            "UPDATE settings SET value = ?, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE key = 'app_settings'",
            (json.dumps(settings),),
        )


def last_transcript() -> dict | None:
    transcript_id = setting_value("last_transcript_id")
    if not transcript_id:
        return None
    with db() as connection:
        row = connection.execute(
            "SELECT id, text, output_mode, paste_method FROM transcripts WHERE id = ?", (transcript_id,)
        ).fetchone()
    if not row:
        return {"id": transcript_id, "text": None, "output_mode": None, "paste_method": None}
    return dict(zip(("id", "text", "output_mode", "paste_method"), row))


def transcript_count() -> int:
    with db() as connection:
        return connection.execute("SELECT COUNT(*) FROM transcripts").fetchone()[0]


def notes() -> dict[str, str]:
    """Saved notes (dictations made with the note chord), by id."""
    with db() as connection:
        rows = connection.execute("SELECT id, text FROM transcripts WHERE is_note = 1").fetchall()
    return dict(rows)


def recording_of(transcript_id: str) -> Path:
    """The recording History kept of an entry."""
    with db() as connection:
        row = connection.execute("SELECT audio_path FROM transcripts WHERE id = ?", (transcript_id,)).fetchone()
    check(row is not None and bool(row[0]), f"{transcript_id} has no recording")
    return Path(row[0])


def notification_log(title: str) -> str:
    """What the log says once Windows has taken a notification
    (`scribe_desktop::notify`)."""
    return f'Showed the "{title}" notification'


def log_lines(*markers: str) -> list[str]:
    return [line for line in log_text().splitlines() if any(marker in line for marker in markers)]


# --------------------------------------------------------------------------
# Stand-in apps and the local AI server
# --------------------------------------------------------------------------


class Target:
    """A stand-in app window (target.ps1) in its own process."""

    def __init__(
        self,
        name: str,
        work: Path,
        left: int,
        top: int = 40,
        paste_delay_ms: int = 0,
        game: bool = False,
        topmost: bool = True,
        more_windows: bool = False,
        takes_files: Path | None = None,
    ) -> None:
        self.name = name
        self.title = f"Scribe E2E target {name}"
        info = work / f"target-{name}.json"
        info.unlink(missing_ok=True)
        # A -Game target logs every activation change here (target.ps1).
        self.events_path = Path(f"{info}.events")
        self.process = subprocess.Popen(
            [
                "powershell.exe",
                "-NoProfile",
                "-STA",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                str(HERE / "target.ps1"),
                "-Title",
                self.title,
                "-InfoPath",
                str(info),
                "-Left",
                str(left),
                "-Top",
                str(top),
                "-PasteDelayMs",
                str(paste_delay_ms),
                *(["-Game"] if game else []),
                *([] if topmost else ["-NotTopMost"]),
                *(["-MoreWindows"] if more_windows else []),
                *(["-TakesFiles", str(takes_files)] if takes_files else []),
            ]
        )
        data = json.loads(wait_until(f"target window {name} to open", lambda: info.exists() and info.read_text(), 60))
        self.form, self.box = int(data["form"]), int(data["box"])
        # The same app's other windows (more_windows), used like targets.
        self.second = self._other_window("second", data)
        self.dialog = self._other_window("dialog", data)

    def _other_window(self, kind: str, data: dict) -> Target | None:
        if kind not in data:
            return None
        other = Target.__new__(Target)
        other.name, other.process = f"{self.name} {kind}", self.process
        other.form, other.box = int(data[kind]["form"]), int(data[kind]["box"])
        return other

    @property
    def text(self) -> str:
        length = send_message(self.box, WM_GETTEXTLENGTH)
        buffer = ctypes.create_unicode_buffer(length + 1)
        send_message(self.box, WM_GETTEXT, length + 1, ctypes.addressof(buffer))
        return buffer.value

    def set_text(self, text: str) -> None:
        buffer = ctypes.create_unicode_buffer(text)
        send_message(self.box, WM_SETTEXT, 0, ctypes.addressof(buffer))
        check(self.text == text, f"Could not set the text of target {self.name}")

    def select_all(self) -> None:
        send_message(self.box, EM_SETSEL, 0, -1)

    def has_focus(self) -> bool:
        return user32.GetForegroundWindow() == self.form and focused_control(self.form) == self.box

    def focus(self) -> None:
        """Brings the window to the front with its text box focused, by
        SetForegroundWindow or else a click into the box (never a lone Alt)."""
        if self.has_focus():
            return
        user32.SetForegroundWindow(self.form)
        try:
            wait_until("", self.has_focus, timeout=1)
            return
        except CheckFailed:
            pass
        rect = wintypes.RECT()
        user32.GetWindowRect(self.box, ctypes.byref(rect))
        click((rect.left + rect.right) // 2, (rect.top + rect.bottom) // 2)
        wait_until(f"target {self.name} to take focus", self.has_focus, timeout=5)

    def activation_events(self) -> list[str]:
        """A -Game target's activation changes so far, oldest first."""
        try:
            return [line.strip() for line in self.events_path.read_text(encoding="ascii").splitlines() if line.strip()]
        except OSError:
            return []

    def close(self) -> None:
        if self.process.poll() is None:
            self.process.kill()


def new_window(describe: str, kind: str, title: str) -> int:
    """The visible top-level window of class `kind` whose title starts with
    `title`, once it is there."""

    def find():
        found: list[int] = []

        def visit(hwnd, _):
            if user32.IsWindowVisible(hwnd) and window_class(hwnd) == kind and window_title(hwnd).startswith(title):
                found.append(hwnd)
            return True

        user32.EnumWindows(WNDENUMPROC(visit), 0)
        return found and found[0]

    return wait_until(describe, find, 60)


def window_class(hwnd: int) -> str:
    kind = ctypes.create_unicode_buffer(256)
    user32.GetClassNameW(hwnd, kind, 256)
    return kind.value


def raise_window(hwnd: int) -> None:
    """Puts a topmost window above the others that are, without the focus, so
    that a click meant for it lands on it."""
    user32.SetWindowPos(hwnd, -1, 0, 0, 0, 0, 0x0013)  # no size, no move, no activation


class Notepad(Target):
    """Windows' own Notepad on an empty file. Used like a Target."""

    def __init__(self, work: Path, left: int, top: int) -> None:
        self.name = "Notepad"
        page = work / "scribe-notepad.txt"
        page.write_text("", encoding="utf-8")
        self.process = subprocess.Popen(["notepad.exe", str(page)])
        self.form = new_window("Notepad to open", "Notepad", "scribe-notepad")
        user32.SetWindowPos(self.form, -1, left, top, 480, 190, 0)  # topmost, as the stand-ins are

        def edit():
            found: list[int] = []

            def visit(hwnd, _):
                if window_class(hwnd) in ("Edit", "RichEditD2DPT"):
                    found.append(hwnd)
                return True

            user32.EnumChildWindows(self.form, WNDENUMPROC(visit), 0)
            return found and found[0]

        self.box = wait_until("Notepad's text", edit, 30)

    def focus(self) -> None:
        if not self.has_focus():
            raise_window(self.form)
        super().focus()

    def close(self) -> None:
        # Its process may be another than the one started; what is typed is
        # not saved.
        subprocess.run(["taskkill", "/F", "/PID", str(window_pid(self.form))], capture_output=True, check=False)


class Terminal:
    """A real console window (conhost) with a program that reads lines
    (terminal.py)."""

    def __init__(self, work: Path, left: int, top: int) -> None:
        self.name = "Terminal"
        self.out = work / "terminal.jsonl"
        self.out.unlink(missing_ok=True)
        title = "Scribe E2E terminal"
        self.process = subprocess.Popen(
            ["conhost.exe", sys.executable, str(HERE / "terminal.py"), "--title", title, "--out", str(self.out)]
        )
        self.form = new_window("the terminal to open", "ConsoleWindowClass", title)
        user32.SetWindowPos(self.form, -1, left, top, 480, 190, 0)

    def has_focus(self) -> bool:
        return user32.GetForegroundWindow() == self.form

    def focus(self) -> None:
        if self.has_focus():
            return
        raise_window(self.form)
        user32.SetForegroundWindow(self.form)
        try:
            wait_until("", self.has_focus, timeout=1)
            return
        except CheckFailed:
            pass
        # Its title bar: a click into the text would start a selection.
        rect = wintypes.RECT()
        user32.GetWindowRect(self.form, ctypes.byref(rect))
        click(rect.left + 200, rect.top + 14)
        wait_until("the terminal to take focus", self.has_focus, timeout=5)

    def lines(self) -> list[str]:
        try:
            return [json.loads(line) for line in self.out.read_text(encoding="utf-8").splitlines()]
        except OSError:
            return []

    def close(self) -> None:
        self.process.kill()


# --------------------------------------------------------------------------
# Who has the foreground
# --------------------------------------------------------------------------

WS_EX_TOPMOST, WS_EX_TOOLWINDOW, WS_EX_APPWINDOW, WS_EX_NOACTIVATE = 0x8, 0x80, 0x40000, 0x08000000
WS_EX_TRANSPARENT, WS_EX_LAYERED = 0x20, 0x80000
EX_STYLE_NAMES = {
    WS_EX_TOPMOST: "WS_EX_TOPMOST",
    WS_EX_TRANSPARENT: "WS_EX_TRANSPARENT",
    WS_EX_LAYERED: "WS_EX_LAYERED",
    WS_EX_TOOLWINDOW: "WS_EX_TOOLWINDOW",
    WS_EX_APPWINDOW: "WS_EX_APPWINDOW",
    WS_EX_NOACTIVATE: "WS_EX_NOACTIVATE",
}
GWL_EXSTYLE = -20
GA_ROOT = 2
EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZESTART = 0x0003, 0x0016
EVENT_OBJECT_SHOW, EVENT_OBJECT_FOCUS = 0x8002, 0x8005
WINEVENT_SKIPOWNPROCESS = 0x2
WM_QUIT = 0x0012
WINEVENTPROC = ctypes.WINFUNCTYPE(
    None, wintypes.HANDLE, wintypes.DWORD, wintypes.HWND, wintypes.LONG, wintypes.LONG, wintypes.DWORD, wintypes.DWORD
)
user32.SetWinEventHook.argtypes = [
    wintypes.DWORD,
    wintypes.DWORD,
    wintypes.HMODULE,
    WINEVENTPROC,
    wintypes.DWORD,
    wintypes.DWORD,
    wintypes.DWORD,
]
user32.SetWinEventHook.restype = wintypes.HANDLE
user32.UnhookWinEvent.argtypes = [wintypes.HANDLE]
user32.GetWindowLongPtrW.argtypes = [wintypes.HWND, ctypes.c_int]
user32.GetWindowLongPtrW.restype = ctypes.c_ssize_t
user32.GetAncestor.argtypes = [wintypes.HWND, wintypes.UINT]
user32.GetAncestor.restype = wintypes.HWND
user32.IsIconic.argtypes = [wintypes.HWND]
user32.EnumChildWindows.argtypes = [wintypes.HWND, WNDENUMPROC, wintypes.LPARAM]
user32.PostThreadMessageW.argtypes = [wintypes.DWORD, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM]
user32.ShowWindow.argtypes = [wintypes.HWND, ctypes.c_int]
kernel32.GetCurrentThreadId.restype = wintypes.DWORD
winmm = ctypes.WinDLL("winmm")


def ex_style(hwnd: int) -> int:
    return user32.GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & 0xFFFFFFFF


def ex_style_names(style: int) -> list[str]:
    return [name for flag, name in EX_STYLE_NAMES.items() if style & flag]


def describe_window(hwnd: int | None) -> str:
    if not hwnd:
        return "no window"
    kind = ctypes.create_unicode_buffer(256)
    user32.GetClassNameW(hwnd, kind, 256)
    return f"0x{hwnd:X} {kind.value!r} {window_title(hwnd)!r} (pid {window_pid(hwnd)})"


def thread_active_window(thread: int) -> int:
    info = GUITHREADINFO(cbSize=ctypes.sizeof(GUITHREADINFO))
    if not user32.GetGUIThreadInfo(thread, ctypes.byref(info)):
        return 0
    return info.hwndActive or 0


class FocusWatch:
    """Watches who has the foreground while a dictation runs in front of
    `keep` (a stand-in app): every foreground change and every window Scribe
    shows or focuses, through WinEvent hooks on a thread of its own, and the
    foreground window and Scribe's own active window sampled every 2 ms, which
    catches an activation too brief for a poll of status.json to see.

    A dictation app must never take the foreground: a game in exclusive full
    screen minimizes the moment it loses activation. So any Scribe window in
    the foreground, any Scribe window that becomes active or takes the
    keyboard focus, the stand-in app minimized, and any Scribe window shown
    that could be activated (without WS_EX_NOACTIVATE) or that shows in the
    taskbar or Alt+Tab (WS_EX_APPWINDOW, or no WS_EX_TOOLWINDOW) is a fault."""

    def __init__(self, scribe_pid: int, scribe_thread: int, keep: int) -> None:
        self.pid = scribe_pid
        self.scribe_thread = scribe_thread
        self.keep = keep
        self.started = time.monotonic()
        self.timeline: list[str] = []
        self.faults: list[str] = []
        self.shown: dict[int, str] = {}
        self.lock = threading.Lock()
        self.active_before = thread_active_window(scribe_thread)
        self._stop = threading.Event()
        self._ready = threading.Event()
        self.hook_thread_id = 0
        self._hooks = threading.Thread(target=self._hook_loop, daemon=True)
        self._hooks.start()
        self._ready.wait(5)
        # A 1 ms timer resolution, so the 2 ms sampling sleep is not the
        # default 15.6 ms tick.
        winmm.timeBeginPeriod(1)
        self._sampler = threading.Thread(target=self._sample, daemon=True)
        self._sampler.start()

    def _note(self, line: str, fault: bool = False) -> None:
        stamp = f"+{(time.monotonic() - self.started) * 1000:7.1f} ms"
        with self.lock:
            self.timeline.append(f"{stamp} {'FAULT ' if fault else ''}{line}")
            if fault:
                self.faults.append(f"{stamp} {line}")

    def _is_scribe(self, hwnd: int | None) -> bool:
        return bool(hwnd) and window_pid(hwnd) == self.pid

    def _on_event(self, _hook, event, hwnd, id_object, id_child, _thread, _time) -> None:
        try:
            if event == EVENT_SYSTEM_FOREGROUND:
                self._note(f"foreground event: {describe_window(hwnd)}", fault=hwnd != self.keep)
            elif event == EVENT_SYSTEM_MINIMIZESTART:
                self._note(f"minimized: {describe_window(hwnd)}", fault=hwnd == self.keep)
            elif event == EVENT_OBJECT_SHOW:
                if id_object != 0 or id_child != 0 or not self._is_scribe(hwnd):
                    return
                if user32.GetAncestor(hwnd, GA_ROOT) != hwnd:
                    return
                style = ex_style(hwnd)
                names = ex_style_names(style)
                self.shown[hwnd] = f"{describe_window(hwnd)} {names}"
                problems = []
                if not style & WS_EX_NOACTIVATE:
                    problems.append("can be activated (no WS_EX_NOACTIVATE)")
                if style & WS_EX_APPWINDOW or not style & WS_EX_TOOLWINDOW:
                    problems.append("shows in the taskbar and Alt+Tab (WS_EX_APPWINDOW or no WS_EX_TOOLWINDOW)")
                detail = f"; it {' and '.join(problems)}" if problems else ""
                self._note(f"Scribe showed {describe_window(hwnd)} with {names}{detail}", fault=bool(problems))
            elif event == EVENT_OBJECT_FOCUS:
                if self._is_scribe(hwnd):
                    self._note(f"Scribe took the keyboard focus: {describe_window(hwnd)}", fault=True)
        except Exception as error:  # a hook callback must never raise into Windows
            self._note(f"hook callback failed: {error}")

    def _hook_loop(self) -> None:
        self.hook_thread_id = kernel32.GetCurrentThreadId()
        self._callback = WINEVENTPROC(self._on_event)
        hooks = [
            user32.SetWinEventHook(event, event, None, self._callback, 0, 0, WINEVENT_SKIPOWNPROCESS)
            for event in (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZESTART, EVENT_OBJECT_SHOW, EVENT_OBJECT_FOCUS)
        ]
        if not all(hooks):
            self._note(f"could not set every WinEvent hook: {hooks}", fault=True)
        self._ready.set()
        msg = wintypes.MSG()
        while user32.GetMessageW(ctypes.byref(msg), None, 0, 0) > 0:
            user32.TranslateMessage(ctypes.byref(msg))
            user32.DispatchMessageW(ctypes.byref(msg))
        for hook in hooks:
            if hook:
                user32.UnhookWinEvent(hook)

    def _sample(self) -> None:
        last_foreground, last_active = user32.GetForegroundWindow(), self.active_before
        self._note(
            f"start: foreground {describe_window(last_foreground)}; Scribe's active window {describe_window(self.active_before)}",
            fault=last_foreground != self.keep,
        )
        while not self._stop.is_set():
            foreground = user32.GetForegroundWindow()
            if foreground != last_foreground:
                last_foreground = foreground
                self._note(f"foreground is now {describe_window(foreground)}", fault=foreground != self.keep)
            active = thread_active_window(self.scribe_thread)
            if active != last_active:
                last_active = active
                self._note(
                    f"Scribe's active window is now {describe_window(active)}",
                    fault=bool(active) and active != self.active_before,
                )
            time.sleep(0.002)

    def stop(self) -> None:
        self._stop.set()
        self._sampler.join(5)
        winmm.timeEndPeriod(1)
        if self.hook_thread_id:
            user32.PostThreadMessageW(self.hook_thread_id, WM_QUIT, 0, 0)
        self._hooks.join(5)
        if user32.GetForegroundWindow() != self.keep:
            self._note(f"end: the foreground is {describe_window(user32.GetForegroundWindow())}, not the app", fault=True)
        if user32.IsIconic(self.keep):
            self._note("end: the app is minimized", fault=True)


class ClipboardReader:
    """A running program that reads every clipboard change
    (clipboard_reader.py)."""

    def __init__(self, work: Path, retries: int) -> None:
        self.log = work / f"clipboard-reader-{retries}.jsonl"
        self.log.unlink(missing_ok=True)
        self.process = subprocess.Popen(
            [sys.executable, str(HERE / "clipboard_reader.py"), "--log", str(self.log), "--retries", str(retries)]
        )
        wait_until("the clipboard reader to start", lambda: self.log.exists() and self.entries(), 30)

    def entries(self) -> list[dict]:
        return [json.loads(line) for line in self.log.read_text(encoding="utf-8").splitlines() if line.strip()]

    def close(self) -> None:
        self.process.kill()
        self.process.wait(10)
        print(f"The clipboard reader's reads: {self.entries()[1:]}")


class FakeLocalAi:
    """A stand-in OpenAI-compatible server for Transform Selection: it
    upper-cases the text after the prompt's `---\\nText:\\n` separator."""

    def __init__(self) -> None:
        self.requests: list[dict] = []
        outer = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *_):
                pass

            def _reply(self, body: dict) -> None:
                data = json.dumps(body).encode()
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)

            def do_GET(self):
                self._reply({"data": [{"id": "e2e-upper"}]})

            def do_POST(self):
                body = json.loads(self.rfile.read(int(self.headers.get("Content-Length", 0))))
                outer.requests.append(body)
                user = next(m["content"] for m in body["messages"] if m["role"] == "user")
                instruction = user.split("\n\n---\nText:\n", 1)[0]
                selection = user.split("---\nText:\n", 1)[1]
                outer.last = {"instruction": instruction, "selection": selection}
                if outer.while_working:
                    outer.while_working()
                self._reply(
                    {
                        "model": body.get("model", "e2e-upper"),
                        "choices": [{"message": {"role": "assistant", "content": selection.upper()}}],
                    }
                )

        self.last: dict | None = None
        # Called while the model "works", before the answer goes out.
        self.while_working = None
        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.endpoint = f"http://127.0.0.1:{self.server.server_address[1]}/v1"
        threading.Thread(target=self.server.serve_forever, daemon=True).start()


# The test build's update server (the plugin's endpoint in
# src-tauri/tauri.e2e.conf.json; the native updater's feed is given at launch,
# SCRIBE_TEST_UPDATE_BASE).
UPDATE_SERVER_PORT = 47960
UPDATE_VERSION = "0.99.0"
# The stand-in installer, signed under Scribe Dev's setup name: the native
# updater takes only a setup signed as its own flavor's (e2e-windows.yml).
UPDATE_SETUP_NAME = f"Scribe Dev_{UPDATE_VERSION}_x64-setup.exe"
# Scribe Dev's feed under the test base (crates/scribe-core/src/updates.rs).
DEV_FEED_PATH = "/download/dev/latest-dev.json"


class FakeUpdateServer:
    """Serves the updater a newer version: Scribe Dev's feed for Windows and
    the signed stand-in installer (fake_installer.cs) the e2e workflow made.

    The feed is held back until `release` is set, so the launch check that
    finds it waits until the scenario is ready for the update (the speech
    model loaded, a dictation running)."""

    def __init__(self, update_dir: Path) -> None:
        installer = update_dir / UPDATE_SETUP_NAME
        self.installer = installer.read_bytes()
        signature = (update_dir / f"{UPDATE_SETUP_NAME}.sig").read_text(encoding="utf-8").strip()
        self.public_key = (update_dir / "update.key.pub").read_text(encoding="utf-8").strip()
        self.base = f"http://127.0.0.1:{UPDATE_SERVER_PORT}"
        self.manifest = json.dumps(
            {
                "version": UPDATE_VERSION,
                "notes": "E2E test update",
                "platforms": {
                    "windows-x86_64": {
                        "signature": signature,
                        "url": f"http://127.0.0.1:{UPDATE_SERVER_PORT}/installer.exe",
                    }
                },
            }
        ).encode()
        self.release = threading.Event()
        self.served: list[str] = []
        outer = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *_):
                pass

            def do_GET(self):
                if self.path.startswith(DEV_FEED_PATH):
                    outer.release.wait(240)
                    body, kind = outer.manifest, "application/json"
                elif self.path.startswith("/installer.exe"):
                    body, kind = outer.installer, "application/octet-stream"
                else:
                    self.send_error(404)
                    return
                outer.served.append(self.path)
                self.send_response(200)
                self.send_header("Content-Type", kind)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

        self.server = ThreadingHTTPServer(("127.0.0.1", UPDATE_SERVER_PORT), Handler)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def environment(self) -> dict[str, str]:
        """What a launch needs for the native updater to read this server
        (test-updates builds only): the feed, the key, and a stall limit long
        enough for the held feed."""
        return {
            "SCRIBE_TEST_UPDATE_BASE": self.base,
            "SCRIBE_TEST_UPDATE_KEY": self.public_key,
            "SCRIBE_TEST_UPDATE_STALL_SECS": "600",
        }

    def close(self) -> None:
        self.release.set()
        self.server.shutdown()
        self.server.server_close()


def webview2_command_lines() -> str:
    """The running WebView2 browser processes' command lines, for a failure."""
    try:
        return subprocess.run(
            [
                "powershell.exe",
                "-NoProfile",
                "-Command",
                "Get-CimInstance Win32_Process -Filter \"Name='msedgewebview2.exe'\" | "
                "Where-Object { $_.CommandLine -notmatch '--type=' } | ForEach-Object { $_.CommandLine }",
            ],
            capture_output=True,
            text=True,
            timeout=60,
        ).stdout.strip()
    except (OSError, subprocess.SubprocessError) as error:
        return f"(could not list them: {error})"


class AppCommands:
    """Calls the app's own commands (the ones the Hotkeys page calls) inside
    its main WebView2 window, through WebView2's remote debugging port and the
    Chrome DevTools Protocol. The port is opened by the test build's config
    (webview_debug_config.py). A minimal WebSocket client, standard library
    only."""

    def __init__(self, port: int) -> None:
        self.port = port
        try:
            pages = wait_until(f"the dashboard's WebView2 debugging port {port}", self._pages, 30, 0.25)
        except CheckFailed as error:
            raise CheckFailed(f"{error}. WebView2 browser processes: {webview2_command_lines()}") from None
        errors = []
        for page in pages:
            try:
                self._open(page["webSocketDebuggerUrl"])
                label = self.evaluate("window.__TAURI_INTERNALS__?.metadata?.currentWindow?.label ?? null")
                if label == "main":
                    print(f"App commands through WebView2 page {page.get('url')}")
                    return
                errors.append(f"{page.get('url')}: window {label!r}")
            except (OSError, CheckFailed) as error:
                errors.append(f"{page.get('url')}: {error}")
            self.close()
        raise CheckFailed(f"No WebView2 page is Scribe's main window: {errors}")

    def _pages(self) -> list[dict] | None:
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{self.port}/json/list", timeout=2) as response:
                pages = json.loads(response.read())
        except (OSError, ValueError):
            return None
        return [page for page in pages if page.get("type") == "page" and page.get("webSocketDebuggerUrl")] or None

    def _open(self, url: str) -> None:
        parts = urllib.parse.urlparse(url)
        self.sock = socket.create_connection((parts.hostname, parts.port), timeout=30)
        key = base64.b64encode(os.urandom(16)).decode()
        self.sock.sendall(
            (
                f"GET {parts.path} HTTP/1.1\r\nHost: {parts.hostname}:{parts.port}\r\n"
                f"Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\n"
                "Sec-WebSocket-Version: 13\r\n\r\n"
            ).encode()
        )
        reply = b""
        while b"\r\n\r\n" not in reply:
            chunk = self.sock.recv(4096)
            if not chunk:
                raise OSError("The debugging port closed the WebSocket handshake")
            reply += chunk
        head, self.buffer = reply.split(b"\r\n\r\n", 1)
        if b" 101 " not in head.split(b"\r\n", 1)[0]:
            raise OSError(f"WebSocket handshake refused: {head[:200]!r}")
        self.next_id = 0

    def close(self) -> None:
        sock = getattr(self, "sock", None)
        if sock:
            sock.close()
            self.sock = None

    def _send(self, text: str) -> None:
        data = text.encode()
        mask = os.urandom(4)
        if len(data) < 126:
            head = bytes([0x81, 0x80 | len(data)])
        elif len(data) < 65536:
            head = bytes([0x81, 0x80 | 126]) + struct.pack(">H", len(data))
        else:
            head = bytes([0x81, 0x80 | 127]) + struct.pack(">Q", len(data))
        self.sock.sendall(head + mask + bytes(byte ^ mask[i % 4] for i, byte in enumerate(data)))

    def _read(self, size: int) -> bytes:
        while len(self.buffer) < size:
            chunk = self.sock.recv(65536)
            if not chunk:
                raise OSError("The WebView2 debugging connection closed")
            self.buffer += chunk
        data, self.buffer = self.buffer[:size], self.buffer[size:]
        return data

    def _message(self) -> str:
        parts = []
        while True:
            first, second = self._read(2)
            size = second & 0x7F
            if size == 126:
                size = struct.unpack(">H", self._read(2))[0]
            elif size == 127:
                size = struct.unpack(">Q", self._read(8))[0]
            payload = self._read(size)
            opcode = first & 0x0F
            if opcode == 0x8:
                raise OSError("The WebView2 debugging connection was closed")
            if opcode == 0x9:  # ping: answer with a masked pong
                mask = os.urandom(4)
                self.sock.sendall(bytes([0x8A, 0x80 | len(payload)]) + mask + bytes(b ^ mask[i % 4] for i, b in enumerate(payload)))
                continue
            if opcode in (0x0, 0x1):
                parts.append(payload)
                if first & 0x80:
                    return b"".join(parts).decode()

    def evaluate(self, expression: str, timeout: float = 60):
        self.next_id += 1
        call_id = self.next_id
        self._send(
            json.dumps(
                {
                    "id": call_id,
                    "method": "Runtime.evaluate",
                    "params": {"expression": expression, "awaitPromise": True, "returnByValue": True},
                }
            )
        )
        self.sock.settimeout(timeout)
        while True:
            message = json.loads(self._message())
            if message.get("id") != call_id:
                continue
            if "error" in message:
                raise CheckFailed(f"DevTools refused the call: {message['error']}")
            result = message["result"]
            if "exceptionDetails" in result:
                raise CheckFailed(f"The page threw: {result['exceptionDetails']}")
            return result["result"].get("value")

    def invoke(self, command: str, args: dict | None = None):
        """Runs a Tauri command as the dashboard does; a command error fails the check."""
        reply = self.try_invoke(command, args)
        if not reply or not reply.get("ok"):
            raise CheckFailed(f"The app's {command} command failed: {(reply or {}).get('error')}")
        return reply.get("value")

    def try_invoke(self, command: str, args: dict | None = None) -> dict | None:
        """Runs a Tauri command as the dashboard does and returns
        {"ok": True, "value": ...} or {"ok": False, "error": <the error as the page sees it>}."""
        expression = (
            "(async () => { try { return { ok: true, value: await window.__TAURI_INTERNALS__.invoke("
            f"{json.dumps(command)}, {json.dumps(args or {})}) }}; }} catch (error) {{ return {{ ok: false, "
            "error: typeof error === 'string' ? error : JSON.stringify(error) }; } })()"
        )
        return self.evaluate(expression)


class StateStream:
    """Every dictation state Scribe publishes, in order, from its state server
    (`/v1/events`, docs/integrations/dictation-state-contract.md). Unlike
    polling status.json it cannot miss a short-lived state, so "nothing
    started" is checked against the full sequence."""

    def __init__(self, pid: int) -> None:
        self.events: list[tuple[float, str]] = []
        self.error: str | None = None
        discovery = Path(os.environ.get("USERPROFILE", "")) / ".scribe" / "control.dev.json"

        def current():
            try:
                data = json.loads(discovery.read_text(encoding="utf-8"))
            except (OSError, ValueError):
                return None
            return data if data.get("pid") == pid else None

        info = wait_until(f"the state server's discovery file {discovery}", current, 30, 0.2)
        parts = urllib.parse.urlparse(info["baseUrl"])
        self.sock = socket.create_connection((parts.hostname, parts.port), timeout=10)
        self.sock.sendall(
            (
                f"GET {info['endpoints']['events']} HTTP/1.1\r\nHost: {parts.netloc}\r\n"
                f"Authorization: Bearer {info['readToken']}\r\nAccept: text/event-stream\r\n\r\n"
            ).encode()
        )
        self.sock.settimeout(None)
        threading.Thread(target=self._read, daemon=True).start()
        wait_until("the state stream's first snapshot", lambda: self.events or self.error, 10)
        check(not self.error, f"The state stream failed: {self.error}")

    def _read(self) -> None:
        buffer = b""
        event = None
        try:
            while True:
                chunk = self.sock.recv(4096)
                if not chunk:
                    self.error = "the state server closed the stream"
                    return
                buffer += chunk
                while b"\n" in buffer:
                    raw, buffer = buffer.split(b"\n", 1)
                    line = raw.decode("utf-8", "replace").rstrip("\r")
                    if line.startswith("HTTP/") and " 200 " not in line + " ":
                        self.error = line
                        return
                    if line.startswith("event:"):
                        event = line[6:].strip()
                    elif line.startswith("data:") and event == "state":
                        self.events.append((time.monotonic(), json.loads(line[5:])["status"]))
                    elif not line:
                        event = None
        except OSError as error:
            if self.sock is not None:
                self.error = str(error)

    def mark(self) -> int:
        return len(self.events)

    def since(self, mark: int) -> list[str]:
        return [state for _, state in self.events[mark:]]

    def close(self) -> None:
        sock, self.sock = self.sock, None
        if sock:
            sock.close()


# --------------------------------------------------------------------------
# The app
# --------------------------------------------------------------------------


class Scribe:
    def __init__(self, exe: Path, clip_path: Path, out: Path, debug_port: int) -> None:
        self.exe = exe
        self.clip_path = clip_path
        self.out = out
        self.process: subprocess.Popen | None = None
        self.monitor: SpeechProcessMonitor | None = None
        self.debug_port = debug_port

    def self_test(self, clip: Path) -> dict:
        """The release smoke test's mode on a fresh profile: downloads the
        default model through the verified path and transcribes a clip."""
        result_path = self.out / "self-test.json"
        process = subprocess.run([str(self.exe), "--self-test-transcribe", str(clip), str(result_path)], timeout=900)
        check(result_path.exists(), f"The self-test exited with {process.returncode} and wrote no result")
        result = json.loads(result_path.read_text(encoding="utf-8"))
        print(f"Self-test: model {result.get('modelId')}, {result.get('latencyMs')} ms: {result.get('text')}")
        check(result.get("ok") and process.returncode == 0, f"The self-test failed: {result.get('error')}")
        check_words(result["text"], JFK_WORDS, "The self-test transcript")
        return result

    def own_folder(self) -> list[str]:
        """The native shell's arguments for its data folder (it refuses to
        start without one); none for the Tauri app."""
        return ["--no-dialog", "--data-dir", str(NATIVE)] if NATIVE else []

    def launch(self) -> None:
        env = dict(os.environ, SCRIBE_E2E_AUDIO_WAV=str(self.clip_path))
        # The native shell registers global hotkeys only when asked.
        self.process = subprocess.Popen([str(self.exe), *self.own_folder(), *(["--hotkeys"] if NATIVE else [])], env=env)
        pid = self.process.pid
        if self.monitor is not None:
            self.monitor.parent = pid
        wait_until("Scribe to start", lambda: (read_status() or {}).get("pid") == pid, 120)
        wait_until("Scribe to finish setup", lambda: TEST_AUDIO_ON_LOG in log_text(), 60)

    def main_window(self) -> int | None:
        for hwnd in top_windows(self.process.pid):
            if window_title(hwnd) == "Scribe Dev":
                return hwnd
        return None

    def alive(self) -> bool:
        return self.process is not None and self.process.poll() is None

    def second_copy(self, *args: str) -> tuple[int, float]:
        """Starts Scribe again, the way a user, the sign-in entry or a desktop
        shortcut does: the running copy gets the command line and this one
        exits. Returns its exit code and how long it ran."""
        started = time.monotonic()
        result = subprocess.run([str(self.exe), *self.own_folder(), *args], timeout=60)
        return result.returncode, time.monotonic() - started

    def stop(self) -> None:
        if self.alive():
            self.process.kill()
            self.process.wait(30)


def status() -> str | None:
    return (read_status() or {}).get("status")


# Processes that hold a speech model: the resident engines and whisper-cli.
SPEECH_ENGINES = ("whisper-server.exe", "scribe-parakeet.exe", "whisper-cli.exe")


class PROCESSENTRY32W(ctypes.Structure):
    _fields_ = [
        ("dwSize", wintypes.DWORD),
        ("cntUsage", wintypes.DWORD),
        ("th32ProcessID", wintypes.DWORD),
        ("th32DefaultHeapID", ULONG_PTR),
        ("th32ModuleID", wintypes.DWORD),
        ("cntThreads", wintypes.DWORD),
        ("th32ParentProcessID", wintypes.DWORD),
        ("pcPriClassBase", wintypes.LONG),
        ("dwFlags", wintypes.DWORD),
        ("szExeFile", wintypes.WCHAR * 260),
    ]


def speech_processes() -> list[dict]:
    """Every running speech engine process on the machine, with its parent
    (a Toolhelp snapshot: fast enough to poll)."""
    return processes_named(SPEECH_ENGINES)


def processes_named(names: tuple[str, ...]) -> list[dict]:
    """Every running process whose executable is one of `names` (lower case),
    with its parent."""
    snapshot = kernel32.CreateToolhelp32Snapshot(0x2, 0)  # TH32CS_SNAPPROCESS
    if snapshot in (None, 0, -1, ctypes.c_void_p(-1).value):
        return []
    found = []
    try:
        entry = PROCESSENTRY32W()
        entry.dwSize = ctypes.sizeof(PROCESSENTRY32W)
        ok = kernel32.Process32FirstW(snapshot, ctypes.byref(entry))
        while ok:
            if entry.szExeFile.lower() in names:
                found.append(
                    {
                        "ProcessId": entry.th32ProcessID,
                        "ParentProcessId": entry.th32ParentProcessID,
                        "Name": entry.szExeFile,
                    }
                )
            ok = kernel32.Process32NextW(snapshot, ctypes.byref(entry))
    finally:
        kernel32.CloseHandle(snapshot)
    return found


class SpeechProcessMonitor:
    """Samples the speech engine processes Scribe owns for the whole run and
    remembers the most that were ever alive at once: two would mean two
    models in memory together."""

    def __init__(self) -> None:
        self.parent: int | None = None
        self.peak: list[dict] = []
        self._stop = threading.Event()
        self._thread = threading.Thread(target=self._sample, daemon=True)
        self._thread.start()

    def _sample(self) -> None:
        while not self._stop.is_set():
            if self.parent is not None:
                owned = [p for p in speech_processes() if p["ParentProcessId"] == self.parent]
                if len(owned) > len(self.peak):
                    self.peak = owned
            self._stop.wait(0.1)

    def stop(self) -> None:
        self._stop.set()
        self._thread.join(5)


def wait_idle(timeout: float = 60) -> None:
    wait_until("Scribe to be idle", lambda: status() in ("Idle", "Ready"), timeout)


def wait_recording() -> None:
    wait_until("the recording to start", lambda: status() == "Recording", 15)


def clips_finished() -> int:
    return log_text().count(CLIP_FINISHED_LOG)


def wait_clip_played(before: int) -> None:
    """Waits until the test input has played the whole clip into the recording."""
    wait_until("the clip to finish playing", lambda: clips_finished() > before, 60, 0.1)


def wait_new_transcript(previous: dict | None) -> dict:
    """The transcript is saved after its output step, so a new one in the
    database means the dictation is done."""
    previous_id = (previous or {}).get("id")

    def saved():
        current = last_transcript()
        return current if current and current["id"] != previous_id and current["text"] is not None else None

    transcript = wait_until("the transcript to be saved", saved, 120, 0.1)
    wait_idle()
    return transcript


# --------------------------------------------------------------------------
# Scenarios
# --------------------------------------------------------------------------


class Run:
    def __init__(self, args) -> None:
        self.out = Path(args.out)
        self.out.mkdir(parents=True, exist_ok=True)
        self.work = self.out / "work"
        self.work.mkdir(exist_ok=True)
        self.fixtures = Path(args.fixtures)
        self.clip_path = self.work / "current.wav"
        self.app = Scribe(Path(args.exe), self.clip_path, self.out, args.webview_debug_port)
        self.update_dir = Path(args.update_dir) if args.update_dir else None
        self.clipboard = Clipboard()
        self.ai = FakeLocalAi()
        self.results: list[tuple[str, bool, str, float]] = []
        self.targets: dict[str, Target] = {}
        self.clips: dict[str, Path] = {"jfk": self.fixtures / "jfk.wav"}
        self.monitor = SpeechProcessMonitor()
        self.app.monitor = self.monitor
        # The default-style hotkey group.
        self.keys = Keyboard()
        self.commands: AppCommands | None = None
        self.states: StateStream | None = None
        self.hotkey_status: dict = {}
        self.bindings: dict[str, dict] = {}
        self.test_hotkeys: dict | None = None
        self.state_mark = 0

    # -- setup -------------------------------------------------------------

    def make_clips(self) -> None:
        manifest = []
        for name, text in CLIPS.items():
            path = self.work / f"{name}.wav"
            self.clips[name] = path
            manifest.append({"text": text, "path": str(path)})
        manifest_path = self.work / "clips.json"
        manifest_path.write_text(json.dumps(manifest), encoding="utf-8")
        subprocess.run(
            [
                "powershell.exe",
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                str(HERE / "speak.ps1"),
                "-Manifest",
                str(manifest_path),
            ],
            check=True,
            timeout=300,
        )

    def use_clip(self, name: str) -> None:
        shutil.copyfile(self.clips[name], self.clip_path)

    def shot(self, name: str) -> None:
        try:
            screenshot(self.out / "screenshots" / f"{name}.png")
        except Exception as error:  # a screenshot must never fail a check
            print(f"Screenshot {name} failed: {error}")

    def setup(self) -> None:
        self.make_clips()
        self.use_clip("jfk")
        if NATIVE:
            # No self-test mode in the native shell: the speech model comes
            # from SCRIBE_MODEL_DIR (as the native dictation proof's), and a
            # first start writes the settings the patch below changes.
            self.app.launch()
            self.app.stop()
        else:
            self.app.self_test(self.clips["jfk"])
        patch_settings(
            {
                "hotkeys": {action: chord for action, (chord, _) in HOTKEYS.items()},
                "autoUpdateCheckEnabled": False,
                "autoInstallUpdates": False,
                "launchAtStartup": False,
                "notificationsEnabled": False,
                "soundsEnabled": False,
                "minimizeToTray": True,
                "showFloatingPill": True,
                "silenceAutoStopEnabled": False,
                "outputMode": "auto_paste",
                "pasteMethod": "clipboard_paste",
                "notesAnalysisEnabled": True,
                "notesAnalysisEndpoint": self.ai.endpoint,
                "notesAnalysisModel": "e2e-upper",
            }
        )
        self.app.launch()
        failures = re.findall(r"Hotkey registration failed.*", log_text())
        check(not failures, f"Test hotkeys failed to register: {failures}")
        self.dashboard = wait_until("the dashboard window", self.app.main_window, 30)
        wait_until("the dashboard to show", lambda: user32.IsWindowVisible(self.dashboard), 30)
        self.shot("dashboard")
        self.targets["A"] = Target("A", self.work, 20)
        self.targets["B"] = Target("B", self.work, 520)
        self.targets["Slow"] = Target("Slow", self.work, 20, top=300, paste_delay_ms=SLOW_APP_PASTE_DELAY_MS)
        self.targets["Deaf"] = Target("Deaf", self.work, 520, top=300, paste_delay_ms=-1)

    # -- building blocks ---------------------------------------------------

    def prepare(self, target: Target, sentinel: str, text: str = "") -> int:
        """Focuses `target` with `text` in its box and `sentinel` on the
        clipboard; returns the clipboard sequence number afterwards."""
        if status() in BUSY:
            press("discardDictation")
        wait_idle()
        target.focus()
        target.set_text(text)
        self.clipboard.write(sentinel)
        check(self.clipboard.read() == sentinel, "Could not set the clipboard")
        return Clipboard.sequence()

    def patch_settings(self, patch: dict) -> None:
        """Changes settings while Scribe runs, through the app's own
        patch_settings command, as its Settings page does. A write straight
        to the database goes around the app: it takes none of the app's
        settings lock, so it can interleave with the app's own writes of the
        same settings (the pill saves its position during dictations), and
        no window hears of it, so each keeps its old copy. Twice the switch
        back to clipboard paste after "Typed insertion" did not hold, every
        later dictation was typed, and the tail of one landed in the next
        scenario's box. Through the app, the write is serialized with the
        app's own and announced to every window, and what it stored is
        checked. The native shell has no page to call it through, and a
        stopped app has no writer to race: those write the database."""
        if NATIVE or not self.app.alive():
            patch_settings(patch)
            return
        commands = self.commands or AppCommands(self.app.debug_port)
        try:
            stored = commands.invoke("patch_settings", {"patch": patch})
        finally:
            if commands is not self.commands:
                commands.close()
        changed = {name: stored.get(name) for name in patch}
        check(changed == patch, f"The app stored {changed}, not {patch}")

    def toggle_dictation(self, clip: str, while_recording=None) -> dict:
        self.use_clip(clip)
        previous, played = last_transcript(), clips_finished()
        press("toggleDictation")
        wait_recording()
        if while_recording:
            while_recording()
        wait_clip_played(played)
        press("toggleDictation")
        return wait_new_transcript(previous)

    # -- scenarios ---------------------------------------------------------

    def close_to_tray(self) -> None:
        window = self.dashboard
        user32.PostMessageW(window, WM_CLOSE, 0, 0)
        wait_until("the dashboard to hide", lambda: not user32.IsWindowVisible(window), 10)
        stays("Scribe to keep running in the tray", self.app.alive, 2)
        check(user32.IsWindow(window), "Closing the dashboard destroyed it instead of hiding it")

    def launch_at_startup_entry(self) -> None:
        """Switching "Launch at startup" on writes this copy's own sign-in entry (a release-built
        Scribe Dev writes `Scribe Dev`, never `Scribe`), quoted and starting Scribe
        in the tray, and switching it off removes it again."""
        run_key = r"Software\Microsoft\Windows\CurrentVersion\Run"

        def value(name: str) -> str | None:
            try:
                with winreg.OpenKey(winreg.HKEY_CURRENT_USER, run_key) as key:
                    return winreg.QueryValueEx(key, name)[0]
            except FileNotFoundError:
                return None

        check(value("Scribe Dev") is None, f"A Scribe Dev entry is already there: {value('Scribe Dev')}")
        # The page's commands, as the Hotkeys scenarios reach them (they connect later).
        commands = self.commands or AppCommands(self.app.debug_port)
        try:
            commands.invoke("patch_settings", {"patch": {"launchAtStartup": True}})
            wait_until("the Scribe Dev sign-in entry", lambda: value("Scribe Dev") is not None, 10)
            check(
                (value("Scribe Dev") or "").lower() == f'"{self.app.exe}" --minimized'.lower(),
                f"The sign-in entry is {value('Scribe Dev')!r}, not the quoted path and --minimized",
            )
            check(value("Scribe") is None, "Scribe Dev wrote the stable Scribe entry")
        finally:
            commands.invoke("patch_settings", {"patch": {"launchAtStartup": False}})
            if commands is not self.commands:
                commands.close()
        wait_until("the Scribe Dev sign-in entry to go", lambda: value("Scribe Dev") is None, 10)

    def plugin_sign_in_entry_is_migrated(self) -> None:
        """An entry the autostart plugin wrote (the program unquoted, then
        `--minimized`, and the 12-byte "on" value in Windows' Startup apps list)
        is switched off by removing only the Run value, and switched on again as
        the quoted form (docs/NATIVE-PHASE2.md, step 3)."""
        run_key = r"Software\Microsoft\Windows\CurrentVersion\Run"
        approved_key = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"
        on = bytes([2] + [0] * 11)

        def read(key_path: str, name: str):
            try:
                with winreg.OpenKey(winreg.HKEY_CURRENT_USER, key_path) as key:
                    return winreg.QueryValueEx(key, name)[0]
            except FileNotFoundError:
                return None

        def cleanup() -> None:
            for key_path in (run_key, approved_key):
                try:
                    with winreg.OpenKey(winreg.HKEY_CURRENT_USER, key_path, 0, winreg.KEY_SET_VALUE) as key:
                        winreg.DeleteValue(key, "Scribe Dev")
                except FileNotFoundError:
                    pass

        check(read(run_key, "Scribe Dev") is None, "A Scribe Dev entry is already there")
        commands = self.commands or AppCommands(self.app.debug_port)
        try:
            # The setting is on, as it was when the plugin's entry was written;
            # then the entry is put back in the plugin's form.
            commands.invoke("patch_settings", {"patch": {"launchAtStartup": True}})
            wait_until("the entry to be written", lambda: read(run_key, "Scribe Dev") is not None, 10)
            with winreg.CreateKey(winreg.HKEY_CURRENT_USER, run_key) as key:
                winreg.SetValueEx(key, "Scribe Dev", 0, winreg.REG_SZ, f"{self.app.exe} --minimized")
            with winreg.CreateKey(winreg.HKEY_CURRENT_USER, approved_key) as key:
                winreg.SetValueEx(key, "Scribe Dev", 0, winreg.REG_BINARY, on)
            commands.invoke("patch_settings", {"patch": {"launchAtStartup": False}})
            wait_until("the plugin's entry to be removed", lambda: read(run_key, "Scribe Dev") is None, 10)
            check(read(approved_key, "Scribe Dev") == on, "Switching off changed Windows' Startup apps value")
            commands.invoke("patch_settings", {"patch": {"launchAtStartup": True}})
            wait_until("the entry to be written again", lambda: read(run_key, "Scribe Dev") is not None, 10)
            check(
                (read(run_key, "Scribe Dev") or "").lower() == f'"{self.app.exe}" --minimized'.lower(),
                f"The entry is {read(run_key, 'Scribe Dev')!r}, not the quoted form",
            )
            check(read(approved_key, "Scribe Dev") == on, "Switching on left Windows' Startup apps value off")
        finally:
            commands.invoke("patch_settings", {"patch": {"launchAtStartup": False}})
            if commands is not self.commands:
                commands.close()
            cleanup()

    def notify_and_link_commands(self) -> None:
        """The window's `notify` command shows a system notification through
        `scribe_desktop::notify` (the log line is written once Windows has taken
        the toast), and `open_link` refuses everything but `https` links
        (docs/NATIVE-PHASE2.md, step 5)."""
        title = "Scribe E2E notification"
        # The e2e build runs from `target\release`, so Windows gets it as PowerShell's.
        shown = f'Showed the "{title}" notification as PowerShell'
        before = len(log_lines(shown))
        commands = self.commands or AppCommands(self.app.debug_port)
        try:
            commands.invoke("notify", {"title": title, "body": "A test notification from the end-to-end run."})
            wait_until("the notification to be shown", lambda: len(log_lines(shown)) > before, 15)
            check(not log_lines(f'Could not show the "{title}" notification'), "Windows refused the notification")
            for link in [
                "file:///C:/Windows/System32/calc.exe",
                "http://example.com",
                "javascript:alert(1)",
                r"C:\Windows\System32\calc.exe",
                "https://",
            ]:
                try:
                    commands.invoke("open_link", {"url": link})
                except CheckFailed as error:
                    check("invalid_url" in str(error), f"open_link refused {link!r} for another reason: {error}")
                else:
                    raise CheckFailed(f"open_link opened {link!r}")
        finally:
            if commands is not self.commands:
                commands.close()

    def windows_is_not_paused(self) -> None:
        """Scribe for macOS and Linux is paused (app/src-tauri/src/platform_pause.rs),
        never Windows: the real dashboard here shows no paused notice, the
        backend says none is pending, General > Updates is the usual card with
        its check, and the update check answers as this build always has."""
        commands = self.commands or AppCommands(self.app.debug_port)
        # textContent: the window may be hidden in the tray by now.
        page_text = "document.body.textContent"
        try:
            check(
                commands.invoke("platform_paused_notice_pending") is False,
                "Windows says the macOS and Linux paused notice is pending",
            )
            # The dashboard rendered: its sidebar lists the pages.
            text = wait_until(
                "the dashboard to render its sidebar",
                lambda: (lambda t: t if t and "Models & language" in t and "Hotkeys" in t else None)(
                    commands.evaluate(page_text)
                ),
                30,
                0.25,
            )
            check(
                "Scribe for macOS and Linux is paused" not in text,
                "the Windows dashboard shows the macOS and Linux paused notice",
            )
            # Open General, as a click on its sidebar item does.
            opened = commands.evaluate(
                "(() => { const item = [...document.querySelectorAll('button.nav-item')]"
                ".find((b) => b.textContent.trim() === 'General'); item?.click(); return !!item; })()"
            )
            check(opened is True, "the sidebar has no General item")
            text = wait_until(
                "General > Updates to show its Check for updates button",
                lambda: (lambda t: t if t and "Check for updates" in t else None)(commands.evaluate(page_text)),
                30,
                0.25,
            )
            check(
                "Updates are paused" not in text,
                "General > Updates on Windows says updates are paused",
            )
            # This build never checks (no test feed at this launch), and says
            # so with its own code, as it did before the pause.
            reply = commands.try_invoke("update_check", {"background": False}) or {}
            try:
                code = json.loads(reply.get("error") or "{}").get("code")
            except (ValueError, AttributeError):
                code = None
            check(
                reply.get("ok") is False and code == "update_checks_off",
                f"the update check did not answer update_checks_off: {reply}",
            )
        finally:
            if commands is not self.commands:
                commands.close()

    def open_logs_folder_shows_a_window(self) -> None:
        """"Open logs folder" hands the folder to Windows (`ShellExecuteExW`,
        through `scribe_desktop::open`), which shows it in a File Explorer window;
        the job closes that window again."""
        folder = LOG_DIR.name
        check(not file_explorer_windows(folder), f"A File Explorer window titled {folder!r} is already open")
        commands = self.commands or AppCommands(self.app.debug_port)
        try:
            commands.invoke("open_logs_folder")
            try:
                opened = wait_until(
                    "a File Explorer window of the log folder", lambda: explorer_window_titles(folder), 30
                )
                print(f"Matched File Explorer window title: {opened[0][2]!r}")
            except CheckFailed as error:
                windows = [f"{kind!r} {title!r}" for _, kind, title in visible_windows()]
                explorers = [process["ProcessId"] for process in processes_named(("explorer.exe",))]
                raise CheckFailed(f"{error}; explorer.exe processes {explorers}; visible windows {windows}") from error
        finally:
            if commands is not self.commands:
                commands.close()
            for window in file_explorer_windows(folder):
                user32.PostMessageW(window, WM_CLOSE, 0, 0)
        check(opened, "No File Explorer window of the log folder opened")
        wait_until("the File Explorer window to close", lambda: not file_explorer_windows(folder), 15)

    def installed_copy_sends_as_the_app(self) -> None:
        """A copy that is not in a `target\\release` folder, with a Start menu
        shortcut carrying its identifier (what the installer makes), sends its
        notifications as the app, not as PowerShell, and Windows keeps them in
        its notification history for that identifier. A sender Windows has no
        shortcut for would be dropped without an error, so the history is the
        proof. Needs the app to be stopped first (one copy at a time)."""
        check(not self.app.alive(), "the app must be stopped before the installed copy starts")
        installed = self.work / "installed"
        shutil.rmtree(installed, ignore_errors=True)
        installed.mkdir()
        exe = installed / self.app.exe.name
        shutil.copy2(self.app.exe, exe)
        programs = Path(os.environ["APPDATA"]) / "Microsoft" / "Windows" / "Start Menu" / "Programs"
        shortcut = programs / "Scribe Dev E2E.lnk"

        def powershell(script: str, *args: str) -> str:
            result = subprocess.run(
                ["powershell.exe", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass",
                 "-File", str(HERE / script), *args],
                capture_output=True, text=True, timeout=120,
            )
            check(result.returncode == 0, f"{script} failed: {result.stdout} {result.stderr}")
            return result.stdout.strip()

        def history() -> int:
            return int(powershell("toast_history.ps1", "-AppId", IDENTIFIER) or 0)

        title = "Scribe E2E installed copy"
        shown = f'Showed the "{title}" notification as {IDENTIFIER}'
        copy = Scribe(exe, self.clip_path, self.out, self.app.debug_port)
        commands = None
        try:
            powershell("start_menu_shortcut.ps1", "-Path", str(shortcut), "-Target", str(exe), "-AppId", IDENTIFIER)
            powershell("toast_history.ps1", "-AppId", IDENTIFIER, "-Clear")
            check(history() == 0, "the notification history was not empty before the toast")
            before = len(log_lines(shown))
            copy.launch()
            commands = AppCommands(copy.debug_port)
            commands.invoke("notify", {"title": title, "body": "A toast from a copy outside target."})
            wait_until("the installed copy to show its notification", lambda: len(log_lines(shown)) > before, 15)
            count = wait_until("the toast in Windows' notification history", lambda: history() or None, 20)
            print(f"{count} toast(s) in the history of {IDENTIFIER}")
        finally:
            if commands is not None:
                commands.close()
            copy.stop()
            powershell("toast_history.ps1", "-AppId", IDENTIFIER, "-Clear")
            shortcut.unlink(missing_ok=True)
            shutil.rmtree(installed, ignore_errors=True)

    def toggle_paste_restores_clipboard(self) -> None:
        target = self.targets["A"]
        sentinel = "clipboard before toggle"
        self.prepare(target, sentinel)
        transcript = self.toggle_dictation("jfk", lambda: self.shot("pill-recording"))
        self.shot("after-toggle")
        check_words(transcript["text"], JFK_WORDS, "The transcript")
        wait_until("the transcript in the focused box", lambda: target.text.strip() == transcript["text"].strip(), 5)
        wait_until("the clipboard to be restored", lambda: self.clipboard.read() == sentinel, 5)
        check(transcript["output_mode"] == "auto_paste", f"Saved with output mode {transcript['output_mode']}")

    def copies_running(self) -> list[int]:
        return [p["ProcessId"] for p in processes_named((self.app.exe.name.lower(),))]

    def windows_are_per_monitor_dpi_aware(self) -> None:
        """Every window of the process is per-monitor DPI aware (V2), so none is
        scaled up blurry on a scaled display: Tauri's window library asks for it
        when its event loop starts, and the single-copy guard's hidden window
        (created earlier, in `run()`) must not decide otherwise. A hosted runner
        has no scaled display to see the blur on, so the awareness is read."""
        per_monitor_v2 = ctypes.c_void_p(-4)
        user32.GetWindowDpiAwarenessContext.argtypes = [wintypes.HWND]
        user32.GetWindowDpiAwarenessContext.restype = ctypes.c_void_p
        user32.AreDpiAwarenessContextsEqual.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
        user32.AreDpiAwarenessContextsEqual.restype = wintypes.BOOL
        if NATIVE:
            # The native shell has no single-copy plugin window: every
            # top-level window of its process is read (the dashboard, the
            # pill, the tray's and winit's own hidden windows).
            windows = top_windows(window_pid(self.dashboard))
            check(len(windows) >= 2, f"the native shell has {len(windows)} top-level window(s), not the dashboard and its helpers")
            for hwnd in windows:
                awareness = user32.GetWindowDpiAwarenessContext(hwnd)
                check(
                    bool(user32.AreDpiAwarenessContextsEqual(awareness, per_monitor_v2)),
                    f"window {hwnd} ('{window_title(hwnd)}') is not per-monitor DPI aware (V2): its awareness context is {awareness}",
                )
            print(f"all {len(windows)} top-level windows: per-monitor DPI aware (V2)")
            return
        user32.FindWindowW.argtypes = [wintypes.LPCWSTR, wintypes.LPCWSTR]
        user32.FindWindowW.restype = wintypes.HWND
        guard = user32.FindWindowW("com.natkins.scribe.dev-sic", "com.natkins.scribe.dev-siw")
        check(bool(guard), "the single-copy guard's window is not there under the plugin's name")
        for name, hwnd in [("the dashboard", self.dashboard), ("the single-copy guard's window", guard)]:
            awareness = user32.GetWindowDpiAwarenessContext(hwnd)
            check(
                bool(user32.AreDpiAwarenessContextsEqual(awareness, per_monitor_v2)),
                f"{name} is not per-monitor DPI aware (V2): its awareness context is {awareness}",
            )
            print(f"{name}: per-monitor DPI aware (V2)")

    def second_launch_brings_the_window_forward(self) -> None:
        """The guard (scribe_desktop::instance): starting Scribe again while
        it sits in the tray shows its main window, and the new copy exits at
        once, leaving the one process."""
        window = self.dashboard
        check(not user32.IsWindowVisible(window), "the dashboard should be hidden in the tray")
        code, seconds = self.app.second_copy()
        print(f"The second copy exited with {code} after {seconds:.2f} s")
        check(code == 0, f"The second copy exited with {code}")
        check(seconds < 5, f"The second copy took {seconds:.1f} s to hand over and exit")
        wait_until("the dashboard to come forward", lambda: user32.IsWindowVisible(window), 10)
        check(log_lines("Second instance launch detected"), "the running copy never logged the second launch")
        stays("one Scribe process", lambda: self.copies_running() == [self.app.process.pid], 1)
        self.close_to_tray()

    def second_launch_toggles_dictation(self) -> None:
        """`Scribe Dev.exe toggle` reaches the running copy, which starts the
        dictation (the same code as the hotkey), and a second one ends it."""
        target = self.targets["A"]
        sentinel = "clipboard before second-copy toggle"
        self.prepare(target, sentinel)
        self.use_clip("jfk")
        previous, played = last_transcript(), clips_finished()
        code, seconds = self.app.second_copy("toggle")
        check(code == 0, f"The second copy exited with {code}")
        check(seconds < 5, f"The second copy took {seconds:.1f} s to hand over and exit")
        wait_recording()
        wait_clip_played(played)
        code, _ = self.app.second_copy("toggle")
        check(code == 0, f"The second copy exited with {code}")
        transcript = wait_new_transcript(previous)
        check_words(transcript["text"], JFK_WORDS, "The transcript")
        wait_until("the transcript in the focused box", lambda: target.text.strip() == transcript["text"].strip(), 5)
        check(log_lines("Running Toggle from the command line"), "the running copy never logged the toggle")
        check(self.copies_running() == [self.app.process.pid], "a second copy was left running")

    def hold_to_talk(self) -> None:
        target = self.targets["A"]
        sentinel = "clipboard before hold"
        self.prepare(target, sentinel)
        self.use_clip("hold")
        previous, played = last_transcript(), clips_finished()
        chord_down("holdToTalk")
        try:
            wait_recording()
            wait_clip_played(played)
            check(status() == "Recording", "Recording stopped while the keys were still held")
        finally:
            chord_up("holdToTalk")
        transcript = wait_new_transcript(previous)
        check_words(transcript["text"], key_words(CLIPS["hold"]), "The transcript")
        wait_until("the transcript in the focused box", lambda: target.text.strip() == transcript["text"].strip(), 5)
        wait_until("the clipboard to be restored", lambda: self.clipboard.read() == sentinel, 5)

    def slow_app_paste(self) -> None:
        """Issue #105: an app that reads the clipboard late must still get the
        dictation, never the clipboard Scribe puts back afterwards."""
        target = self.targets["Slow"]
        sentinel = "clipboard before the slow app"
        self.prepare(target, sentinel)
        transcript = self.toggle_dictation("slow_app")
        check_words(transcript["text"], key_words(CLIPS["slow_app"]), "The transcript")
        pasted = wait_until("the slow app to paste something", lambda: target.text.strip(), 15)
        check(pasted != sentinel, "The slow app pasted the old clipboard instead of the dictation")
        check(pasted == transcript["text"].strip(), f"The slow app pasted {pasted!r}")
        wait_until("the clipboard to be restored", lambda: self.clipboard.read() == sentinel, 10)
        check("Paste clipboard: Read" in log_text(), "Scribe did not see the slow app read the clipboard")

    def ignored_paste(self) -> None:
        """An app that never reads the clipboard on Ctrl+V took nothing, so
        Scribe must not say it pasted: the text stays on the clipboard, still
        marked private, and the user is told."""
        self.prepare(self.targets["Deaf"], "clipboard before an ignored paste")
        self.not_taken(self.targets["Deaf"], "ignored_paste")

    def not_taken(self, target: Target, clip: str) -> None:
        """Dictates into an app that ignores the paste."""
        notified = notification_log(NOT_PASTED_TITLE)
        before, mark = len(log_lines(notified)), log_mark()
        transcript = self.toggle_dictation(clip)
        check_words(transcript["text"], key_words(CLIPS[clip]), "The transcript")
        check("Pasted transcript" not in log_since(mark), "Scribe said it pasted into an app that took nothing")
        wait_until("the \"didn't paste\" notification", lambda: len(log_lines(notified)) > before, 15)
        wait_until("the transcript on the clipboard", lambda: self.clipboard.read() == transcript["text"], 5)
        check(Clipboard.private(), "The text left on the clipboard is not marked private")
        stays("the text to stay on the clipboard", lambda: self.clipboard.read() == transcript["text"])
        check(target.text == "", f"The app that ignores the paste holds {target.text!r}")

    def clipboard_reader_running(self) -> None:
        """Another program reads every clipboard change at once. Its read must
        not count as the paste: a slow app still gets the dictation, never the
        clipboard from before, and an app that ignores the paste is still told
        apart."""
        self.slow_paste_with_a_reader(0)
        reader = ClipboardReader(self.work, 0)
        try:
            self.prepare(self.targets["Deaf"], "clipboard before an ignored paste with a reader")
            self.not_taken(self.targets["Deaf"], "ignored_paste")
        finally:
            reader.close()

    def persistent_clipboard_reader_running(self) -> None:
        """The same program asking again until it gets the text, so its read
        lands after the keystroke and before the slow app's."""
        self.slow_paste_with_a_reader(20)

    def slow_paste_with_a_reader(self, retries: int) -> None:
        reader = ClipboardReader(self.work, retries)
        try:
            target = self.targets["Slow"]
            sentinel = f"clipboard before a paste with a reader ({retries})"
            self.prepare(target, sentinel)
            transcript = self.toggle_dictation("watched_clipboard")
            check_words(transcript["text"], key_words(CLIPS["watched_clipboard"]), "The transcript")
            pasted = wait_until("the slow app to paste something", lambda: target.text.strip(), 15)
            check(pasted != sentinel, "The slow app pasted the old clipboard instead of the dictation")
            check(pasted == transcript["text"].strip(), f"The slow app pasted {pasted!r}")
            wait_until("the clipboard to be restored", lambda: self.clipboard.read() == sentinel, 10)
        finally:
            reader.close()

    def clipboard_held_by_another_program(self) -> None:
        """Another program keeps the clipboard open while a dictation ends, so
        Scribe cannot read what is on it: the text still arrives, and the
        clipboard is left alone instead of being cleared and called restored."""
        target = self.targets["A"]
        sentinel = "clipboard another program holds"
        self.prepare(target, sentinel)
        transcript = self.dictate_with_the_clipboard_held()
        check_words(transcript["text"], key_words(CLIPS["held_clipboard"]), "The transcript")
        wait_until("the transcript in the focused box", lambda: target.text.strip() == transcript["text"].strip(), 5)
        left = self.clipboard.read()
        check(left == sentinel, f"The clipboard now holds {left!r}")

    def dictate_with_the_clipboard_held(self) -> dict:
        release = threading.Event()
        holding: list[threading.Thread] = []
        try:
            return self.toggle_dictation("held_clipboard", lambda: holding.append(self.clipboard.hold(release)))
        finally:
            release.set()
            for thread in holding:
                thread.join(10)

    def failures_are_told_with_the_window_closed(self) -> None:
        """With Scribe's window closed its own notices cannot be seen, so a
        dictation that could not be copied and a Transform with nothing
        selected each raise a Windows notification."""
        user32.PostMessageW(self.dashboard, WM_CLOSE, 0, 0)
        wait_until("the dashboard to go", lambda: not user32.IsWindowVisible(self.dashboard), 10)
        target = self.targets["A"]
        copy_failed = notification_log("Scribe couldn't copy")
        transform_failed = notification_log("Scribe couldn't transform the text")
        copies, transforms = len(log_lines(copy_failed)), len(log_lines(transform_failed))
        try:
            self.patch_settings({"outputMode": "copy_clipboard"})
            self.prepare(target, "clipboard before a copy that fails")
            self.dictate_with_the_clipboard_held()
            self.prepare(target, "clipboard before a transform of nothing")
            press("transformSelection")
            missing = []
            for what, marker, before in [
                ("the failed copy", copy_failed, copies),
                ("the failed Transform", transform_failed, transforms),
            ]:
                try:
                    wait_until(what, lambda: len(log_lines(marker)) > before, 10)
                except CheckFailed:
                    missing.append(what)
            check(not missing, f"No Windows notification about {' and '.join(missing)}")
        finally:
            self.patch_settings({"outputMode": "auto_paste"})
            press("openDashboard")
            self.dashboard = wait_until("the dashboard window", self.app.main_window, 30)
            wait_until("the dashboard to show", lambda: user32.IsWindowVisible(self.dashboard), 30)
            target.focus()

    def another_window_of_the_same_app(self) -> None:
        """The user stops in one window and moves to a second window of the
        same app before the paste: nothing is pasted there, the text is
        copied and they are told."""
        app = Target("Windows", self.work, 20, top=560, more_windows=True)
        try:
            notified = notification_log(NOT_PASTED_TITLE)
            before = len(log_lines(notified))
            self.prepare(app, "clipboard before a second window")
            transcript = self.dictate_then_switch("second_window", app, app.second)
            stays(
                "nothing pasted into either window",
                lambda: app.text == "" and app.second.text == "",
                seen=lambda: (app.text, app.second.text),
            )
            wait_until("the transcript on the clipboard", lambda: self.clipboard.read() == transcript["text"], 5)
            check(Clipboard.private(), "The text left on the clipboard is not marked private")
            wait_until("the \"didn't paste\" notification", lambda: len(log_lines(notified)) > before, 15)
        finally:
            app.close()

    def dialog_of_the_same_window(self) -> None:
        """A dialog that belongs to the window the dictation stopped in still
        takes the text."""
        app = Target("Dialogs", self.work, 20, top=560, more_windows=True)
        try:
            sentinel = "clipboard before a dialog"
            self.prepare(app, sentinel)
            transcript = self.dictate_then_switch("owned_dialog", app, app.dialog)
            wait_until(
                "the transcript in the dialog", lambda: app.dialog.text.strip() == transcript["text"].strip(), 5
            )
            wait_until("the clipboard to be restored", lambda: self.clipboard.read() == sentinel, 5)
        finally:
            app.close()

    def dictate_then_switch(self, clip: str, stopped_in: Target, other: Target) -> dict:
        """Stops a dictation in one window and moves to another before the
        paste, which waits at its gate until the move is made."""
        gated_before = len(log_lines(PASTE_GATE_LOG))
        self.use_clip(clip)
        previous, played = last_transcript(), clips_finished()
        gate = Path(f"{self.clip_path}.paste-gate")
        gate.write_text("", encoding="utf-8")
        try:
            press("toggleDictation")
            wait_recording()
            wait_clip_played(played)
            press("toggleDictation")
            wait_until(
                "the paste to wait at its gate",
                lambda: len(log_lines(PASTE_GATE_LOG)) > gated_before,
                120,
                0.1,
            )
            check(stopped_in.has_focus(), "The window the dictation stopped in lost the focus before the switch")
            other.focus()
        finally:
            gate.unlink(missing_ok=True)
        transcript = wait_new_transcript(previous)
        check_words(transcript["text"], key_words(CLIPS[clip]), "The transcript")
        return transcript

    def save_only(self) -> None:
        self.patch_settings({"outputMode": "save_only"})
        target = self.targets["A"]
        sentinel = "clipboard before save only"
        sequence = self.prepare(target, sentinel)
        count = transcript_count()
        transcript = self.toggle_dictation("save_only")
        check_words(transcript["text"], key_words(CLIPS["save_only"]), "The transcript")
        check(transcript["output_mode"] == "save_only", f"Saved with output mode {transcript['output_mode']}")
        check(transcript_count() == count + 1, "The dictation was not added to History")
        stays("nothing pasted", lambda: target.text == "")
        check(self.clipboard.read() == sentinel, "Save Only changed the clipboard")
        check(Clipboard.sequence() == sequence, "Save Only touched the clipboard")

    def copy_clipboard(self) -> None:
        self.patch_settings({"outputMode": "copy_clipboard"})
        target = self.targets["A"]
        self.prepare(target, "clipboard before copy")
        transcript = self.toggle_dictation("copy_clipboard")
        check_words(transcript["text"], key_words(CLIPS["copy_clipboard"]), "The transcript")
        wait_until("the transcript on the clipboard", lambda: self.clipboard.read() == transcript["text"], 5)
        stays("nothing pasted", lambda: target.text == "")

    def copy_and_paste(self) -> None:
        self.patch_settings({"outputMode": "copy_and_paste"})
        target = self.targets["A"]
        self.prepare(target, "clipboard before copy and paste")
        transcript = self.toggle_dictation("copy_and_paste")
        check_words(transcript["text"], key_words(CLIPS["copy_and_paste"]), "The transcript")
        wait_until("the transcript in the focused box", lambda: target.text.strip() == transcript["text"].strip(), 5)
        stays("the transcript to stay on the clipboard", lambda: self.clipboard.read() == transcript["text"])

    def direct_insert(self) -> None:
        self.patch_settings({"outputMode": "auto_paste", "pasteMethod": "direct_insert"})
        try:
            target = self.targets["A"]
            sentinel = "clipboard before typing"
            sequence = self.prepare(target, sentinel)
            transcript = self.toggle_dictation("direct_insert")
            check_words(transcript["text"], key_words(CLIPS["direct_insert"]), "The transcript")
            check(transcript["paste_method"] == "direct_insert", f"Saved with paste method {transcript['paste_method']}")
            wait_until(
                "the typed transcript in the focused box", lambda: target.text.strip() == transcript["text"].strip(), 10
            )
            check(self.clipboard.read() == sentinel, "Typing the transcript changed the clipboard")
            check(Clipboard.sequence() == sequence, "Typing the transcript touched the clipboard")
        finally:
            # Every later scenario pastes through the clipboard, also after a failure here.
            self.patch_settings({"pasteMethod": "clipboard_paste"})

    def switch_apps(self) -> None:
        """The owner's case: a dictation started in one app, the user clicks
        into another while it records and stops there. The text is pasted
        into the app in front at the stop; the app it started in gets
        nothing."""
        start, other = self.targets["A"], self.targets["B"]
        sentinel = "clipboard before switching"
        other.focus()
        other.set_text("")
        self.prepare(start, sentinel)
        transcript = self.toggle_dictation("switch", other.focus)
        check_words(transcript["text"], key_words(CLIPS["switch"]), "The transcript")
        wait_until(
            "the transcript in the app in front at the stop",
            lambda: other.text.strip() == transcript["text"].strip(),
            5,
        )
        stays("nothing pasted into the app it started in", lambda: start.text == "")
        wait_until("the clipboard to be restored", lambda: self.clipboard.read() == sentinel, 5)
        self.last_switch = transcript

    def switch_after_stop(self) -> None:
        """Switching apps after the stop, while the last words transcribe:
        Scribe pastes nowhere and leaves the text on the clipboard with the
        "didn't paste" notification. The paste waits at its gate
        (`test_audio::wait_at_paste_gate`) until the switch is made, so the
        switch never races the transcription."""
        # A paste Scribe holds back raises the "didn't paste" notification
        # (always, whatever the notifications setting says), shown by
        # `scribe_desktop::notify`, which logs it once Windows has taken it.
        notified = notification_log(NOT_PASTED_TITLE)
        notified_before = len(log_lines(notified))
        stopped_in, other = self.targets["A"], self.targets["B"]
        other.focus()
        other.set_text("")
        self.prepare(stopped_in, "clipboard before switching after the stop")
        transcript = self.dictate_then_switch("switch_after_stop", stopped_in, other)
        wait_until("the transcript on the clipboard", lambda: self.clipboard.read() == transcript["text"], 5)
        stays(
            "nothing pasted into either app",
            lambda: stopped_in.text == "" and other.text == "",
        )
        wait_until("the \"didn't paste\" notification", lambda: len(log_lines(notified)) > notified_before, 15)
        check(not log_lines("Could not show the"), "Windows refused a notification")

    def pill_click_pastes_into_the_app(self) -> None:
        """A click on the pill stops the dictation, and the text goes to the
        app the user is in, even when the click made the pill Scribe's active
        window and other always-on-top windows (the other stand-ins, like a
        browser's picture-in-picture video) sit between the pill and that app
        in the Z-order: the stop takes the app the foreground hook saw last,
        never the next window down."""
        plain = Target("Plain", self.work, 20, top=560, topmost=False)
        try:
            others = {name: target for name, target in self.targets.items()}
            before = {name: target.text for name, target in others.items()}
            sentinel = "clipboard before a stop from the pill"
            self.prepare(plain, sentinel)
            self.use_clip("pill_stop")
            previous, played = last_transcript(), clips_finished()
            stops_before = len(log_lines("Recording stopped: session"))
            press("toggleDictation")
            wait_recording()
            pill = wait_until("the pill to show", self.pill_window, 10)
            wait_clip_played(played)
            click(*self.pill_center(pill))
            pill_in_front = user32.GetForegroundWindow() == pill
            print(f"The pill was the foreground window after the click: {pill_in_front}")
            transcript = wait_new_transcript(previous)
            check_words(transcript["text"], key_words(CLIPS["pill_stop"]), "The transcript")
            stops = log_lines("Recording stopped: session")[stops_before:]
            expected = f"pastes into window {hex(plain.form)} of process {window_pid(plain.form)}"
            check(
                len(stops) == 1 and expected in stops[0],
                f"The stop did not choose the app the user was in ({expected}): {stops}",
            )
            wait_until(
                "the transcript in the app the user is in",
                lambda: plain.text.strip() == transcript["text"].strip(),
                5,
            )
            stays(
                "nothing pasted into the always-on-top windows",
                lambda: all(target.text == before[name] for name, target in others.items()),
            )
            wait_until("the clipboard to be restored", lambda: self.clipboard.read() == sentinel, 5)
        finally:
            plain.close()

    def scribe_window_in_front_at_the_stop(self) -> None:
        """The user dictates into an app, brings Scribe's own window in front
        (as Alt+Tab to the dashboard would, here by the Open Dashboard
        hotkey), and stops there: the stop takes the app the user was in,
        found by the foreground hook, not "no app", and the focus guard
        brings that same app back for the paste. The always-on-top stand-ins
        above it get nothing."""
        plain = Target("Behind", self.work, 20, top=560, topmost=False)
        try:
            others = dict(self.targets)
            before = {name: target.text for name, target in others.items()}
            sentinel = "clipboard before a stop from Scribe's own window"
            self.prepare(plain, sentinel)
            self.use_clip("scribe_window_stop")
            previous, played = last_transcript(), clips_finished()
            stops_before = len(log_lines("Recording stopped: session"))
            press("toggleDictation")
            wait_recording()
            wait_clip_played(played)
            scribe = window_pid(self.app.main_window() or self.dashboard)
            press("openDashboard")
            in_front = wait_until(
                "Scribe's own window in front",
                lambda: (h := user32.GetForegroundWindow()) and window_pid(h) == scribe and h,
                10,
            )
            print(f"Scribe's window in front before the stop: {hex(in_front)}")
            press("toggleDictation")
            transcript = wait_new_transcript(previous)
            check_words(transcript["text"], key_words(CLIPS["scribe_window_stop"]), "The transcript")
            stops = log_lines("Recording stopped: session")[stops_before:]
            expected = f"pastes into window {hex(plain.form)} of process {window_pid(plain.form)}"
            check(
                len(stops) == 1 and expected in stops[0],
                f"The stop did not choose the app the user was in ({expected}): {stops}",
            )
            wait_until(
                "the transcript in the app the user was in",
                lambda: plain.text.strip() == transcript["text"].strip(),
                5,
            )
            stays(
                "nothing pasted into the always-on-top windows",
                lambda: all(target.text == before[name] for name, target in others.items()),
            )
            wait_until("the clipboard to be restored", lambda: self.clipboard.read() == sentinel, 5)
        finally:
            plain.close()
            # The native window may have been built anew by the hotkey.
            self.dashboard = wait_until("the dashboard window", self.app.main_window, 10)

    def paste_last(self) -> None:
        target = self.targets["B"]
        sentinel = "clipboard before paste last"
        self.prepare(target, sentinel)
        expected = last_transcript()
        check(expected and expected["text"], "There is no last transcript to paste")
        press("pasteLastTranscript")
        wait_until("the last transcript in the focused box", lambda: target.text.strip() == expected["text"].strip(), 15)
        wait_until("the clipboard to be restored", lambda: self.clipboard.read() == sentinel, 5)

    def discard(self) -> None:
        target = self.targets["A"]
        sentinel = "clipboard before discard"
        self.prepare(target, sentinel)
        self.use_clip("discard")
        previous, count = last_transcript(), transcript_count()
        press("toggleDictation")
        wait_recording()
        press("discardDictation")
        wait_until("the recording to be discarded", lambda: status() == "Idle", 10)
        stays(
            "nothing pasted, saved or copied",
            lambda: target.text == ""
            and transcript_count() == count
            and (last_transcript() or {}).get("id") == (previous or {}).get("id")
            and self.clipboard.read() == sentinel,
        )

    # -- the microphone is off ---------------------------------------------
    #
    # A hosted runner has no capture device to mute, so the test audio stands
    # in for one in that state: one word in `<clip>.mic` (SimulatedMic in
    # crates/scribe-core/src/test_audio.rs). The press-time check, the refused
    # start, the notification and the digital-silence drop all run for real.

    def simulate_mic(self, word: str | None) -> None:
        path = Path(f"{self.clip_path}.mic")
        if word is None:
            path.unlink(missing_ok=True)
        else:
            path.write_text(word, encoding="utf-8")

    def wait_mic_off(self, code: str, title: str, before_logs: int, before_shown: int) -> None:
        marker = f"{MIC_OFF_LOG} ({code})"
        wait_until(f"Scribe to say the microphone is off ({code})", lambda: len(log_lines(marker)) > before_logs, 15)
        shown = f'Showed the "{title}" notification'
        wait_until(f"the {title!r} notification", lambda: len(log_lines(shown)) > before_shown, 15)
        check(not log_lines(f'Could not show the "{title}" notification'), "Windows refused the notification")

    def off_mic_starts_nothing(self, word: str, code: str, start, stop) -> None:
        target = self.targets["A"]
        self.prepare(target, f"clipboard before a {word} microphone")
        self.use_clip("jfk")
        self.simulate_mic(word)
        title = MIC_OFF_TITLES["start"]
        before_logs = len(log_lines(f"{MIC_OFF_LOG} ({code})"))
        before_shown = len(log_lines(f'Showed the "{title}" notification'))
        previous, count, started = last_transcript(), transcript_count(), log_text().count("Recording started")
        try:
            start()
            self.wait_mic_off(code, title, before_logs, before_shown)
            stays(
                f"a {word} microphone to record nothing",
                lambda: status() in ("Idle", "Ready")
                and log_text().count("Recording started") == started
                and transcript_count() == count,
                seen=lambda: (
                    f"status {status()!r}, "
                    f"{log_text().count('Recording started') - started} recordings started, "
                    f"{transcript_count() - count} transcripts saved"
                ),
            )
        finally:
            stop()
            self.simulate_mic(None)
        check((last_transcript() or {}).get("id") == (previous or {}).get("id"), "A transcript was saved")
        check(target.text == "", f"Something was pasted: {target.text!r}")
        check(
            not log_lines(f"Recording error {code}:"),
            "The refused start was also reported as a recording error",
        )

    def muted_mic_toggle(self) -> None:
        """Toggle with the microphone muted in Windows: no recording starts, no
        start cue, the error cue and a notification instead. Unmuted again, the
        next dictation works as usual."""
        self.off_mic_starts_nothing("muted", "microphone_muted", lambda: press("toggleDictation"), lambda: None)
        target = self.targets["A"]
        self.prepare(target, "clipboard after unmuting")
        transcript = self.toggle_dictation("jfk")
        check_words(transcript["text"], JFK_WORDS, "The dictation after unmuting")
        # The whole dictation in the box, not only saved: typed output is
        # still arriving after the save, and its tail would land in the next
        # scenario's box.
        wait_until("the transcript in the focused box", lambda: target.text.strip() == transcript["text"].strip(), 10)

    def blocked_mic_hold(self) -> None:
        """Hold to talk while Windows blocks desktop apps from the microphone:
        nothing records while the keys are held, and the release does nothing."""
        self.off_mic_starts_nothing(
            "desktop-apps-blocked",
            "microphone_blocked",
            lambda: chord_down("holdToTalk"),
            lambda: chord_up("holdToTalk"),
        )

    def missing_mic(self) -> None:
        """No microphone at all: the same refusal, naming that cause."""
        self.off_mic_starts_nothing("missing", "no_microphone_selected", lambda: press("toggleDictation"), lambda: None)

    def write_clip(self, name: str, leading_zeros_s: float, then: Path | None = None) -> Path:
        """A 16 kHz mono clip: `leading_zeros_s` of exact zeros, then the
        frames of `then` (a 16-bit mono WAV) if given."""
        frames, rate = b"", 16_000
        if then is not None:
            with wave.open(str(then), "rb") as reader:
                check(
                    reader.getnchannels() == 1 and reader.getsampwidth() == 2,
                    f"{then.name} is not 16-bit mono",
                )
                rate = reader.getframerate()
                frames = reader.readframes(reader.getnframes())
        path = self.work / f"{name}.wav"
        with wave.open(str(path), "wb") as writer:
            writer.setnchannels(1)
            writer.setsampwidth(2)
            writer.setframerate(rate)
            writer.writeframes(b"\0\0" * int(rate * leading_zeros_s) + frames)
        return path

    def silent_mic(self) -> None:
        """A headset mute switch Windows can't see sends exact zeros. The
        recording runs to the end like any other (never cut short); at the
        stop, nothing is transcribed or pasted, and instead of "Nothing
        heard" the error cue and a notification say to check the mute
        switch."""
        target = self.targets["A"]
        self.prepare(target, "clipboard before a silent microphone")
        shutil.copyfile(self.write_clip("digital-silence", 3.0), self.clip_path)
        code, title = "microphone_silent", MIC_OFF_TITLES["silent"]
        before_logs = len(log_lines(f"{MIC_OFF_LOG} ({code})"))
        before_shown = len(log_lines(f'Showed the "{title}" notification'))
        previous, count, played = last_transcript(), transcript_count(), clips_finished()
        try:
            press("toggleDictation")
            wait_recording()
            wait_clip_played(played)
            check(status() == "Recording", "The silent recording was cut short")
            press("toggleDictation")
            self.wait_mic_off(code, title, before_logs, before_shown)
            wait_idle(30)
            stays(
                "nothing transcribed from the silent recording",
                lambda: status() in ("Idle", "Ready") and transcript_count() == count,
            )
        finally:
            if status() in BUSY:
                press("discardDictation")
        check((last_transcript() or {}).get("id") == (previous or {}).get("id"), "A transcript was saved")
        check(target.text == "", f"Something was pasted: {target.text!r}")
        check(
            log_lines("was digital silence from start to stop"),
            "Scribe did not log why it skipped the recording",
        )

    def leading_silence_then_speech(self) -> None:
        """Exact zeros at the start (a Bluetooth headset switching profiles,
        a noise gate, a pause before speaking) followed by speech: transcribed
        and pasted as usual, with no microphone-off message."""
        target = self.targets["A"]
        self.prepare(target, "clipboard before leading silence")
        self.clips["leading_silence"] = self.write_clip("leading-silence", 2.0, self.fixtures / "jfk.wav")
        before = len(log_lines(MIC_OFF_LOG))
        transcript = self.toggle_dictation("leading_silence")
        check_words(transcript["text"], JFK_WORDS, "The transcript after leading silence")
        wait_until("the transcript in the focused box", lambda: target.text.strip() == transcript["text"].strip(), 10)
        check(len(log_lines(MIC_OFF_LOG)) == before, "Scribe said the microphone was off")

    def name_microphone(self, device: str | None, unplug: str | None = None) -> None:
        """Which microphone the test audio stands in for (`<clip>.device`, so
        Scribe learns about it like a real one) and whether it goes away
        after the clip (`<clip>.unplug`): see crates/scribe-core/src/test_audio.rs."""
        for extension, word in (("device", device), ("unplug", unplug)):
            path = Path(f"{self.clip_path}.{extension}")
            if word is None:
                path.unlink(missing_ok=True)
            else:
                path.write_text(word, encoding="utf-8")

    def mute_switch_at_the_press(self) -> None:
        """The owner's report: a USB microphone's hardware mute switch is on
        (it sends exact zeros, Windows says unmuted) and he presses the
        toggle key. Once Scribe has learned the microphone answers at once,
        the recording ends by itself within a fraction of a second: no start
        cue, the error cue and one notification, nothing transcribed or
        pasted, and no second press needed."""
        target = self.targets["A"]
        self.prepare(target, "clipboard before a mute switch")
        code, title = "microphone_silent", MIC_OFF_TITLES["silent"]
        try:
            self.name_microphone("usb-mute-switch")
            self.use_clip("jfk")
            learned = len(log_lines(MIC_WATCHED_LOG))
            for _ in range(3):
                press("toggleDictation")
                wait_recording()
                time.sleep(0.4)
                press("discardDictation")
                wait_idle(15)
            wait_until("Scribe to learn the microphone answers at once", lambda: len(log_lines(MIC_WATCHED_LOG)) > learned, 5)

            shutil.copyfile(self.write_clip("muted-switch", 10.0), self.clip_path)
            before_logs = len(log_lines(f"{MIC_OFF_LOG} ({code})"))
            before_shown = len(log_lines(f'Showed the "{title}" notification'))
            held, played = len(log_lines(START_CUE_HELD_LOG)), len(log_lines(START_CUE_PLAYED_LOG))
            previous, count = last_transcript(), transcript_count()
            pressed = time.monotonic()
            press("toggleDictation")
            self.wait_mic_off(code, title, before_logs, before_shown)
            wait_idle(5)
            took = time.monotonic() - pressed
            print(f"Mute switch: Scribe said so and was idle {took:.2f} s after the press")
            check(took < 3.0, f"Scribe took {took:.2f} s to notice the muted microphone")
            check(len(log_lines(START_CUE_HELD_LOG)) > held, "The start cue did not wait for the microphone")
            check(len(log_lines(START_CUE_PLAYED_LOG)) == played, "The start cue played for a muted microphone")
            check(log_lines("sent only zeros for its first"), "Scribe did not log why it ended the recording")
            stays(
                "nothing transcribed from the muted microphone",
                lambda: status() in ("Idle", "Ready") and transcript_count() == count,
            )
            check((last_transcript() or {}).get("id") == (previous or {}).get("id"), "A transcript was saved")
            check(target.text == "", f"Something was pasted: {target.text!r}")
        finally:
            if status() in BUSY:
                press("discardDictation")
            self.name_microphone(None)

    def nothing_said(self) -> None:
        """The owner's report: a working microphone, nothing said, the key
        pressed twice. The speech model would type "Thank you." for that;
        Scribe must type nothing, save nothing, say "Nothing heard" quietly
        (no microphone-off message: the microphone is fine), and keep the
        recording for Transcribe anyway."""
        target = self.targets["A"]
        self.prepare(target, "clipboard before saying nothing")
        rate, frames = 16_000, bytearray()
        state = 0x12345678

        def sample() -> float:
            nonlocal state
            state ^= (state << 13) & 0xFFFFFFFF
            state ^= state >> 17
            state ^= (state << 5) & 0xFFFFFFFF
            return state / 0xFFFFFFFF * 2.0 - 1.0

        def room(seconds: float) -> None:
            for _ in range(int(rate * seconds)):
                frames.extend(int(sample() * 30).to_bytes(2, "little", signed=True))

        def key_click() -> None:
            length = int(rate * 0.04)
            for index in range(length):
                value = sample() * 0.6 * math.exp(-index / length * 12.0)
                frames.extend(int(value * 32767).to_bytes(2, "little", signed=True))

        room(0.15)
        key_click()
        room(2.5)
        key_click()
        room(0.2)
        path = self.work / "nothing-said.wav"
        with wave.open(str(path), "wb") as writer:
            writer.setnchannels(1)
            writer.setsampwidth(2)
            writer.setframerate(rate)
            writer.writeframes(bytes(frames))
        shutil.copyfile(path, self.clip_path)
        previous, count, played = last_transcript(), transcript_count(), clips_finished()
        mic_off, heard = len(log_lines(MIC_OFF_LOG)), nothing_heard_count()
        NOTHING_HEARD_AUDIO.unlink(missing_ok=True)
        try:
            press("toggleDictation")
            wait_recording()
            wait_clip_played(played)
            press("toggleDictation")
            # The clicks pass the loudness gate and the voice detector hears no
            # voice: the model runs, and its words for silence are not typed.
            wait_until("Scribe to say nothing was heard", lambda: nothing_heard_count() > heard, 60)
            wait_idle(30)
            check(log_lines("Speech check: detector Some(false)"), "The voice detector did not run on the dictation")
            check(NOTHING_HEARD_AUDIO.is_file(), "The recording was not kept for Transcribe anyway")
            stays(
                "nothing transcribed when nothing was said",
                lambda: status() in ("Idle", "Ready") and transcript_count() == count,
            )
        finally:
            if status() in BUSY:
                press("discardDictation")
        check((last_transcript() or {}).get("id") == (previous or {}).get("id"), "A transcript was saved")
        check(target.text == "", f"Something was typed: {target.text!r}")
        check(len(log_lines(MIC_OFF_LOG)) == mic_off, "Scribe said the microphone was off")

    def microphone_unplugged_mid_dictation(self) -> None:
        """The microphone is unplugged while recording: the recording ends at
        once with the error cue and a "lost your microphone" notification,
        and what was said before is transcribed and kept in History, not
        pasted."""
        target = self.targets["A"]
        self.prepare(target, "clipboard before an unplugged microphone")
        code, title = "microphone_lost", MIC_OFF_TITLES["lost"]
        before_logs = len(log_lines(f"{MIC_OFF_LOG} ({code})"))
        before_shown = len(log_lines(f'Showed the "{title}" notification'))
        previous, unplugged = last_transcript(), len(log_lines(UNPLUGGED_LOG))
        try:
            self.name_microphone(None, unplug="error")
            self.use_clip("jfk")
            press("toggleDictation")
            wait_recording()
            wait_until("the microphone to go away", lambda: len(log_lines(UNPLUGGED_LOG)) > unplugged, 30)
            self.wait_mic_off(code, title, before_logs, before_shown)
            transcript = wait_new_transcript(previous)
            check_words(transcript["text"], JFK_WORDS, "What was said before the microphone went away")
            wait_idle(30)
            stays("nothing pasted after the microphone went away", lambda: target.text == "", 2)
        finally:
            if status() in BUSY:
                press("discardDictation")
            self.name_microphone(None)

    # -- a dictation never takes the foreground ----------------------------
    #
    # The owner pressed the toggle key over a full-screen game and the game
    # minimized: it had lost activation to Scribe. Each scenario dictates in
    # front of a stand-in game (target.ps1 -Game: full screen, topmost, and it
    # minimizes itself when it loses activation, as a game in exclusive full
    # screen does) while FocusWatch records every foreground change and every
    # window Scribe shows. A hosted runner can't run a Direct3D game in
    # exclusive full screen, so the stand-in reproduces its reaction to a lost
    # activation, not the display mode itself.

    def mark(self, what: str) -> None:
        """Notes a runner action in the focus timeline, to tell what a fault
        followed."""
        watch = getattr(self, "watch", None)
        if watch:
            watch._note(f"runner: {what}")

    def scribe_thread(self) -> int:
        """The thread that owns Scribe's windows (the dashboard and the pill)."""
        return user32.GetWindowThreadProcessId(self.dashboard, None)

    def faint_noise_clip(self) -> Path:
        """1.2 s of faint noise: a press with nothing said. Not exact zeros
        (that is the silent-microphone path) and far below the speech level,
        so Scribe hears nothing and goes back to Idle, as in the owner's log."""
        path = self.work / "faint-noise.wav"
        if not path.exists():
            rng = random.Random(7)
            frames = b"".join(struct.pack("<h", rng.randint(-60, 60)) for _ in range(int(16_000 * 1.2)))
            with wave.open(str(path), "wb") as writer:
                writer.setnchannels(1)
                writer.setsampwidth(2)
                writer.setframerate(16_000)
                writer.writeframes(frames)
        return path

    def in_front_of_a_game(self, describe: str, dictate) -> None:
        """Runs `dictate(game)` with a stand-in game in front and fails on
        anything that took activation from it (FocusWatch says what counts)."""
        self.games = getattr(self, "games", 0) + 1
        game = Target(f"Game{self.games}", self.work, 0, 0, game=True)
        try:
            self.prepare(game, f"clipboard before {describe}")
            # The pill of the previous dictation lingers for a moment; it must
            # be gone, so this dictation shows it afresh as the owner's did.
            wait_until("the pill of the last dictation to hide", lambda: not self.pill_window(), 15)
            stays("the stand-in game to keep the foreground", lambda: user32.GetForegroundWindow() == game.form, 0.5)
            events_before = len(game.activation_events())
            modes_before = len(log_lines(*PILL_MODE_LOG))
            watch = FocusWatch(self.app.process.pid, self.scribe_thread(), game.form)
            self.watch, self.current_game = watch, game
            try:
                dictate(game)
            finally:
                watch.stop()
                self.watch = self.current_game = None
            print(f"Focus timeline, {describe}:")
            for line in watch.timeline:
                print(f"  {line}")
            events = game.activation_events()[events_before:]
            print(f"  the stand-in game's own activation events: {events or 'none'}")
            modes = log_lines(*PILL_MODE_LOG)[modes_before:]
            print(f"  the pill's click-through changes: {modes or 'none'}")
            faults = list(watch.faults)
            if "deactivated" in events:
                faults.append(f"the stand-in game lost activation and minimized itself (its events: {events})")
            check(not faults, f"Scribe took the foreground during {describe}: " + " | ".join(faults))
            check(
                watch.shown,
                f"Scribe showed no window during {describe}, so the floating pill (on in these settings) never ran",
            )
            print(f"Scribe windows shown during {describe}: {list(watch.shown.values())}")
        finally:
            game.close()

    def empty_dictation(self, start, stop):
        """A dictation started with `start` and ended with `stop` within a
        couple of seconds, with nothing said."""

        def dictate(game: Target) -> None:
            shutil.copyfile(self.faint_noise_clip(), self.clip_path)
            count, played = transcript_count(), clips_finished()
            empties = nothing_heard_count()
            self.mark("start the dictation")
            start()
            wait_recording()
            wait_clip_played(played)
            self.mark("stop the dictation")
            stop()
            self.mark("stop sent")
            wait_until(
                "Scribe to hear nothing and go back to Idle",
                lambda: nothing_heard_count() > empties,
                30,
            )
            wait_idle()
            # The pill hides once Scribe is Idle again; watch past that too.
            stays("nothing saved or typed", lambda: transcript_count() == count and game.text == "", 2.5)

        return dictate

    def empty_toggle_keeps_the_game_in_front(self) -> None:
        """The owner's case: the toggle on, then off within two seconds,
        nothing heard."""
        self.in_front_of_a_game(
            "an empty toggle",
            self.empty_dictation(lambda: press("toggleDictation"), lambda: press("toggleDictation")),
        )

    def pasted_dictation_keeps_the_game_in_front(self) -> None:
        """A toggle with speech: the dictation is typed into the game's box,
        which never loses activation."""

        def dictate(game: Target) -> None:
            transcript = self.toggle_dictation("jfk")
            check_words(transcript["text"], JFK_WORDS, "The transcript")
            wait_until("the transcript in the game's box", lambda: game.text.strip() == transcript["text"].strip(), 10)

        self.in_front_of_a_game("a dictation that pastes", dictate)

    def microphone_fallback_keeps_the_game_in_front(self) -> None:
        """The selected microphone is not connected, so Scribe records with
        another one and says so (as on the owner's PC): still nothing takes
        the foreground."""
        warning = "is not connected; recording with"
        before = log_text().count(warning)
        self.simulate_mic("fallback")
        try:
            self.in_front_of_a_game(
                "an empty toggle on the fallback microphone",
                self.empty_dictation(lambda: press("toggleDictation"), lambda: press("toggleDictation")),
            )
        finally:
            self.simulate_mic(None)
        check(log_text().count(warning) > before, "Scribe never recorded with the fallback microphone")

    def dashboard_open_keeps_the_game_in_front(self) -> None:
        """The same with the dashboard open behind the game rather than closed
        to the tray: the dashboard must not come forward either."""
        if NATIVE:
            # The native window is destroyed on close, not hidden: a second
            # launch opens it (frame.ps1 proves that), and it stays open.
            self.app.second_copy()
            self.dashboard = wait_until(
                "the window to open",
                lambda: (h := self.app.main_window()) and user32.IsWindowVisible(h) and h,
                10,
            )
            self.in_front_of_a_game(
                "an empty toggle with the window open",
                self.empty_dictation(lambda: press("toggleDictation"), lambda: press("toggleDictation")),
            )
            return
        window = self.dashboard
        self.app.second_copy()
        wait_until("the dashboard to open", lambda: user32.IsWindowVisible(window), 10)
        try:
            self.in_front_of_a_game(
                "an empty toggle with the dashboard open",
                self.empty_dictation(lambda: press("toggleDictation"), lambda: press("toggleDictation")),
            )
        finally:
            self.close_to_tray()

    def pill_window(self) -> int | None:
        for hwnd in top_windows(self.app.process.pid):
            if user32.IsWindowVisible(hwnd) and window_title(hwnd).endswith("Pill"):
                return hwnd
        return None

    # -- the mouse on the pill ----------------------------------------------
    #
    # A mouse-down in the pill's web view activates the pill, whatever its
    # window styles say, so over a full-screen app the pill lets every click
    # through to the app (app/src-tauri/src/pill_window.rs): there it only
    # shows the dictation, and the hotkey stops it. Over any other window the
    # pill keeps its click to stop and its drag. The native pill does the same
    # (native/src/win.rs, `show_pill`): it is never activated, yet a click on
    # it still minimized a game in exclusive full screen.

    def pill_rect(self, pill: int) -> tuple[int, int, int, int]:
        rect = wintypes.RECT()
        user32.GetWindowRect(pill, ctypes.byref(rect))
        return rect.left, rect.top, rect.right, rect.bottom

    def pill_center(self, pill: int) -> tuple[int, int]:
        left, top, right, bottom = self.pill_rect(pill)
        return (left + right) // 2, (top + bottom) // 2

    def pill_draws_over(self, pill: int, background: tuple[int, int, int]) -> bool:
        """Whether the pill is drawn on screen, not only "visible": a share
        of its pixels differ from the plain `background` (R, G, B) under it.
        A layered window that never gets drawn shows only what is below."""
        left, top, right, bottom = self.pill_rect(pill)
        pixels = screen_region(left, top, right - left, bottom - top)
        differ = sum(
            1
            for offset in range(0, len(pixels), 4)
            if max(
                abs(pixels[offset + 2] - background[0]),
                abs(pixels[offset + 1] - background[1]),
                abs(pixels[offset] - background[2]),
            )
            > 12
        )
        print(f"{differ} of {len(pixels) // 4} pixels of the pill differ from the app below it")
        return differ > len(pixels) // 4 // 50

    def check_corners_show(self, pill: int) -> None:
        """The pill's rounded shape is see-through around it: a pixel just
        inside each corner of its window shows the same as the screen just
        outside it on the same row (the app under it: the game's background,
        or its text box near the bottom), not black or another solid color (a
        layered window that lost its per-pixel alpha)."""
        left, top, right, bottom = self.pill_rect(pill)
        pad = 3
        width, height = right - left + 2 * pad, bottom - top + 2 * pad
        pixels = screen_region(left - pad, top - pad, width, height)

        def rgb(x: int, y: int) -> tuple[int, int, int]:
            offset = (y * width + x) * 4
            return pixels[offset + 2], pixels[offset + 1], pixels[offset]

        inner_right, inner_bottom = width - pad - 2, height - pad - 2
        corners = {
            # (inside the pill's window, just outside it on the same row: a
            # pixel below the pill may be the taskbar's)
            "top left": (rgb(pad + 1, pad + 1), rgb(0, pad + 1)),
            "top right": (rgb(inner_right, pad + 1), rgb(width - 1, pad + 1)),
            "bottom left": (rgb(pad + 1, inner_bottom), rgb(0, inner_bottom)),
            "bottom right": (rgb(inner_right, inner_bottom), rgb(width - 1, inner_bottom)),
        }
        print(f"The pill's corners (inside, outside): {corners}")
        wrong = {
            name: pair
            for name, pair in corners.items()
            if max(abs(pair[0][i] - pair[1][i]) for i in range(3)) > 12
        }
        check(not wrong, f"The pill's corners do not show the app below it (inside, outside): {wrong}")

    def drag(self, x: int, y: int) -> None:
        """Presses the left button at (x, y), moves 120 px left and 60 px up
        in steps (past the pill's drag threshold, then on while a move loop
        follows the cursor), and lets go."""
        user32.SetCursorPos(x, y)
        down = INPUT(type=INPUT_MOUSE)
        down.u.mi = MOUSEINPUT(dwFlags=MOUSEEVENTF_LEFTDOWN)
        send_inputs([down])
        try:
            for step in range(1, 31):
                user32.SetCursorPos(x - 4 * step, y - 2 * step)
                time.sleep(0.02)
        finally:
            up = INPUT(type=INPUT_MOUSE)
            up.u.mi = MOUSEINPUT(dwFlags=MOUSEEVENTF_LEFTUP)
            send_inputs([up])

    def mouse_on_the_pill_over_a_game(self, describe: str, use_mouse) -> None:
        """Over the stand-in game: `use_mouse(pill, x, y)` acts on the pill,
        and the mouse reaches the game instead, the pill stays where it is and
        drawn, the dictation keeps recording, and nothing takes the foreground
        (in_front_of_a_game). The hotkey ends the dictation."""

        def act_then_stop() -> None:
            pill = wait_until("the pill to show", self.pill_window, 10)
            game = self.current_game
            active = thread_active_window(self.scribe_thread())
            check(active != pill, "Precondition: the pill was already Scribe's active window, which would hide an activation")
            style = ex_style(pill)
            check(
                style & WS_EX_TRANSPARENT and style & WS_EX_LAYERED,
                f"The pill takes clicks over a full-screen app (its styles: {ex_style_names(style)})",
            )
            if NATIVE:
                # The native pill is the same (docs/PARITY.md): a no-activate
                # window that lets the mouse through over a full-screen app.
                # The see-through layered pill must still be drawn, with its
                # rounded corners showing the game and not black.
                check(style & WS_EX_NOACTIVATE, f"The native pill can be activated ({ex_style_names(style)})")
                # The pill logs only a change of mode, and the game scenarios
                # before this one left it click-through, so this dictation may
                # log none: the last change logged must be to click-through.
                wait_until(
                    "the native pill's last mode change logged to be that it lets clicks through",
                    lambda: (modes := log_lines(*PILL_MODE_LOG)) and PILL_MODE_LOG[0] in modes[-1],
                    5,
                )
                self.check_corners_show(pill)
                pill_mouse = len(log_lines("The pill was clicked", "The pill was dragged"))
            check(self.pill_draws_over(pill, GAME_BACKGROUND), "The click-through pill is not drawn over the game")
            where = self.pill_rect(pill)
            clicks = game.activation_events().count("mouse down")
            releases = game.activation_events().count("mouse up")
            x, y = self.pill_center(pill)
            self.mark(f"the runner: {describe}")
            use_mouse(x, y)
            self.mark("the runner's mouse is done")
            wait_until(
                "the game to get the mouse instead of the pill",
                lambda: game.activation_events().count("mouse down") > clicks,
                5,
            )
            if NATIVE:
                # The whole click or drag reached the game, its release too
                # (WinForms keeps the mouse captured from the press).
                wait_until(
                    "the game to get the release of the mouse too",
                    lambda: game.activation_events().count("mouse up") > releases,
                    5,
                )
                check(
                    len(log_lines("The pill was clicked", "The pill was dragged")) == pill_mouse,
                    "The native pill got the mouse that was meant for the game",
                )
            stays(
                "the dictation to keep recording and the pill to stay put",
                lambda: status() == "Recording" and self.pill_rect(pill) == where,
                1.0,
            )
            press("toggleDictation")

        self.in_front_of_a_game(describe, self.empty_dictation(lambda: press("toggleDictation"), act_then_stop))

    def pill_click_over_a_game_goes_to_the_game(self) -> None:
        self.mouse_on_the_pill_over_a_game("a click on the pill", click)

    def pill_drag_over_a_game_goes_to_the_game(self) -> None:
        # Right after the click: its precondition (the pill is not Scribe's
        # active window) also proves the click left no activation behind.
        self.mouse_on_the_pill_over_a_game("a drag of the pill", self.drag)

    def pill_click_over_a_window_stops(self) -> None:
        """Over a normal window the pill still takes clicks: a click on it
        stops the dictation (it may activate the pill, as it always has)."""
        target = self.targets["A"]
        self.prepare(target, "clipboard before a click on the pill")
        shutil.copyfile(self.faint_noise_clip(), self.clip_path)
        empties = nothing_heard_count()
        press("toggleDictation")
        wait_recording()
        pill = wait_until("the pill to show", self.pill_window, 10)
        style = ex_style(pill)
        check(not style & WS_EX_TRANSPARENT, f"The pill lets clicks through over a normal window ({ex_style_names(style)})")
        if NATIVE:
            # After the game scenarios the native pill was made layered and
            # back: it must still be drawn whole, not blank but clickable.
            self.check_pill_drawn(pill, "over a normal window", target)
        click(*self.pill_center(pill))
        wait_until("the click to stop the dictation", lambda: nothing_heard_count() > empties, 15)
        wait_idle()

    def pill_drag_over_a_window_moves_it(self) -> None:
        """Over a normal window the pill can still be dragged; the dictation
        keeps recording until the hotkey stops it."""
        target = self.targets["A"]
        self.prepare(target, "clipboard before a drag of the pill")
        shutil.copyfile(self.faint_noise_clip(), self.clip_path)
        press("toggleDictation")
        wait_recording()
        pill = wait_until("the pill to show", self.pill_window, 10)
        if NATIVE:
            self.check_pill_drawn(pill, "over a normal window", target)
        where = self.pill_rect(pill)
        self.drag(*self.pill_center(pill))
        wait_until("the pill to move with the drag", lambda: self.pill_rect(pill) != where, 5)
        print(f"The pill moved from {where[:2]} to {self.pill_rect(pill)[:2]}")
        check(status() == "Recording", f"Dragging the pill stopped the dictation (status {status()})")
        if NATIVE:
            self.check_pill_drawn(pill, "after a drag", target)
        press("toggleDictation")
        wait_idle()

    def check_pill_drawn(self, pill: int, where: str, target: Target) -> None:
        """The pill is drawn whole where it is. `target`'s white text box is
        moved under it first (the target keeps the focus and its place in
        the z-order), so a pill that is not drawn fails both ways: one that
        shows what is under it leaves only white (`pill_draws_over`), and a
        black or otherwise solid one has corners that are not white
        (`check_corners_show`). The target goes back where it was after."""
        swp_nosize, swp_nozorder, swp_noactivate = 0x0001, 0x0004, 0x0010
        before = wintypes.RECT()
        user32.GetWindowRect(target.form, ctypes.byref(before))
        box = wintypes.RECT()
        user32.GetWindowRect(target.box, ctypes.byref(box))
        left, top, right, bottom = self.pill_rect(pill)
        # The box's center on the pill's center.
        dx = (left + right) // 2 - (box.left + box.right) // 2
        dy = (top + bottom) // 2 - (box.top + box.bottom) // 2
        flags = swp_nosize | swp_nozorder | swp_noactivate
        user32.SetWindowPos(target.form, None, before.left + dx, before.top + dy, 0, 0, flags)
        try:
            user32.GetWindowRect(target.box, ctypes.byref(box))
            check(
                box.left < left - 4 and box.right > right + 4 and box.top < top and box.bottom > bottom,
                f"The target's text box ({box.left},{box.top},{box.right},{box.bottom}) does not cover the pill "
                f"({left},{top},{right},{bottom}) {where}",
            )
            white = (255, 255, 255)

            def drawn() -> bool:
                beside = screen_region(left - 4, (top + bottom) // 2, 1, 1)
                under = (beside[2], beside[1], beside[0])
                return under == white and self.pill_draws_over(pill, white)

            wait_until(f"the pill to be drawn {where}, over the target's white text box", drawn, 3)
            self.check_corners_show(pill)
        finally:
            user32.SetWindowPos(target.form, None, before.left, before.top, 0, 0, flags)

    def pill_follows_a_game_brought_to_the_front(self) -> None:
        """The pill decides again at each foreground change while it shows
        (native/src/win.rs, the foreground hook), not only as it shows: a
        dictation starts over a normal window (the pill takes clicks), the
        runner brings a stand-in game to the front (the pill lets clicks
        through, and a click on it reaches the game, which keeps the
        foreground), then the runner closes the game and focuses the normal
        window (the pill takes clicks again and can be dragged). The runner,
        never Scribe, changes the foreground. The pill must be drawn whole
        after each change of mode."""
        target = self.targets["A"]
        self.prepare(target, "clipboard before a game comes to the front")
        shutil.copyfile(self.faint_noise_clip(), self.clip_path)
        press("toggleDictation")
        wait_recording()
        game = None
        try:
            pill = wait_until("the pill to show", self.pill_window, 10)
            style = ex_style(pill)
            check(not style & WS_EX_TRANSPARENT, f"The pill lets clicks through over a normal window ({ex_style_names(style)})")
            modes = len(log_lines(*PILL_MODE_LOG))
            self.games = getattr(self, "games", 0) + 1
            game = Target(f"Game{self.games}", self.work, 0, 0, game=True)
            user32.SetForegroundWindow(game.form)
            wait_until("the game in front", lambda: user32.GetForegroundWindow() == game.form, 10)
            wait_until(
                "the pill to let clicks through once the game is in front",
                lambda: ex_style(pill) & WS_EX_TRANSPARENT and ex_style(pill) & WS_EX_LAYERED,
                5,
            )
            wait_until(
                "the pill to log that it lets clicks through",
                lambda: any(PILL_MODE_LOG[0] in line for line in log_lines(*PILL_MODE_LOG)[modes:]),
                5,
            )
            check(self.pill_draws_over(pill, GAME_BACKGROUND), "The pill is not drawn over the game it now lets clicks through to")
            self.check_corners_show(pill)
            events = len(game.activation_events())
            clicks = game.activation_events().count("mouse down")
            where = self.pill_rect(pill)
            click(*self.pill_center(pill))
            wait_until(
                "the game to get the click on the pill",
                lambda: game.activation_events().count("mouse down") > clicks,
                5,
            )
            stays(
                "the dictation to keep recording, the pill to stay put and the game in front",
                lambda: status() == "Recording"
                and self.pill_rect(pill) == where
                and user32.GetForegroundWindow() == game.form,
                1.0,
            )
            after = game.activation_events()[events:]
            check("deactivated" not in after, f"The game lost activation after the click (its events: {after})")
            check(
                thread_active_window(self.scribe_thread()) != pill,
                "The click over the game made the pill Scribe's active window",
            )
            modes = len(log_lines(*PILL_MODE_LOG))
            game.close()
            game = None
            target.focus()
            wait_until(
                "the pill to take clicks again once the game is gone",
                lambda: not ex_style(pill) & (WS_EX_TRANSPARENT | WS_EX_LAYERED),
                5,
            )
            wait_until(
                "the pill to log that it takes clicks again",
                lambda: any(PILL_MODE_LOG[1] in line for line in log_lines(*PILL_MODE_LOG)[modes:]),
                5,
            )
            self.check_pill_drawn(pill, "once it takes clicks again", target)
            where = self.pill_rect(pill)
            self.drag(*self.pill_center(pill))
            wait_until("the pill to move with the drag", lambda: self.pill_rect(pill) != where, 5)
            check(status() == "Recording", f"Dragging the pill stopped the dictation (status {status()})")
            press("toggleDictation")
            wait_idle()
        finally:
            if game:
                game.close()
            if status() in BUSY:
                press("discardDictation")

    def bare_toggle_keeps_the_game_in_front(self) -> None:
        """The owner's own binding: the shipped bare toggle key on Release
        (Backquote on his PC), tapped on and off with nothing said."""
        toggle = self.chord("toggleDictation")
        check(toggle.bare_key, f"Expected the shipped bare toggle key, the binding is {toggle}")
        self.in_front_of_a_game(
            f"an empty toggle on the bare key {toggle}",
            self.empty_dictation(lambda: self.tap_watched_toggle(toggle), lambda: self.tap_watched_toggle(toggle)),
        )
        self.wait_q_free()

    def transform_selection(self) -> None:
        target = self.targets["A"]
        sentinel = "clipboard before transform"
        self.prepare(target, sentinel, TRANSFORM_SOURCE)
        target.select_all()
        self.use_clip("instruction")
        self.ai.last = None
        played = clips_finished()
        press("transformSelection")
        wait_recording()
        wait_clip_played(played)
        press("transformSelection")
        expected = TRANSFORM_SOURCE.upper()
        wait_until("the transformed text in place of the selection", lambda: target.text == expected, 120)
        wait_until("the clipboard to be restored", lambda: self.clipboard.read() == sentinel, 10)
        request = self.ai.last
        check(request is not None, "The local AI server got no request")
        check(request["selection"] == TRANSFORM_SOURCE, f"The selection sent was {request['selection']!r}")
        check_words(request["instruction"], ["make", "text", "uppercase"], "The spoken instruction")
        wait_idle()

    def copy_during_a_transform(self) -> None:
        """Something the user copies while the model works is theirs: the
        transform puts its text in place and leaves that copy alone."""
        target = self.targets["A"]
        copied = "copied while the model was working"
        self.ai.while_working = lambda: self.clipboard.write(copied)
        try:
            self.prepare(target, "clipboard before a transform with a copy", TRANSFORM_SOURCE)
            target.select_all()
            self.use_clip("instruction")
            played = clips_finished()
            press("transformSelection")
            wait_recording()
            wait_clip_played(played)
            press("transformSelection")
            wait_until("the transformed text", lambda: target.text == TRANSFORM_SOURCE.upper(), 120)
            wait_idle()
            stays(
                "the user's own copy on the clipboard",
                lambda: self.clipboard.read() == copied,
                seen=self.clipboard.read,
            )
        finally:
            self.ai.while_working = None

    def held_paste_last(self) -> None:
        """Paste last on its shipped key, held well past the keyboard's repeat
        delay, then tapped again with Ctrl and Alt still down: two pastes and
        not one stray letter."""
        chord = self.chord("pasteLastTranscript")
        check(chord.text == "Ctrl+Alt+V", f"The shipped Paste last is {chord}, not Ctrl+Alt+V")
        target = self.targets["A"]
        sentinel = "clipboard before a held paste last"
        self.ready(target, sentinel)
        text = last_transcript()["text"].strip()
        self.keys.hold(chord)
        self.keys.repeat(chord.key, 1.3)
        self.keys.up(chord.key)
        wait_until("the last transcript in the focused box", lambda: text in target.text, 10)
        stays("only the transcript in the box", lambda: target.text.strip() == text, seen=lambda: target.text)
        wait_idle()
        self.keys.tap(chord.key)
        wait_until("the second paste", lambda: target.text.count(text) == 2, 10)
        self.keys.release(chord)
        stays("no stray letters", lambda: target.text.replace(text, "").strip() == "", seen=lambda: target.text)
        wait_until("the clipboard to be restored", lambda: self.clipboard.read() == sentinel, 5)

    def held_transform(self) -> None:
        """Transform on its shipped key, held well past the repeat delay: the
        selection is still there, and is what gets transformed."""
        chord = self.chord("transformSelection")
        check(chord.text == "Ctrl+Alt+R", f"The shipped Transform is {chord}, not Ctrl+Alt+R")
        target = self.targets["A"]
        sentinel = "clipboard before a held transform"
        self.ready(target, sentinel, TRANSFORM_SOURCE)
        target.select_all()
        self.use_clip("instruction")
        self.ai.last = None
        played = clips_finished()
        self.keys.hold(chord)
        self.keys.repeat(chord.key, 1.3)
        self.keys.release(chord)
        wait_recording()
        try:
            check(target.text == TRANSFORM_SOURCE, f"Holding {chord} changed the text to {target.text!r}")
        except CheckFailed:
            # The recording goes on otherwise, and no later scenario can start.
            self.keys.press(self.chord("discardDictation"))
            raise
        wait_clip_played(played)
        self.keys.press(chord)
        wait_until("the transformed text", lambda: target.text == TRANSFORM_SOURCE.upper(), 120)
        wait_until("the clipboard to be restored", lambda: self.clipboard.read() == sentinel, 10)
        check(self.ai.last["selection"] == TRANSFORM_SOURCE, f"The selection sent was {self.ai.last['selection']!r}")
        wait_idle()

    def dashboard_shot(self, name: str) -> None:
        """Brings the dashboard to the front and saves a screenshot of it, for
        the model status line. A screenshot never fails a check."""
        targets = [target.form for target in self.targets.values()]
        try:
            for form in targets:
                user32.ShowWindow(form, 6)  # SW_MINIMIZE: the stand-in apps sit on top
            hwnd = wait_until("the dashboard window", self.app.main_window, 30)
            user32.ShowWindow(hwnd, 9)  # SW_RESTORE
            user32.SetWindowPos(hwnd, -1, 0, 0, 0, 0, 0x0003)  # topmost, keep size and place
            time.sleep(1.5)
            self.shot(name)
            user32.SetWindowPos(hwnd, -2, 0, 0, 0, 0, 0x0003)  # not topmost
        except Exception as error:
            print(f"Dashboard screenshot {name} failed: {error}")
        finally:
            for form in targets:
                user32.ShowWindow(form, 9)  # SW_RESTORE

    def owned_engines(self) -> list[dict]:
        pid = self.app.process.pid
        return [p for p in speech_processes() if p["ParentProcessId"] == pid and p["Name"] != "whisper-cli.exe"]

    def model_loads_at_startup(self) -> None:
        """Keep the speech model loaded is on by default: the model is loaded
        right after launch, before anyone dictates."""
        engines = wait_until("the speech model to load at startup", self.owned_engines, 90, 0.2)
        print(f"Loaded at startup: {engines}")

    def never_two_models(self) -> None:
        peak = self.monitor.peak
        print(f"Most speech engine processes alive at once: {len(peak)} {peak}")
        check(len(peak) <= 1, f"Two speech models were in memory at once: {peak}")

    def keep_loaded_off(self) -> None:
        """With the switch off, nothing is loaded until a dictation starts,
        the dictation still works, and the model is unloaded a minute later."""
        self.app.stop()
        patch_settings({"keepWhisperLoaded": False})
        self.app.launch()
        stays("no model loaded after launch", lambda: not self.owned_engines(), 5)
        self.dashboard_shot("keep-loaded-off-home")
        target = self.targets["A"]
        self.prepare(target, "clipboard before keep-loaded off")
        transcript = self.toggle_dictation("jfk")
        check_words(transcript["text"], JFK_WORDS, "The transcript with the model loaded on demand")
        finished = time.monotonic()
        # A quick follow-up dictation stays instant: the model waits a minute.
        stays("the model loaded for most of the idle minute", lambda: bool(self.owned_engines()), 45)
        wait_until("the model to unload after a minute idle", lambda: not self.owned_engines(), 60, 1)
        print(f"Unloaded {time.monotonic() - finished:.0f} s after the dictation finished")
        # Back to the default for the scenarios after this one.
        self.app.stop()
        patch_settings({"keepWhisperLoaded": True})
        self.app.launch()
        wait_until("the model to load at startup again", self.owned_engines, 90, 0.2)

    def parakeet_engine(self) -> None:
        """Switching to Parakeet v3: Whisper's server is gone, the Parakeet
        sidecar loads at startup, and a dictation transcribes through it.
        Parakeet stays loaded for the hard-kill scenario after this one."""
        self.app.stop()
        patch_settings({"selectedModelId": PARAKEET_ID})
        self.app.launch()
        engines = wait_until(
            "the Parakeet sidecar to load at startup",
            lambda: [p for p in self.owned_engines() if p["Name"].lower() == "scribe-parakeet.exe"],
            120,
            0.2,
        )
        names = sorted(p["Name"].lower() for p in self.owned_engines())
        check(names == ["scribe-parakeet.exe"], f"Expected only the Parakeet sidecar, found {names}")
        print(f"Parakeet loaded: {engines}")
        self.dashboard_shot("parakeet-loaded-home")
        target = self.targets["A"]
        self.prepare(target, "clipboard before Parakeet")
        transcript = self.toggle_dictation("jfk")
        check_words(transcript["text"], JFK_WORDS, "The Parakeet transcript")
        print(f"Parakeet transcript: {transcript['text']}")
        names = sorted(p["Name"].lower() for p in self.owned_engines())
        check(names == ["scribe-parakeet.exe"], f"After the dictation expected only Parakeet, found {names}")

    def hard_kill_stops_speech_engine(self) -> None:
        """Ends Scribe the way a crash or Task Manager does (TerminateProcess:
        no exit handler runs) and checks Windows takes the loaded speech
        model down with it."""
        pid = self.app.process.pid
        engines = wait_until(
            "a speech engine process owned by Scribe",
            lambda: [p for p in speech_processes() if p["ParentProcessId"] == pid],
            60,
            0.5,
        )
        print(f"Speech engine before the kill: {engines}")
        self.app.process.kill()
        self.app.process.wait(30)
        killed_at = time.monotonic()
        engine_pids = {p["ProcessId"] for p in engines}
        wait_until(
            "the speech engine to exit with Scribe",
            lambda: not engine_pids & {p["ProcessId"] for p in speech_processes()},
            5,
            0.2,
        )
        print(f"Speech engine gone {time.monotonic() - killed_at:.1f} s after the kill")

    def update_waits_for_the_dictation(self) -> None:
        """An in-app update the way users get it: with automatic updates on,
        Scribe finds a newer version at launch, and the native updater
        downloads and verifies the signed installer. This one arrives while a
        dictation is recording: the install waits until the dictation ends,
        and the dictation's text is pasted first (decided 2026-11-30). Then,
        before the installer starts, Scribe shuts its engine down as a normal
        quit does: the dictation-state discovery file is removed and the
        speech engine is stopped by Scribe itself, not left to Windows to kill
        when Scribe's process ends."""
        check(self.update_dir is not None, "No --update-dir given: the e2e workflow makes the test update")
        report = self.work / "update-report.json"
        report.unlink(missing_ok=True)
        control = Path.home() / ".scribe" / "control.dev.json"

        def control_pid() -> int | None:
            try:
                return json.loads(control.read_text(encoding="utf-8")).get("pid")
            except (OSError, ValueError):
                return None

        server = FakeUpdateServer(self.update_dir)
        try:
            self.app.stop()
            patch_settings({"autoUpdateCheckEnabled": True, "autoInstallUpdates": True})
            # Earlier scenarios kill Scribe on purpose, some before its window
            # answered; this start must not run safe mode for them.
            (CACHE_DIR / "start-count").unlink(missing_ok=True)
            log_before = log_mark()
            env = dict(
                os.environ,
                SCRIBE_E2E_AUDIO_WAV=str(self.clip_path),
                SCRIBE_E2E_UPDATE_REPORT=str(report),
                **server.environment(),
            )
            self.app.process = subprocess.Popen([str(self.app.exe)], env=env)
            pid = self.app.process.pid
            self.monitor.parent = pid
            wait_until("Scribe to start", lambda: (read_status() or {}).get("pid") == pid, 120)
            wait_until("the dictation-state discovery file", lambda: control_pid() == pid, 60)
            engines = wait_until("the speech model to load at startup", self.owned_engines, 120, 0.2)
            print(f"Loaded before the update: {engines}")
            # A dictation starts, then the launch check finds the update.
            target = self.targets["A"]
            self.prepare(target, "clipboard before the update")
            self.use_clip("jfk")
            played = clips_finished()
            press("toggleDictation")
            wait_recording()
            server.release.set()
            wait_until(
                "the update to wait for the dictation",
                lambda: "waits for the dictation to end" in log_since(log_before),
                120,
                0.2,
            )
            stays("Scribe running while the dictation records", self.app.alive, 3)
            check(status() == "Recording", f"The dictation was cut off: the status is {status()}")
            wait_clip_played(played)
            press("toggleDictation")
            try:
                code = self.app.process.wait(240)
            except subprocess.TimeoutExpired:
                raise CheckFailed(f"Scribe did not exit for the update (served: {server.served})")
            wait_until("the stand-in installer's report", report.exists, 30)
        finally:
            server.close()
            patch_settings({"autoUpdateCheckEnabled": False, "autoInstallUpdates": False})
        installer = json.loads(report.read_text(encoding="utf-8"))
        new_log = log_since(log_before)
        print(f"Served: {server.served}")
        print(f"The installer saw: {installer}")
        print("Log from the update launch:")
        for line in new_log.splitlines()[-40:]:
            print(f"  {line}")
        check("/installer.exe" in server.served, f"The updater never downloaded the installer: {server.served}")
        check(code == 0, f"Scribe exited with {code} for the update")
        # The dictation finished first: its text is in the app it was for
        # and in History, and the install started only after that.
        check_words(target.text, JFK_WORDS, "The text pasted before the update")
        transcript = last_transcript()
        check(transcript is not None, "The dictation before the update was not saved")
        check_words(transcript["text"], JFK_WORDS, "The transcript saved before the update")
        ended = new_log.find("Update install: the dictation ended")
        setup = new_log.find("Update install (native): starting the 0.99.0 setup")
        check(0 <= ended < setup, f"The setup did not wait for the dictation (ended at {ended}, setup at {setup})")
        check("/UPDATE" in installer["args"], f"The installer was not started as an update: {installer['args']}")
        check(
            not installer["controlFileExists"],
            "The dictation-state discovery file was still there when the installer started",
        )
        engine_pids = {p["ProcessId"] for p in engines}
        left = [p for p in installer["speechEngines"] if p["pid"] in engine_pids]
        check(not left, f"Scribe's speech engine was still running when the installer started: {left}")
        check(not control.exists(), f"The update left {control} behind")
        check("Dictation-state server shut down" in new_log, "The dictation-state server never shut down")
        check(
            "Stopped the speech engine process" in new_log,
            "Scribe never stopped its speech engine before the update",
        )
        check(status() == "Idle", f"The status file says {status()} after the update")

    # -- default-style hotkeys: the Windows watcher paths ------------------
    #
    # The scenarios above bind every action to Ctrl+Alt+F7..F12, which the
    # hotkey service (scribe_desktop::hotkeys) handles. The bindings Windows users get by default
    # go through three other mechanisms (crates/scribe-core/src/hotkeys.rs):
    # the chord watcher for a modifier-only hold to talk, the toggle-key
    # watcher for a bare toggle key, and the note chord it arms. This group
    # loads the build's own default bindings through the app's commands and
    # drives those paths with scan-code input, then puts the test bindings back.

    def hotkeys_connect(self) -> None:
        """Reaches the app's hotkey commands (as the Hotkeys page calls them)
        and its state stream, and keeps the test bindings to put back later."""
        self.test_hotkeys = json.loads(setting_value("app_settings"))["hotkeys"]
        self.commands = AppCommands(self.app.debug_port)
        self.states = StateStream(self.app.process.pid)
        self.use_bindings("get_hotkey_status")
        for action, (chord, _) in HOTKEYS.items():
            check(
                self.bindings[action]["shortcut"] == chord,
                f"get_hotkey_status reports {action} as {self.bindings[action]['shortcut']}, the runner set {chord}",
            )
        print(f"Hotkey backend: {self.hotkey_status.get('backend')}; state stream: {self.states.since(0)}")

    def use_bindings(self, command: str, args: dict | None = None) -> dict:
        """Runs a hotkey command that answers with the hotkey status, and
        checks every binding it reports is registered."""
        status = self.commands.invoke(command, args)
        self.hotkey_status = status
        self.bindings = {binding["action"]: binding for binding in status["bindings"]}
        summary = ", ".join(
            f"{b['action']}={b['shortcut']}" + (f" on {b['trigger']}" if b.get("trigger") else "")
            for b in status["bindings"]
        )
        print(f"{command}: {summary}; note chord active: {status.get('noteChordActive')}")
        missing = [
            f"{b['action']} {b['shortcut']}: {b.get('error')}"
            for b in status["bindings"]
            if b["shortcut"] and not b["registered"] and not b.get("disabledReason")
        ]
        check(not missing, f"After {command} these hotkeys are not registered: {missing}")
        return status

    def set_bindings(self, command: str, args: dict | None = None) -> None:
        """A hotkey command (use_bindings) on the Tauri app. The native shell
        has no hotkey commands; it reads its hotkeys from the settings at
        startup, so there the same bindings are written into the settings
        and the shell is started again, and every registration must succeed."""
        if not NATIVE:
            self.use_bindings(command, args)
            return
        hotkeys = dict(json.loads(setting_value("app_settings"))["hotkeys"])
        if command == "reset_hotkeys_to_defaults":
            hotkeys.update(DEV_HOTKEYS)
        elif command == "load_production_hotkey_defaults":
            hotkeys.update(SHIPPED_HOTKEYS)
        elif command == "set_hotkey_trigger":
            hotkeys[f"{args['action']}Trigger"] = args["trigger"]
        elif command == "test_bindings":
            hotkeys.update({action: chord for action, (chord, _) in HOTKEYS.items()})
            hotkeys.update({f"{action}Trigger": "press" for action in HOTKEYS if action != "holdToTalk"})
        else:
            raise CheckFailed(f"{command} has no native form")
        self.keys.release_all()
        wait_idle()
        failures_before = len(re.findall(r"Hotkey registration failed.*", log_text()))
        self.app.stop()
        patch_settings({"hotkeys": hotkeys})
        self.app.launch()
        self.dashboard = wait_until("the window after the restart", self.app.main_window, 30)
        failures = re.findall(r"Hotkey registration failed.*", log_text())[failures_before:]
        check(not failures, f"After {command} (written into the settings, the shell restarted) these hotkeys failed to register: {failures}")
        stored = json.loads(setting_value("app_settings"))["hotkeys"]
        self.bindings = {
            action: {"action": action, "shortcut": stored[action], "trigger": stored.get(f"{action}Trigger")}
            for action in HOTKEYS
        }
        self.hotkey_status = {}
        print(
            f"{command} (native: settings and a restart): "
            + ", ".join(f"{a}={b['shortcut']}" + (f" on {b['trigger']}" if b["trigger"] else "") for a, b in self.bindings.items())
        )

    def chord(self, action: str) -> Chord:
        if action not in self.bindings and NATIVE:
            # The native shell has no hotkey commands to read them back:
            # the runner's own test bindings, which it wrote into the settings.
            return Chord(HOTKEYS[action][0])
        return Chord(self.bindings[action]["shortcut"])

    def ready(self, target: Target, sentinel: str, text: str = "") -> None:
        """prepare() for bindings that change: waits for idle instead of
        pressing the discard hotkey, and marks the state stream."""
        wait_idle()
        target.focus()
        target.set_text(text)
        self.clipboard.write(sentinel)
        check(self.clipboard.read() == sentinel, "Could not set the clipboard")
        self.state_mark = self.mark_states()

    def mark_states(self) -> int:
        """A mark in the state stream; 0 on the native shell, which has no
        state stream (the status file is read instead)."""
        return self.states.mark() if self.states else 0

    def states_seen(self) -> list[str]:
        return self.states.since(self.state_mark) if self.states else []

    @staticmethod
    def watcher_starts() -> int:
        return log_text().count(TOGGLE_WATCHER_PREFIX)

    def wait_toggle_watcher(self, before: int, toggle: Chord, trigger: str) -> None:
        """Waits for the toggle-key watcher to (re)start after a hotkey command:
        a new start line after the `before` count, the newest naming `toggle`
        and `trigger`. A line left from an earlier start never counts."""
        line = TOGGLE_WATCHER_LOG.format(vk=toggle.key, trigger=trigger)
        wait_until(f"a new toggle-key watcher start ({line!r})", lambda: self.watcher_starts() > before, 10, 0.1)
        newest = log_lines(TOGGLE_WATCHER_PREFIX)[-1]
        check(line in newest, f"The toggle-key watcher restarted as {newest!r}, expected {line!r}")

    def wait_q_grabbed(self) -> None:
        """Waits until Scribe holds Q, which the toggle-key watcher grabs for
        the note chord as soon as it sees the toggle key go down (Release
        trigger). This is how the runner knows the 10 ms watcher saw the press.

        The probe registers Q itself for a few microseconds when Q is free,
        and Scribe's own registration would fail if it landed in that window
        ("Note chord unavailable"). So the first probe waits until Scribe has
        normally long finished (a few milliseconds after the key goes down),
        and later ones are 100 ms apart: Scribe is then almost always already
        holding Q, the probe fails to register and holds nothing. A collision
        is still reported as one, not as a product failure."""
        unavailable = log_text().count(NOTE_CHORD_UNAVAILABLE_LOG)
        free_probes = 0

        def grabbed() -> bool:
            nonlocal free_probes
            if hotkey_grabbed(Q_KEY):
                return True
            free_probes += 1
            return False

        time.sleep(Q_PROBE_FIRST_DELAY)
        try:
            wait_until("Scribe to grab Q while the toggle key is down", grabbed, 5, Q_PROBE_INTERVAL)
        except CheckFailed as error:
            if log_text().count(NOTE_CHORD_UNAVAILABLE_LOG) > unavailable:
                cause = (
                    f" The runner's own probe found Q free {free_probes} times and may have held it at the moment"
                    " Scribe registered it."
                    if free_probes
                    else ""
                )
                raise CheckFailed(f"{error}. Scribe logged: {log_lines(NOTE_CHORD_UNAVAILABLE_LOG)[-1]}.{cause}") from None
            raise CheckFailed(f"{error}. The toggle-key watcher never armed the note chord") from None

    def tap_watched_toggle(self, toggle: Chord, starts: bool = False) -> None:
        """Taps a bare toggle key bound on Release, as a person does: down,
        held until the watcher has seen it, up (the release toggles). With
        `starts`, also checks that nothing starts while the key is still down:
        on Release the toggle must wait for the key to come up."""
        released = log_text().count("Toggle key released")
        mark = self.mark_states()
        self.keys.down(toggle.key)
        try:
            self.wait_q_grabbed()
            if starts:
                stays(
                    "no recording while the toggle key is still down (Release trigger)",
                    lambda: "Recording" not in (self.states.since(mark) if self.states else [])
                    and status() != "Recording",
                    RELEASE_HOLD_OBSERVATION,
                )
        finally:
            self.keys.up(toggle.key)
        wait_until(
            "the toggle-key watcher to see the key released",
            lambda: log_text().count("Toggle key released") > released,
            5,
            0.05,
        )

    def press_note_chord(self, toggle: Chord) -> None:
        """Holds the toggle key, taps Q, lets go of the toggle key."""
        fired = log_text().count(NOTE_CHORD_LOG)
        skipped = log_text().count(TOGGLE_RELEASED_LOG.format(fired="true"))
        self.keys.down(toggle.key)
        try:
            self.wait_q_grabbed()
            self.keys.tap(VK_Q)
            wait_until("Scribe to see Q during the toggle hold", lambda: log_text().count(NOTE_CHORD_LOG) > fired, 5, 0.05)
        finally:
            self.keys.release_all()
        wait_until(
            "the toggle key's release to skip the toggle after the note chord",
            lambda: log_text().count(TOGGLE_RELEASED_LOG.format(fired="true")) > skipped,
            5,
            0.05,
        )

    def wait_q_free(self) -> None:
        wait_until("Scribe to let go of Q (it is grabbed only while the toggle key is down)", lambda: not hotkey_grabbed(Q_KEY), 5, 0.05)

    def check_q_while_recording(self) -> None:
        """With the toggle key up again, the native app keeps Q for as long as
        it records, where a tap switches the recording (send_voice.rs). Today's
        app has let go of it."""
        if not NATIVE:
            self.wait_q_free()
            return
        wait_until("Scribe to hold Q while it records", lambda: hotkey_grabbed(Q_KEY), 5, Q_PROBE_INTERVAL)
        stays("Q held while it records", lambda: hotkey_grabbed(Q_KEY), 0.5)

    def nothing_started(self, describe: str, count: int, seconds: float = 1.0) -> None:
        try:
            stays(
                f"{describe} to start nothing",
                # The native shell has no state stream: its status file says.
                lambda: "Recording" not in self.states_seen()
                and (not NATIVE or status() != "Recording")
                and transcript_count() == count,
                seconds,
            )
        except CheckFailed as error:
            raise CheckFailed(f"{error}; states seen: {self.states_seen()}") from None

    def short_chord_tap(self, chord: Chord) -> None:
        """A tap of a modifier-only chord shorter than the chord watcher's
        150 ms arming delay starts nothing. The keys go down and up as one
        batch each, and the tap is measured: one the runner itself stretched
        past the delay is tried again instead of being judged."""
        for attempt in range(1, 4):
            # Read per attempt: a stretched tap may have dictated something.
            count = transcript_count()
            self.state_mark = self.mark_states()
            self.keys.send(chord.modifiers, False)
            pressed = time.monotonic()
            time.sleep(CHORD_ARMING_DELAY / 3)
            self.keys.send(chord.modifiers[::-1], True)
            held = time.monotonic() - pressed
            if held < CHORD_ARMING_DELAY * 0.7:
                break
            print(f"Tap {attempt} of {chord} took {held * 1000:.0f} ms on this runner; trying again")
            wait_idle()
        else:
            raise CheckFailed(f"The runner could not tap {chord} in under {CHORD_ARMING_DELAY * 700:.0f} ms")
        self.nothing_started(f"a {held * 1000:.0f} ms tap of {chord}", count)
        print(f"A {held * 1000:.0f} ms tap of {chord} started nothing")

    def chord_hold_dictation(self, hold: Chord, clip: str) -> None:
        """Hold to talk on a modifier-only chord (the chord watcher): a short
        tap starts nothing; held past the arming delay it records until the
        keys are let go, and the dictation is pasted where the user was."""
        check(hold.modifier_only, f"Expected a modifier-only hold to talk, the binding is {hold}")
        target = self.targets["A"]
        sentinel = f"clipboard before holding {hold}"
        self.ready(target, sentinel)
        self.short_chord_tap(hold)
        self.use_clip(clip)
        previous, played = last_transcript(), clips_finished()
        self.state_mark = self.mark_states()
        self.keys.hold(hold)
        try:
            wait_recording()
            wait_clip_played(played)
            check(status() == "Recording", f"Recording stopped while {hold} was still held")
        finally:
            self.keys.release(hold)
        transcript = wait_new_transcript(previous)
        check_words(transcript["text"], key_words(CLIPS[clip]), "The transcript")
        wait_until("the transcript in the focused box", lambda: target.text.strip() == transcript["text"].strip(), 5)
        wait_until("the clipboard to be restored", lambda: self.clipboard.read() == sentinel, 5)
        stays(f"the target to keep the focus after {hold} is let go", target.has_focus, 1.0)
        print(f"Hold {hold}: states {self.states_seen()}")

    def dev_default_hotkeys(self) -> None:
        """The build's own defaults, as the Hotkeys page's Reset sets them
        (Scribe Dev: a modifier-only hold to talk and a toggle with modifiers):
        hold to talk through the chord watcher, the toggle through the hotkey service
        on its trigger edge, discarded with the default discard hotkey."""
        self.set_bindings("reset_hotkeys_to_defaults")
        self.chord_hold_dictation(self.chord("holdToTalk"), "dev_hold")
        toggle, discard = self.chord("toggleDictation"), self.chord("discardDictation")
        target = self.targets["A"]
        sentinel = "clipboard before the default toggle"
        self.ready(target, sentinel)
        self.use_clip("discard")
        previous, count = last_transcript(), transcript_count()
        if toggle.bare_key and self.bindings["toggleDictation"]["trigger"] == "release":
            self.tap_watched_toggle(toggle)
        else:
            self.keys.press(toggle)
        wait_recording()
        self.keys.press(discard)
        wait_until("the recording to be discarded", lambda: status() == "Idle", 10)
        stays(
            "nothing typed, pasted, saved or copied",
            lambda: target.text == ""
            and transcript_count() == count
            and (last_transcript() or {}).get("id") == (previous or {}).get("id")
            and self.clipboard.read() == sentinel,
        )
        print(f"Toggle {toggle} then discard {discard}: states {self.states_seen()}")

    def production_default_hotkeys(self) -> None:
        """Loads the shipped Windows defaults (Hotkeys page, Developer panel:
        "Load my production defaults"): a modifier-only hold to talk and a
        bare toggle key on Release, which starts the toggle-key watcher."""
        starts = self.watcher_starts()
        self.set_bindings("load_production_hotkey_defaults")
        hold, toggle = self.chord("holdToTalk"), self.chord("toggleDictation")
        trigger = self.bindings["toggleDictation"]["trigger"]
        check(hold.modifier_only, f"The shipped hold to talk {hold} is not modifier-only")
        check(toggle.bare_key and trigger == "release", f"The shipped toggle is {toggle} on {trigger}, not a bare key on release")
        # The native shell reports no hotkey status; the note chord scenario
        # proves the chord works by pressing it.
        if not NATIVE:
            check(self.hotkey_status.get("noteChordActive"), "The note chord is not active with the shipped defaults")
        self.wait_toggle_watcher(starts, toggle, "Release")
        check(hotkey_grabbed(toggle), f"Nothing holds {toggle} as a global hotkey, so it would type into apps")
        check(not hotkey_grabbed(Q_KEY), "Q is grabbed while the toggle key is up")

    def bare_key_toggle(self) -> None:
        """Toggle on a bare key, Release trigger (the toggle-key watcher): tap
        to start, tap to stop, the dictation is pasted and the key's own
        character never reaches the app."""
        toggle = self.chord("toggleDictation")
        target = self.targets["A"]
        sentinel = "clipboard before the bare toggle key"
        self.ready(target, sentinel)
        self.use_clip("bare_toggle")
        previous, played = last_transcript(), clips_finished()
        self.tap_watched_toggle(toggle, starts=True)
        wait_recording()
        check(target.text == "", f"The toggle key typed {target.text!r} into the app")
        wait_clip_played(played)
        self.tap_watched_toggle(toggle)
        transcript = wait_new_transcript(previous)
        check_words(transcript["text"], key_words(CLIPS["bare_toggle"]), "The transcript")
        wait_until("the transcript in the focused box", lambda: target.text.strip() == transcript["text"].strip(), 5)
        wait_until("the clipboard to be restored", lambda: self.clipboard.read() == sentinel, 5)
        self.wait_q_free()
        print(f"Bare toggle {toggle}: states {self.states_seen()}")

    def note_chord(self) -> None:
        """Hold the toggle key and tap Q: a note starts instead of a dictation,
        neither key types, Q is let go with the toggle key (on the native shell
        with the recording's end) and types again, and the same chord ends the
        note, which is saved as a note and never pasted."""
        toggle = self.chord("toggleDictation")
        target = self.targets["A"]
        sentinel = "clipboard before the note chord"
        self.ready(target, sentinel)
        self.use_clip("note_chord")
        previous, played, before = last_transcript(), clips_finished(), notes()
        self.press_note_chord(toggle)
        wait_recording()
        check(target.text == "", f"The note chord typed {target.text!r} into the app")
        self.check_q_while_recording()
        wait_clip_played(played)
        self.press_note_chord(toggle)

        def saved_note():
            added = {key: text for key, text in notes().items() if key not in before}
            return next(iter(added.values()), None)

        note = wait_until("the note to be saved", saved_note, 120, 0.1)
        wait_idle()
        check_words(note, key_words(CLIPS["note_chord"]), "The note")
        check(
            (last_transcript() or {}).get("id") == (previous or {}).get("id"),
            "The note was also saved as the last dictation",
        )
        check(target.text == "", f"The note was typed or pasted into the app: {target.text!r}")
        check(self.clipboard.read() == sentinel, "The note changed the clipboard")
        self.wait_q_free()
        count = transcript_count()
        self.state_mark = self.mark_states()
        self.keys.tap(VK_Q)
        wait_until("Q to type normally after the note chord", lambda: target.text == "q", 5)
        self.nothing_started("typing Q", count)
        print(f"Note chord: note {note!r}")

    def paste_last_audio_and_note(self) -> None:
        """Paste Last Audio and Paste Last Note on their shipped keys, after a
        note and then after a dictation: into an app that takes files, into
        Windows' Notepad, which takes none, and into a real terminal. Paste
        Last Transcript is untouched by either. After a restart both still
        work, and an audio whose file is gone goes out as its text."""
        for action, letter in [("PasteLastAudio", "A"), ("PasteLastNote", "Q")]:
            # Every new installation's own, decided at its first start.
            check(log_lines(f"{action} starts as Ctrl+Alt+Shift+{letter}"), f"{action} did not get its key at the first start")
        stored = json.loads(setting_value("app_settings"))["hotkeys"]
        audio_key, note_key = Chord(stored["pasteLastAudio"]), Chord(stored["pasteLastNote"])
        check((audio_key.text, note_key.text) == ("Ctrl+Alt+A", "Ctrl+Alt+Q"), f"The keys are {audio_key} and {note_key}")
        for key_ in (audio_key, note_key):
            check(hotkey_grabbed(key_), f"Scribe does not hold {key_}")
        toggle, sentinel = self.chord("toggleDictation"), "clipboard before pasting again"
        folder = self.work / "pasted-audio"
        folder.mkdir(exist_ok=True)

        def recordings() -> list[bytes]:
            return [path.read_bytes() for path in folder.glob("*.wav")]

        def restored() -> None:
            wait_until("the clipboard to be restored", lambda: self.clipboard.read() == sentinel, 15)

        def text_in(target, chord: Chord, text: str) -> None:
            self.ready(target, sentinel)
            self.keys.press(chord)
            wait_until(f"the text of {chord} in {target.name}", lambda: target.text.strip() == text.strip(), 20)
            restored()
            stays("one paste and no stray letter", lambda: target.text.strip() == text.strip(), seen=lambda: target.text)

        def audio_in(target, wanted: Path) -> None:
            for path in folder.glob("*"):
                path.unlink()
            self.ready(target, sentinel)
            self.keys.press(audio_key)
            wait_until("the audio in the app that takes files", recordings, 20)
            restored()
            stays(
                "only the audio in the app",
                lambda: target.text == "" and recordings() == [wanted.read_bytes()],
                seen=lambda: f"text {target.text!r}, files {[path.name for path in folder.glob('*')]}",
            )

        def line_in(terminal: Terminal, chord: Chord, text: str) -> None:
            wait_idle()
            terminal.focus()
            self.clipboard.write(sentinel)
            before, changes = len(terminal.lines()), Clipboard.sequence()
            self.keys.press(chord)
            wait_until(f"{chord} to use the clipboard", lambda: Clipboard.sequence() != changes, 20)
            restored()
            self.shot(f"paste-again-terminal-{chord}")
            time.sleep(0.3)
            self.keys.tap(0x0D)
            wait_until("the line in the terminal", lambda: len(terminal.lines()) > before, 10)
            got = terminal.lines()[before:]
            check([line.strip() for line in got] == [text.strip()], f"{chord} put {got!r} into the terminal, not {text!r}")

        opened: list = []
        try:
            chat = Target("Chat", self.work, 20, top=560, takes_files=folder)
            opened.append(chat)
            notepad = Notepad(self.work, 520, 560)
            opened.append(notepad)
            terminal = Terminal(self.work, 520, 560)
            opened.append(terminal)

            before = notes()
            self.ready(chat, sentinel)
            self.use_clip("paste_again_note")
            played = clips_finished()
            self.press_note_chord(toggle)
            wait_recording()
            wait_clip_played(played)
            self.press_note_chord(toggle)
            note_id = wait_until("the note to be saved", lambda: next(iter(set(notes()) - set(before)), None), 120, 0.1)
            wait_idle()
            note = notes()[note_id]
            check_words(note, key_words(CLIPS["paste_again_note"]), "The note")

            # The note is the last thing recorded: its audio, and its text
            # where audio can't go.
            audio_in(chat, recording_of(note_id))
            self.shot("paste-again-audio")
            text_in(notepad, audio_key, note)
            self.shot("paste-again-notepad")
            text_in(notepad, note_key, note)
            line_in(terminal, audio_key, note)
            line_in(terminal, note_key, note)

            # A dictation after it, which went out as text.
            self.ready(notepad, sentinel)
            self.use_clip("paste_again_text")
            previous, played = last_transcript(), clips_finished()
            self.tap_watched_toggle(toggle, starts=True)
            wait_recording()
            wait_clip_played(played)
            self.tap_watched_toggle(toggle)
            said = wait_new_transcript(previous)
            check_words(said["text"], key_words(CLIPS["paste_again_text"]), "The transcript")
            wait_until("the transcript in Notepad", lambda: notepad.text.strip() == said["text"].strip(), 10)
            audio_in(chat, recording_of(said["id"]))
            text_in(notepad, note_key, note)
            text_in(notepad, self.chord("pasteLastTranscript"), said["text"])

            if NATIVE:
                # What History holds is enough. The Tauri app's commands and
                # state stream, which later scenarios use, would not outlive it.
                self.app.stop()
                self.app.launch()
                self.dashboard = wait_until("the window after the restart", self.app.main_window, 30)
                audio_in(chat, recording_of(said["id"]))
                text_in(notepad, note_key, note)

            # Its timer, or the user, deleted the recording.
            recording_of(said["id"]).unlink()
            gone = len(log_lines("goes out as text, not as voice: Some(Gone)"))
            text_in(chat, audio_key, said["text"])
            self.shot("paste-again-audio-gone")
            check(len(log_lines("goes out as text, not as voice: Some(Gone)")) == gone + 1, "Scribe did not say that the audio is gone")
        except Exception:
            # The run's own picture comes once these windows are closed.
            self.shot("paste-again-failed")
            front = user32.GetForegroundWindow()
            print(f"In front: {window_class(front)} {window_title(front)!r}; its focus: {window_class(focused_control(front) or 0)}")
            raise
        finally:
            for app in opened:
                app.close()

    def production_chord_hold(self) -> None:
        self.chord_hold_dictation(self.chord("holdToTalk"), "chord_hold")

    def press_trigger_toggle(self) -> None:
        """The toggle set to act on Press: the watcher restarts on the press
        edge, the recording starts while the key is still down, and in
        today's app no Q grab is made (the note chord needs Release). Each press must show up as the
        watcher's own "Toggle key pressed" line, so the toggle is proven to come
        from the watcher's press edge and not from some other path."""
        starts = self.watcher_starts()
        self.set_bindings("set_hotkey_trigger", {"action": "toggleDictation", "trigger": "press"})
        try:
            toggle = self.chord("toggleDictation")
            check(toggle.bare_key, f"The toggle is {toggle}, not a bare key")
            # The native shell has no hotkey status.
            if not NATIVE:
                check(not self.hotkey_status.get("noteChordActive"), "The note chord is still active on Press")
            self.wait_toggle_watcher(starts, toggle, "Press")
            target = self.targets["A"]
            sentinel = "clipboard before the press trigger"
            self.ready(target, sentinel)
            self.use_clip("press_trigger")
            previous, played = last_transcript(), clips_finished()
            presses = log_text().count(TOGGLE_PRESSED_LOG)
            self.keys.down(toggle.key)
            try:
                wait_until(
                    f"the watcher's {TOGGLE_PRESSED_LOG!r} line while the key is down",
                    lambda: log_text().count(TOGGLE_PRESSED_LOG) > presses,
                    5,
                    0.05,
                )
                wait_recording()
                # The native app takes Q for the recording, not for the key.
                if not NATIVE:
                    check(not hotkey_grabbed(Q_KEY), "Q was grabbed with the toggle on Press")
            finally:
                self.keys.up(toggle.key)
            check(target.text == "", f"The toggle key typed {target.text!r} into the app")
            wait_clip_played(played)
            presses = log_text().count(TOGGLE_PRESSED_LOG)
            self.keys.down(toggle.key)
            try:
                wait_until(
                    f"the watcher's {TOGGLE_PRESSED_LOG!r} line for the second press",
                    lambda: log_text().count(TOGGLE_PRESSED_LOG) > presses,
                    5,
                    0.05,
                )
                wait_until("the press to stop the recording", lambda: status() != "Recording", 10)
            finally:
                self.keys.up(toggle.key)
            transcript = wait_new_transcript(previous)
            check_words(transcript["text"], key_words(CLIPS["press_trigger"]), "The transcript")
            wait_until("the transcript in the focused box", lambda: target.text.strip() == transcript["text"].strip(), 5)
            wait_until("the clipboard to be restored", lambda: self.clipboard.read() == sentinel, 5)
            print(f"Press trigger: states {self.states_seen()}; {log_lines(TOGGLE_PRESSED_LOG)[-2:]}")
        finally:
            starts = self.watcher_starts()
            self.set_bindings("set_hotkey_trigger", {"action": "toggleDictation", "trigger": "release"})
        self.wait_toggle_watcher(starts, self.chord("toggleDictation"), "Release")

    def rebind_while_watching(self) -> None:
        """Rebinding the toggle while its watcher runs: to another bare key
        (the old key types again and starts nothing, the new key toggles),
        then to a combination with modifiers (no watcher, the new bare key
        types again, the hotkey service toggles)."""
        old = self.chord("toggleDictation")
        check(old.bare_key, f"The toggle is {old}, not a bare key")
        new_text = "K" if old.key != KEY_NAMES["k"] else "J"
        starts = self.watcher_starts()
        self.use_bindings("rebind_hotkey", {"action": "toggleDictation", "shortcut": new_text})
        new = self.chord("toggleDictation")
        self.wait_toggle_watcher(starts, new, "Release")
        check(not hotkey_grabbed(old), f"{old} is still grabbed after rebinding the toggle to {new}")
        target = self.targets["A"]
        self.ready(target, "clipboard before rebinding")
        count = transcript_count()
        self.keys.tap(old.key)
        wait_until(f"the old toggle key {old} to type normally", lambda: target.text != "", 5)
        check(target.text == "`" or old.key != VK_OEM_3, f"The old toggle key typed {target.text!r}")
        self.nothing_started(f"the old toggle key {old}", count)

        sentinel = "clipboard before the new toggle key"
        self.ready(target, sentinel)
        self.use_clip("rebind_key")
        previous, played = last_transcript(), clips_finished()
        self.tap_watched_toggle(new)
        wait_recording()
        check(target.text == "", f"The new toggle key typed {target.text!r} into the app")
        wait_clip_played(played)
        self.tap_watched_toggle(new)
        transcript = wait_new_transcript(previous)
        check_words(transcript["text"], key_words(CLIPS["rebind_key"]), "The transcript")
        wait_until("the transcript in the focused box", lambda: target.text.strip() == transcript["text"].strip(), 5)
        self.wait_q_free()

        combo_text = f"Ctrl+Alt+Shift+{new_text}"
        watchers = self.watcher_starts()
        self.use_bindings("rebind_hotkey", {"action": "toggleDictation", "shortcut": combo_text})
        combo = self.chord("toggleDictation")
        check(not self.hotkey_status.get("noteChordActive"), f"The note chord is still active with {combo}")
        check(hotkey_grabbed(combo), f"Scribe's hotkey service does not hold {combo}")
        check(not hotkey_grabbed(new), f"{new} is still grabbed after rebinding the toggle to {combo}")
        check(not hotkey_grabbed(old), f"{old} is grabbed again after rebinding the toggle to {combo}")
        stays(
            "no toggle-key watcher started for a combination",
            lambda: self.watcher_starts() == watchers,
            0.5,
        )
        self.ready(target, "clipboard before the combination")
        count = transcript_count()
        self.keys.tap(new.key)
        wait_until(f"the former toggle key {new} to type normally", lambda: target.text == new_text.lower(), 5)
        self.nothing_started(f"the former toggle key {new}", count)

        sentinel = "clipboard before the combination toggle"
        self.ready(target, sentinel)
        self.use_clip("discard")
        previous, count = last_transcript(), transcript_count()
        self.keys.press(combo)
        wait_recording()
        self.keys.press(self.chord("discardDictation"))
        wait_until("the recording to be discarded", lambda: status() == "Idle", 10)
        stays(
            "nothing typed, pasted or saved",
            lambda: target.text == "" and transcript_count() == count and self.clipboard.read() == sentinel,
        )
        self.wait_q_free()
        print(f"Combination toggle {combo}: states {self.states_seen()}")

    def open_dashboard_hotkey(self) -> None:
        """The Open Dashboard hotkey opens the dashboard hidden in the tray and
        focuses it; pressed again it hides it (dashboardHotkeyToggles)."""
        chord = self.chord("openDashboard")
        if NATIVE:
            self.open_dashboard_hotkey_native(chord)
            return
        hwnd = self.dashboard
        if user32.IsWindowVisible(hwnd):
            self.close_to_tray()
        self.keys.press(chord)
        wait_until(
            f"{chord} to open and focus the dashboard",
            lambda: user32.IsWindowVisible(hwnd) and user32.GetForegroundWindow() == hwnd,
            10,
        )
        self.shot("dashboard-hotkey-open")
        toggles = json.loads(setting_value("app_settings")).get("dashboardHotkeyToggles", True)
        self.keys.press(chord)
        if toggles:
            wait_until(f"{chord} to hide the focused dashboard again", lambda: not user32.IsWindowVisible(hwnd), 10)
        else:
            stays("the dashboard to stay open", lambda: user32.IsWindowVisible(hwnd))
            self.close_to_tray()

    def open_dashboard_hotkey_native(self, chord: Chord) -> None:
        """The native window is destroyed on close (docs/PARITY.md, close to
        tray): the hotkey builds a new one, in front and focused, and pressed
        again closes it. The window is opened once more at the end, for the
        scenarios after this one."""

        def shown() -> int | None:
            hwnd = self.app.main_window()
            return hwnd if hwnd and user32.IsWindowVisible(hwnd) else None

        hwnd = shown()
        if hwnd:
            user32.PostMessageW(hwnd, WM_CLOSE, 0, 0)
            wait_until("the window to close", lambda: shown() is None, 10)
        self.keys.press(chord)
        hwnd = wait_until(
            f"{chord} to open and focus the window",
            lambda: (h := shown()) and user32.GetForegroundWindow() == h and h,
            10,
        )
        self.shot("dashboard-hotkey-open")
        toggles = json.loads(setting_value("app_settings")).get("dashboardHotkeyToggles", True)
        self.keys.press(chord)
        if toggles:
            wait_until(f"{chord} to close the focused window again", lambda: shown() is None, 10)
            self.keys.press(chord)
        else:
            stays("the window to stay open", lambda: shown() == hwnd)
        self.dashboard = wait_until("the window open again", shown, 10)

    def restore_test_hotkeys(self) -> None:
        """Puts the test bindings back through the settings path, so the
        scenarios after this group drive the hotkey service as before."""
        if NATIVE:
            # The runner's own test bindings, through the settings and a
            # restart; chord() then reads them from HOTKEYS again.
            self.set_bindings("test_bindings")
            for action, (chord, _) in HOTKEYS.items():
                check(self.bindings[action]["shortcut"] == chord, f"{action} is {self.bindings[action]['shortcut']}, not {chord}")
            self.bindings = {}
            check(not hotkey_grabbed(Q_KEY), "Q is still grabbed")
            return
        check(self.test_hotkeys is not None, "The test bindings were never read")
        self.keys.release_all()
        wait_idle()
        self.commands.invoke("patch_settings", {"patch": {"hotkeys": self.test_hotkeys}})
        self.use_bindings("get_hotkey_status")
        for action, (chord, _) in HOTKEYS.items():
            check(self.bindings[action]["shortcut"] == chord, f"{action} is {self.bindings[action]['shortcut']}, not {chord}")
        check(not hotkey_grabbed(Q_KEY), "Q is still grabbed")
        evidence = log_lines("Toggle key watcher", "Toggle key pressed", "Toggle key released", "Note chord")
        (self.out / "hotkey-watcher-log.txt").write_text("\n".join(evidence) + "\n", encoding="utf-8")
        print(f"Watcher log lines ({len(evidence)}), also in hotkey-watcher-log.txt:")
        for line in evidence:
            print(f"  {line}")

    def rebind_and_taken_key(self) -> None:
        """Scribe's own hotkey service (scribe_desktop::hotkeys, which replaced
        the global-shortcut plugin): a rebind in Settings (the rebind_hotkey
        command the Hotkeys page calls) lets go of the old key and holds the
        new one, whose press dictates; a key another program holds is refused
        alone, in a plain sentence, and the binding it would have replaced
        stays held. Every binding is put back at the end, from a snapshot."""
        if self.commands is None:
            self.commands = AppCommands(self.app.debug_port)
        wait_idle()
        snapshot = json.loads(setting_value("app_settings"))["hotkeys"]
        self.use_bindings("get_hotkey_status")
        old_toggle = self.chord("toggleDictation")
        old_paste = self.chord("pasteLastTranscript")
        new_toggle, taken = Chord(REBOUND_TOGGLE), Chord(TAKEN_PASTE)
        check(hotkey_grabbed(old_toggle), f"Scribe does not hold its toggle {old_toggle}")
        check(not hotkey_grabbed(new_toggle), f"{new_toggle} is held before the rebind")
        failed = False
        try:
            self.rebind_then_taken_key(old_toggle, old_paste, new_toggle, taken)
        except BaseException:
            failed = True
            raise
        finally:
            # A failure while putting the bindings back must not hide the
            # scenario's own failure: it is printed, and the first one raised.
            try:
                self.put_hotkeys_back(snapshot)
            except Exception as error:
                if not failed:
                    raise
                print(f"Putting the hotkeys back after the failure also failed: {type(error).__name__}: {error}")
        check(hotkey_grabbed(old_toggle), f"Scribe does not hold {old_toggle} once it is put back")
        check(hotkey_grabbed(old_paste), f"Scribe does not hold {old_paste} once it is put back")
        check(not hotkey_grabbed(new_toggle), f"{new_toggle} is still held once the toggle is put back")

    def put_hotkeys_back(self, snapshot: dict) -> None:
        """Restores every binding from `snapshot` (the hotkeys in the saved
        settings), as restore_test_hotkeys does, and checks they are held."""
        release_runner_hotkey()
        self.keys.release_all()
        wait_idle()
        self.commands.invoke("patch_settings", {"patch": {"hotkeys": snapshot}})
        self.use_bindings("get_hotkey_status")
        for action, binding in self.bindings.items():
            wanted = snapshot.get(action)
            if isinstance(wanted, str):
                check(binding["shortcut"] == wanted, f"{action} is {binding['shortcut']} once put back, not {wanted}")

    def rebind_then_taken_key(self, old_toggle: Chord, old_paste: Chord, new_toggle: Chord, taken: Chord) -> None:
        """The checks of rebind_and_taken_key, which puts the bindings back."""
        # The rebind, then a press of the new key.
        self.use_bindings("rebind_hotkey", {"action": "toggleDictation", "shortcut": new_toggle.text})
        check(
            self.bindings["toggleDictation"]["shortcut"] == new_toggle.text,
            f"The toggle is {self.bindings['toggleDictation']['shortcut']} after the rebind, not {new_toggle}",
        )
        check(hotkey_grabbed(new_toggle), f"Scribe does not hold {new_toggle} after the rebind")
        check(not hotkey_grabbed(old_toggle), f"{old_toggle} is still held after the rebind")
        target = self.targets["A"]
        sentinel = "clipboard before the rebound toggle"
        self.prepare(target, sentinel)
        self.use_clip("rebound_combo")
        previous, played = last_transcript(), clips_finished()
        self.keys.press(new_toggle)
        wait_recording()
        wait_clip_played(played)
        self.keys.press(new_toggle)
        transcript = wait_new_transcript(previous)
        check_words(transcript["text"], key_words(CLIPS["rebound_combo"]), "The transcript")
        wait_until("the transcript in the focused box", lambda: target.text.strip() == transcript["text"].strip(), 5)
        wait_until("the clipboard to be restored", lambda: self.clipboard.read() == sentinel, 5)

        # A key another program holds: refused alone, in a plain sentence.
        check(not hotkey_grabbed(taken), f"{taken} is held before the runner takes it")
        hold_as_another_program(taken)
        try:
            log_before = log_mark()
            reply = self.commands.try_invoke("rebind_hotkey", {"action": "pasteLastTranscript", "shortcut": taken.text})
            check(reply is not None and not reply.get("ok"), f"Rebinding to {taken}, which the runner holds, succeeded: {reply}")
            error = str(reply.get("error"))
            print(f"Rebind to a taken key answered: {error}")
            expected = (
                f"Could not register {taken.text}. Another app may already be using this shortcut. "
                "Choose a different hotkey."
            )
            check(expected in error, f"The taken key's error is {error!r}, expected {expected!r}")
            check("HotKey {" not in error, f"The taken key's error shows a debug dump: {error!r}")
            logged = [line for line in log_since(log_before).splitlines() if TAKEN_LOG in line]
            check(logged, f"The log has no line saying {taken} {TAKEN_LOG!r}")
            check("HotKey {" not in logged[0], f"The log line is a debug dump: {logged[0]!r}")
            print(f"Log: {logged[0]}")
            self.use_bindings("get_hotkey_status")
            check(
                self.bindings["pasteLastTranscript"]["shortcut"] == old_paste.text,
                f"Paste is {self.bindings['pasteLastTranscript']['shortcut']} after the refused rebind, not {old_paste}",
            )
            check(hotkey_grabbed(old_paste), f"Scribe let go of {old_paste} when {taken} was refused")
            check(hotkey_grabbed(new_toggle), f"Scribe let go of {new_toggle} when {taken} was refused")
        finally:
            release_runner_hotkey()
        check(not hotkey_grabbed(taken), f"{taken} is still held once the runner let it go")

    def no_folder_mismatch(self) -> None:
        """The engine and Tauri resolved the same folders at startup: the app
        logs "The engine's folder differs from Tauri's" otherwise (user data
        could then be written to one folder and deleted from another)."""
        folder_mismatch.check_log(log_text())

    def log_file_in_place(self) -> None:
        """The log is where tauri-plugin-log wrote it and in its line format
        (scribe_desktop::logging since Phase 2 step 1): `Scribe Dev.log` in the
        app's log folder, with the startup line as
        `[YYYY-MM-DD][HH:MM:SS][INFO][app_lib] Scribe setup complete`. Without
        this, a log written elsewhere would leave the other log checks
        passing on nothing."""
        path = LOG_DIR / "Scribe Dev.log"
        check(path.is_file(), f"{path} does not exist (log folder holds {sorted(p.name for p in LOG_DIR.glob('*'))})")
        text = path.read_text(encoding="utf-8", errors="replace")
        check("\r\n" not in text, "the log has Windows line ends; the plugin wrote a bare \\n")
        if NATIVE:
            # The same logger (scribe_desktop::logging), so the same file name
            # and line format; the native shell's startup line is its own
            # (native/src/main.rs).
            line = re.compile(
                r"^\[\d{4}-\d{2}-\d{2}\]\[\d{2}:\d{2}:\d{2}\]\[INFO\]\[scribe_native\] Scribe Dev \S+ started \(native shell, ",
                re.M,
            )
            check(line.search(text) is not None, f"no native startup line ('Scribe Dev <version> started (native shell, ...') in the log's format in {path}")
        else:
            line = re.compile(r"^\[\d{4}-\d{2}-\d{2}\]\[\d{2}:\d{2}:\d{2}\]\[INFO\]\[app_lib\] Scribe setup complete$", re.M)
            check(line.search(text) is not None, f"no 'Scribe setup complete' line in the plugin's format in {path}")
        print(f"{path.name}: {len(text.splitlines())} lines, startup line in place")

    def hotkey_evidence(self, held: list[int]) -> str:
        """What a failed hotkey scenario saw, for its report."""
        lines = [f"Keys held at the failure (now released): {[f'0x{vk:X}' for vk in held]}"]
        for name, target in self.targets.items():
            try:
                lines.append(f"Target {name} text: {target.text!r}")
            except OSError as error:
                lines.append(f"Target {name} text unreadable: {error}")
        lines.append(f"States since the scenario's last mark: {self.states_seen()}")
        lines.append(f"Status: {read_status()}")
        lines.append("Log tail:")
        lines += [f"  {line}" for line in log_text().splitlines()[-25:]]
        return "\n".join(lines)

    # -- driver ------------------------------------------------------------

    def scenario(self, name: str, body, evidence: bool = False) -> bool:
        started = time.monotonic()
        method = getattr(body, "__name__", "")
        if NATIVE and method in NATIVE_SKIPS:
            # Not run, and not counted as passed: the table says SKIP and why.
            self.results.append((name, None, f"skipped on the native shell: {NATIVE_SKIPS[method]}", 0.0))
            print(f"SKIP {name}: {NATIVE_SKIPS[method]}", flush=True)
            return False
        known = NATIVE_KNOWN.get(method) if NATIVE else None
        try:
            body()
            if known:
                detail = f"listed as a known native fault ({known[0]}) but it passed: take it off NATIVE_KNOWN"
                self.results.append((name, False, detail, time.monotonic() - started))
                print(f"FAIL {name}: {detail}", flush=True)
                return False
            self.results.append((name, True, "", time.monotonic() - started))
            print(f"PASS {name} ({time.monotonic() - started:.1f} s)", flush=True)
            return True
        except Exception as error:
            held = self.keys.release_all()
            detail = f"{type(error).__name__}: {error}"
            if known_fault(known, error):
                self.results.append((name, None, f"known native fault ({known[0]}): {detail}", time.monotonic() - started))
                print(f"KNOWN {name}: {known[0]}: {detail}", flush=True)
                return False
            if known:
                detail = (
                    f"a known native fault was expected (every one of {known[1]!r}, none of {known[2]!r}) "
                    f"but it failed another way: {detail}"
                )
            self.results.append((name, False, detail, time.monotonic() - started))
            print(f"FAIL {name}: {detail}", flush=True)
            traceback.print_exc()
            if evidence:
                print(self.hotkey_evidence(held), flush=True)
            self.shot(f"failed-{re.sub(r'[^a-z0-9]+', '-', name.lower())}")
            return False
        finally:
            self.keys.release_all()

    def default_hotkey_group(self) -> None:
        # On the native shell the connection is skipped (no hotkey commands);
        # the bindings go in through the settings and a restart
        # (set_bindings), and only the live rebind is a SKIP, with its reason.
        if not self.scenario("Default hotkeys: the app's hotkey commands and state stream", self.hotkeys_connect, True) and not NATIVE:
            return
        for name, body in [
            ("Default hotkeys (this build's own): modifier-only hold to talk, toggle and discard", self.dev_default_hotkeys),
            ("Default hotkeys (shipped): load them, the toggle-key watcher starts", self.production_default_hotkeys),
            ("Default hotkeys: Paste last held past the key repeat types no stray letters", self.held_paste_last),
            ("Default hotkeys: Transform held past the key repeat keeps the selection", self.held_transform),
            ("Default hotkeys: bare toggle key on Release types nothing and pastes the dictation", self.bare_key_toggle),
            ("Default hotkeys: over a full-screen game, the bare toggle key never takes the foreground", self.bare_toggle_keeps_the_game_in_front),
            ("Default hotkeys: hold the toggle key and tap Q for a note", self.note_chord),
            (
                "Default hotkeys: Paste last audio and Paste last note, in a chat, Notepad and a terminal",
                self.paste_last_audio_and_note,
            ),
            ("Default hotkeys: modifier-only hold to talk, a short tap starts nothing", self.production_chord_hold),
            ("Default hotkeys: toggle on the Press trigger", self.press_trigger_toggle),
            ("Default hotkeys: rebind the watched toggle to a bare key, then a combination", self.rebind_while_watching),
            ("Default hotkeys: Open Dashboard opens and hides the dashboard", self.open_dashboard_hotkey),
        ]:
            self.scenario(name, body, True)
        self.scenario("Default hotkeys: put the test bindings back", self.restore_test_hotkeys, True)

    def run(self) -> int:
        try:
            self.scenario("Setup: self-test, test settings, launch", self.setup)
            if self.results[-1][1]:
                for name, body in [
                    ("Keep the speech model loaded: it loads at startup", self.model_loads_at_startup),
                    ("Closing the dashboard hides it to the tray", self.close_to_tray),
                    ("The windows are per-monitor DPI aware (V2)", self.windows_are_per_monitor_dpi_aware),
                    ("A second launch brings the window forward and exits", self.second_launch_brings_the_window_forward),
                    ("A second launch with `toggle` runs the dictation", self.second_launch_toggles_dictation),
                    ("Launch at startup writes and removes this copy's own sign-in entry", self.launch_at_startup_entry),
                    ("Launch at startup: an entry the autostart plugin wrote is switched off and on", self.plugin_sign_in_entry_is_migrated),
                    ("The notify command shows a notification and open_link refuses anything but https", self.notify_and_link_commands),
                    ("Windows shows no macOS and Linux paused notice and still checks for updates", self.windows_is_not_paused),
                    ("Open logs folder shows the folder in File Explorer", self.open_logs_folder_shows_a_window),
                    ("Toggle dictation pastes and restores the clipboard", self.toggle_paste_restores_clipboard),
                    ("Hold to talk", self.hold_to_talk),
                    ("A slow app still pastes the dictation", self.slow_app_paste),
                    ("An app that ignores the paste: the text stays copied and the user is told", self.ignored_paste),
                    ("A program that reads every clipboard change never ends a paste early", self.clipboard_reader_running),
                    ("A program that keeps asking for the clipboard never ends a paste early", self.persistent_clipboard_reader_running),
                    ("A clipboard another program holds: the text arrives, the clipboard is left alone", self.clipboard_held_by_another_program),
                    ("Output mode: Save Only", self.save_only),
                    ("Output mode: Copy to Clipboard", self.copy_clipboard),
                    ("Output mode: Copy + Paste", self.copy_and_paste),
                    ("Typed insertion leaves the clipboard untouched", self.direct_insert),
                    ("Switching apps mid-dictation pastes into the app in front at the stop", self.switch_apps),
                    ("Switching apps after the stop, before the paste, pastes nowhere", self.switch_after_stop),
                    ("Another window of the same app, after the stop: copied, not pasted", self.another_window_of_the_same_app),
                    ("A dialog of the window the dictation stopped in takes the text", self.dialog_of_the_same_window),
                    ("With the window closed, a failed copy and a failed Transform raise a notification", self.failures_are_told_with_the_window_closed),
                    ("Paste last transcript", self.paste_last),
                    ("Discard a dictation", self.discard),
                    ("Muted microphone: toggle records nothing and says why; unmuted it works", self.muted_mic_toggle),
                    ("Microphone blocked for desktop apps: hold to talk records nothing", self.blocked_mic_hold),
                    ("No microphone: toggle records nothing and says why", self.missing_mic),
                    ("A microphone that sent only digital silence: no transcript, says check the mute switch", self.silent_mic),
                    ("Leading digital silence then speech is transcribed as usual", self.leading_silence_then_speech),
                    ("A learned microphone's mute switch: the recording ends by itself at the press", self.mute_switch_at_the_press),
                    ("A microphone unplugged mid-dictation: ends at once, what was said is kept", self.microphone_unplugged_mid_dictation),
                    ("Nothing said with a working microphone: nothing typed, the recording kept", self.nothing_said),
                    ("Over a full-screen game: an empty toggle never takes the foreground", self.empty_toggle_keeps_the_game_in_front),
                    ("Over a full-screen game: a dictation that pastes never takes the foreground", self.pasted_dictation_keeps_the_game_in_front),
                    ("Over a full-screen game: the fallback microphone never takes the foreground", self.microphone_fallback_keeps_the_game_in_front),
                    ("Over a full-screen game: the open dashboard never comes forward", self.dashboard_open_keeps_the_game_in_front),
                    ("Over a full-screen game: a click on the pill goes to the game", self.pill_click_over_a_game_goes_to_the_game),
                    ("Over a full-screen game: a drag on the pill goes to the game", self.pill_drag_over_a_game_goes_to_the_game),
                    ("Transform Selection with a local AI server", self.transform_selection),
                    ("Transform Selection leaves something copied meanwhile alone", self.copy_during_a_transform),
                ]:
                    self.scenario(name, body)
                self.default_hotkey_group()
                for name, body in [
                    # After every full-screen game scenario: a click on the
                    # pill over a normal window may activate it, as it always
                    # has, and would leave it Scribe's active window.
                    ("Over a normal window: a click on the pill stops the dictation", self.pill_click_over_a_window_stops),
                    (
                        "Over a normal window: a stop from the pill pastes into the app the user is in",
                        self.pill_click_pastes_into_the_app,
                    ),
                    (
                        "Scribe's own window in front at the stop: the text goes to the app the user was in",
                        self.scribe_window_in_front_at_the_stop,
                    ),
                    ("Over a normal window: a drag moves the pill and the dictation goes on", self.pill_drag_over_a_window_moves_it),
                    # Native only: it proves the native pill's foreground
                    # hook; today's app runs the same logic, checked by the
                    # scenarios above.
                    *(
                        [
                            (
                                "A game brought to the front while the pill shows: it lets clicks through, then takes them again",
                                self.pill_follows_a_game_brought_to_the_front,
                            )
                        ]
                        if NATIVE
                        else []
                    ),
                    (
                        "Hotkeys: a rebind in Settings holds the new key, which dictates; a key another app holds is refused alone",
                        self.rebind_and_taken_key,
                    ),
                    ("Keep the speech model loaded off: loads on dictation, unloads after a minute", self.keep_loaded_off),
                    ("Parakeet v3: switch engines, dictate, never both loaded", self.parakeet_engine),
                    ("Never two speech models in memory at once", self.never_two_models),
                    # Last: it ends the app.
                    ("A hard kill takes the speech model down with Scribe", self.hard_kill_stops_speech_engine),
                ]:
                    self.scenario(name, body)
                # After the hard kill: the log it read is complete, and the
                # app no longer needs to be running.
                self.scenario("The app log is Scribe Dev.log, in its usual folder and format", self.log_file_in_place)
                self.scenario("The engine's folders match Tauri's (app log)", self.no_folder_mismatch)
                self.scenario(
                    "An installed copy sends its notifications as the app and Windows keeps them",
                    self.installed_copy_sends_as_the_app,
                )
                # Last: it starts Scribe again and ends it with an update.
                self.scenario(
                    "An update found mid-dictation waits for it, then shuts Scribe down before the installer starts",
                    self.update_waits_for_the_dictation,
                )
        finally:
            self.keys.release_all()
            if self.states:
                self.states.close()
            if self.commands:
                self.commands.close()
            self.monitor.stop()
            self.app.stop()
            for target in self.targets.values():
                target.close()
            (self.out / "llm-requests.json").write_text(json.dumps(self.ai.requests, indent=2), encoding="utf-8")

        lines = ["## Windows end-to-end", "", "| Scenario | Result | Time | Details |", "|---|---|---|---|"]
        for name, ok, detail, seconds in self.results:
            said = "PASS" if ok else "FAIL" if ok is False else "KNOWN" if detail.startswith("known") else "SKIP"
            lines.append(f"| {name} | {said} | {seconds:.1f} s | {detail.replace('|', '/')} |")
        failed = sum(1 for result in self.results if result[1] is False)
        lines += ["", f"{failed} of {len(self.results)} failed."]
        report = "\n".join(lines)
        print(report)
        (self.out / "results.md").write_text(report + "\n", encoding="utf-8")
        summary = os.environ.get("GITHUB_STEP_SUMMARY")
        if summary:
            with open(summary, "a", encoding="utf-8") as handle:
                handle.write(report + "\n")
        return 1 if failed else 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--exe", required=True, help="the Scribe Dev executable built with --features e2e-audio")
    parser.add_argument("--fixtures", required=True, help="app/src-tauri/tests/fixtures")
    parser.add_argument("--out", required=True, help="where results, screenshots and work files go")
    parser.add_argument(
        "--webview-debug-port",
        type=int,
        default=9222,
        help="the WebView2 remote debugging port the test build opens (webview_debug_config.py)",
    )
    parser.add_argument(
        "--update-dir",
        help="the signed stand-in installer (installer.exe and installer.exe.sig) the update scenario serves",
    )
    parser.add_argument(
        "--overwrite-scribe-dev-profile",
        action="store_true",
        help="run outside GitHub Actions, accepting that this machine's Scribe Dev settings, history and hotkeys are overwritten",
    )
    parser.add_argument(
        "--native-data-dir",
        help="run against the native Windows shell (native/, built with --features e2e-audio) in this data folder "
        "of its own; the scenarios that need the web view or the Tauri app are listed as skipped",
    )
    args = parser.parse_args()
    if args.native_data_dir:
        use_native_folder(Path(args.native_data_dir))
    if not os.environ.get("GITHUB_ACTIONS") and not args.overwrite_scribe_dev_profile:
        print(
            "Refusing to run: this test uses the real Scribe Dev profile on this machine "
            f"({DATA_DIR} and {CACHE_DIR}). It rewrites its settings and hotkeys, adds dictations and notes "
            "to its history, and kills Scribe Dev. It is meant for a disposable GitHub Actions runner. "
            "Pass --overwrite-scribe-dev-profile to run it here anyway.",
            file=sys.stderr,
        )
        return 2
    return Run(args).run()


if __name__ == "__main__":
    sys.exit(main())
