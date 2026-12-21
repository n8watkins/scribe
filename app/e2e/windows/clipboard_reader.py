"""A program that reads every clipboard change, for the end-to-end test: a
clipboard manager or remote-control tool that ignores the formats asking it
not to. In its own process, like a real one.

It reads the text the moment Windows says the clipboard changed, and with
--retries reads again every 100 ms while it gets nothing, so its read can also
land after a paste's keystroke. What it got (or None) goes to --log, one JSON
line per attempt. Runs until it is killed.
"""

from __future__ import annotations

import argparse
import ctypes
import json
import time
from ctypes import wintypes
from pathlib import Path

CF_UNICODETEXT = 13
WM_CLIPBOARDUPDATE = 0x031D
HWND_MESSAGE = -3

user32 = ctypes.WinDLL("user32", use_last_error=True)
kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
user32.CreateWindowExW.argtypes = [
    wintypes.DWORD, wintypes.LPCWSTR, wintypes.LPCWSTR, wintypes.DWORD,
    ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_int,
    wintypes.HWND, wintypes.HMENU, wintypes.HINSTANCE, wintypes.LPVOID,
]  # fmt: skip
user32.CreateWindowExW.restype = wintypes.HWND
user32.AddClipboardFormatListener.argtypes = [wintypes.HWND]
user32.GetMessageW.argtypes = [ctypes.POINTER(wintypes.MSG), wintypes.HWND, wintypes.UINT, wintypes.UINT]
user32.OpenClipboard.argtypes = [wintypes.HWND]
user32.GetClipboardData.argtypes = [wintypes.UINT]
user32.GetClipboardData.restype = wintypes.HANDLE
user32.IsClipboardFormatAvailable.argtypes = [wintypes.UINT]
kernel32.GlobalLock.argtypes = [wintypes.HGLOBAL]
kernel32.GlobalLock.restype = wintypes.LPVOID
kernel32.GlobalUnlock.argtypes = [wintypes.HGLOBAL]


def read(window: int) -> str | None:
    for _ in range(20):
        if user32.OpenClipboard(window):
            break
        time.sleep(0.005)
    else:
        return None
    try:
        handle = user32.GetClipboardData(CF_UNICODETEXT)
        if not handle:
            return None
        pointer = kernel32.GlobalLock(handle)
        if not pointer:
            return None
        try:
            return ctypes.wstring_at(pointer)
        finally:
            kernel32.GlobalUnlock(handle)
    finally:
        user32.CloseClipboard()


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--log", required=True)
    parser.add_argument("--retries", type=int, default=0)
    args = parser.parse_args()
    window = user32.CreateWindowExW(0, "STATIC", "scribe-e2e-reader", 0, 0, 0, 0, 0, HWND_MESSAGE, None, None, None)
    if not window or not user32.AddClipboardFormatListener(window):
        raise OSError(f"Could not listen to the clipboard: {ctypes.get_last_error()}")
    with Path(args.log).open("a", encoding="utf-8", buffering=1) as log:
        log.write(json.dumps({"ready": True}) + "\n")
        message = wintypes.MSG()
        # The listener's message is posted, so it comes out of GetMessage.
        while user32.GetMessageW(ctypes.byref(message), None, 0, 0) > 0:
            if message.message != WM_CLIPBOARDUPDATE or not user32.IsClipboardFormatAvailable(CF_UNICODETEXT):
                continue
            for attempt in range(args.retries + 1):
                if attempt:
                    time.sleep(0.1)
                text = read(window)
                log.write(json.dumps({"text": text, "attempt": attempt}) + "\n")
                if text is not None:
                    break


if __name__ == "__main__":
    main()
