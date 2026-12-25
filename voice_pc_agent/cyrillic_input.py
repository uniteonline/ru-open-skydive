"""Native Windows Cyrillic typing and RU-layout-safe physical hotkey engine.

Why this exists:
  Standard Python automation tools (like `pyautogui.write()`) map characters to
  US-QWERTY virtual keys, causing Cyrillic text (`А-Яа-яЁё`) to be dropped or
  garbled on Russian Windows layouts (`ЙЦУКЕН`), and even breaking shortcuts
  like `Ctrl+C` / `Ctrl+V`.

Solution:
  1. Text typing uses Win32 `SendInput` with `KEYEVENTF_UNICODE` and exact
     UTF-16LE code units (handling Cyrillic, punctuation `«»—№₽`, and Unicode
     surrogate pairs like emoji cleanly regardless of active keyboard layout).
  2. Hotkeys use physical virtual-key codes (`RU_LAYOUT_SAFE_VK`) so `Ctrl+C`,
     `Ctrl+V`, `Ctrl+A`, `Alt+Tab`, and `Win+D` work identically in RU and EN.
"""

from __future__ import annotations

import ctypes
import struct
import sys
import time
from typing import Any

# Win32 SendInput constants
INPUT_MOUSE = 0
INPUT_KEYBOARD = 1
INPUT_HARDWARE = 2

KEYEVENTF_EXTENDEDKEY = 0x0001
KEYEVENTF_KEYUP = 0x0002
KEYEVENTF_UNICODE = 0x0004

MOUSEEVENTF_LEFTDOWN = 0x0002
MOUSEEVENTF_LEFTUP = 0x0004
MOUSEEVENTF_RIGHTDOWN = 0x0008
MOUSEEVENTF_RIGHTUP = 0x0010
MOUSEEVENTF_WHEEL = 0x0800

CF_UNICODETEXT = 13
GMEM_MOVEABLE = 0x0002

# Physical virtual-key codes safe under Russian (ЙЦУКЕН) and English keyboard layouts
RU_LAYOUT_SAFE_VK: dict[str, int] = {
    # Modifiers
    "shift": 0x10,
    "ctrl": 0x11,
    "control": 0x11,
    "alt": 0x12,
    "win": 0x5B,
    "lwin": 0x5B,
    "super": 0x5B,
    "meta": 0x5B,
    # Control & navigation keys
    "backspace": 0x08,
    "tab": 0x09,
    "enter": 0x0D,
    "return": 0x0D,
    "esc": 0x1B,
    "escape": 0x1B,
    "space": 0x20,
    "pageup": 0x21,
    "pgup": 0x21,
    "pagedown": 0x22,
    "pgdn": 0x22,
    "end": 0x23,
    "home": 0x24,
    "left": 0x25,
    "up": 0x26,
    "right": 0x27,
    "down": 0x28,
    "insert": 0x2D,
    "delete": 0x2E,
    "del": 0x2E,
    # Media keys
    "volume_mute": 0xAD,
    "volume_down": 0xAE,
    "volume_up": 0xAF,
    "media_next": 0xB0,
    "media_prev": 0xB1,
    "media_stop": 0xB2,
    "media_play_pause": 0xB3,
    # Digits 0..9
    **{str(d): 0x30 + d for d in range(10)},
    # Physical Latin key positions A..Z (0x41..0x5A) — layout-independent for Ctrl+C/V/A/Z
    **{chr(ord("a") + i): 0x41 + i for i in range(26)},
    # Function keys F1..F12 (0x70..0x7B)
    **{f"f{i}": 0x6F + i for i in range(1, 13)},
}

_EXTENDED_VKS: frozenset[int] = frozenset(
    {
        0x21,
        0x22,
        0x23,
        0x24,
        0x25,
        0x26,
        0x27,
        0x28,
        0x2D,
        0x2E,
        0x5B,
        0xAD,
        0xAE,
        0xAF,
        0xB0,
        0xB1,
        0xB2,
        0xB3,
    }
)

# Exact pointer-width unsigned int so Win32 INPUT struct size matches 40 bytes on x64 / 28 bytes on x86.
_ULONG_PTR = ctypes.c_uint64 if ctypes.sizeof(ctypes.c_void_p) == 8 else ctypes.c_uint32


class _MOUSEINPUT(ctypes.Structure):
    _fields_ = [
        ("dx", ctypes.c_long),
        ("dy", ctypes.c_long),
        ("mouseData", ctypes.c_uint32),
        ("dwFlags", ctypes.c_uint32),
        ("time", ctypes.c_uint32),
        ("dwExtraInfo", _ULONG_PTR),
    ]


class _KEYBDINPUT(ctypes.Structure):
    _fields_ = [
        ("wVk", ctypes.c_uint16),
        ("wScan", ctypes.c_uint16),
        ("dwFlags", ctypes.c_uint32),
        ("time", ctypes.c_uint32),
        ("dwExtraInfo", _ULONG_PTR),
    ]


class _HARDWAREINPUT(ctypes.Structure):
    _fields_ = [
        ("uMsg", ctypes.c_uint32),
        ("wParamL", ctypes.c_uint16),
        ("wParamH", ctypes.c_uint16),
    ]


class _INPUT_UNION(ctypes.Union):
    _fields_ = [
        ("mi", _MOUSEINPUT),
        ("ki", _KEYBDINPUT),
        ("hi", _HARDWAREINPUT),
    ]


class _INPUT(ctypes.Structure):
    _anonymous_ = ("_union",)
    _fields_ = [
        ("type", ctypes.c_uint32),
        ("_union", _INPUT_UNION),
    ]


def encode_utf16_code_units(text: str) -> list[int]:
    """Encode arbitrary Unicode text into unsigned 16-bit UTF-16LE code units for Win32 `SendInput`.

    Properly preserves Cyrillic (`А-Яа-яЁё`), Russian typography (`«»—№₽`),
    and supplementary-plane Unicode characters (e.g. emoji as UTF-16 surrogate pairs).
    """
    if not text:
        return []
    raw = text.encode("utf-16-le")
    count = len(raw) // 2
    return list(struct.unpack(f"<{count}H", raw))


def parse_hotkey_combo(combo: str) -> list[int]:
    """Parse a combo string like `'ctrl+c'`, `'alt+tab'`, or `'win+d'` into physical VK codes."""
    if not combo or not combo.strip():
        raise ValueError("Hotkey combo must be a non-empty string.")
    parts = [part.strip().lower() for part in combo.split("+") if part.strip()]
    if not parts:
        raise ValueError(f"Invalid hotkey combo: {combo!r}")

    vk_codes: list[int] = []
    for key_name in parts:
        if key_name not in RU_LAYOUT_SAFE_VK:
            raise ValueError(
                f"Unknown key {key_name!r} in hotkey combo {combo!r}. "
                f"Use physical key names from RU_LAYOUT_SAFE_VK (e.g. 'ctrl+c', 'alt+tab', 'win+d')."
            )
        vk_codes.append(RU_LAYOUT_SAFE_VK[key_name])
    return vk_codes


def _send_win32_inputs(inputs: list[_INPUT]) -> int:
    if not inputs:
        return 0
    arr_type = _INPUT * len(inputs)
    arr = arr_type(*inputs)
    sent = int(ctypes.windll.user32.SendInput(len(inputs), ctypes.byref(arr), ctypes.sizeof(_INPUT)))
    return sent


def get_clipboard_text() -> str | None:
    """Read current UTF-16 text from the Windows clipboard (returns `None` if unavailable/non-text)."""
    if sys.platform != "win32":
        return None
    user32 = ctypes.windll.user32
    kernel32 = ctypes.windll.kernel32
    user32.GetClipboardData.argtypes = [ctypes.c_uint]
    user32.GetClipboardData.restype = ctypes.c_void_p
    kernel32.GlobalLock.argtypes = [ctypes.c_void_p]
    kernel32.GlobalLock.restype = ctypes.c_void_p
    kernel32.GlobalUnlock.argtypes = [ctypes.c_void_p]
    kernel32.GlobalUnlock.restype = ctypes.c_bool

    if not user32.OpenClipboard(None):
        return None
    try:
        handle = user32.GetClipboardData(CF_UNICODETEXT)
        if not handle:
            return None
        ptr = kernel32.GlobalLock(handle)
        if not ptr:
            return None
        try:
            return ctypes.wstring_at(ptr)
        finally:
            kernel32.GlobalUnlock(handle)
    finally:
        user32.CloseClipboard()


def set_clipboard_text(text: str, dry_run: bool = False) -> dict[str, Any]:
    """Place UTF-16 text onto the Windows clipboard (or simulate cleanly in `dry_run` mode)."""
    if dry_run:
        return {
            "ok": True,
            "dry_run": True,
            "chars": len(text),
            "platform": sys.platform,
        }
    if sys.platform != "win32":
        return {
            "ok": False,
            "dry_run": False,
            "error": "Native Win32 clipboard requires Windows (use dry_run=True on non-Windows).",
        }

    user32 = ctypes.windll.user32
    kernel32 = ctypes.windll.kernel32
    kernel32.GlobalAlloc.argtypes = [ctypes.c_uint, ctypes.c_size_t]
    kernel32.GlobalAlloc.restype = ctypes.c_void_p
    kernel32.GlobalLock.argtypes = [ctypes.c_void_p]
    kernel32.GlobalLock.restype = ctypes.c_void_p
    kernel32.GlobalUnlock.argtypes = [ctypes.c_void_p]
    kernel32.GlobalUnlock.restype = ctypes.c_bool
    user32.SetClipboardData.argtypes = [ctypes.c_uint, ctypes.c_void_p]
    user32.SetClipboardData.restype = ctypes.c_void_p

    encoded = (text + "\x00").encode("utf-16-le")
    if not user32.OpenClipboard(None):
        return {"ok": False, "dry_run": False, "error": "Failed to open Windows clipboard."}
    try:
        user32.EmptyClipboard()
        hglobal = kernel32.GlobalAlloc(GMEM_MOVEABLE, len(encoded))
        if not hglobal:
            return {"ok": False, "dry_run": False, "error": "GlobalAlloc failed for clipboard."}
        ptr = kernel32.GlobalLock(hglobal)
        if not ptr:
            return {"ok": False, "dry_run": False, "error": "GlobalLock failed for clipboard."}
        try:
            ctypes.memmove(ptr, encoded, len(encoded))
        finally:
            kernel32.GlobalUnlock(hglobal)
        user32.SetClipboardData(CF_UNICODETEXT, hglobal)
    finally:
        user32.CloseClipboard()

    return {"ok": True, "dry_run": False, "chars": len(text), "platform": "win32"}


def type_russian_text(
    text: str,
    method: str = "sendinput",
    dry_run: bool = False,
) -> dict[str, Any]:
    """Type Russian/Unicode text safely regardless of active Windows keyboard layout.

    Args:
        text: Text to type (Cyrillic, Latin, punctuation, emoji).
        method: `"sendinput"` (Win32 `KEYEVENTF_UNICODE`) or `"clipboard"` (clipboard + `Ctrl+V`).
        dry_run: If True, encodes code units and logs without sending OS input events.
    """
    normalized_method = method.strip().lower()
    if normalized_method not in {"sendinput", "clipboard"}:
        raise ValueError(f"Unsupported typing method {method!r}. Expected 'sendinput' or 'clipboard'.")

    code_units = encode_utf16_code_units(text)
    preview = text if len(text) <= 80 else f"{text[:77]}..."

    if dry_run:
        return {
            "ok": True,
            "method": normalized_method,
            "dry_run": True,
            "chars": len(text),
            "code_units": len(code_units),
            "text_preview": preview,
        }

    if sys.platform != "win32":
        return {
            "ok": False,
            "method": normalized_method,
            "dry_run": False,
            "chars": len(text),
            "code_units": len(code_units),
            "error": (
                "Win32 SendInput доступен только в Windows. "
                "На Linux/macOS используйте --dry-run для тестов или настройте xdotool/pbcopy."
            ),
        }

    if normalized_method == "clipboard":
        previous_clip = get_clipboard_text()
        clip_res = set_clipboard_text(text, dry_run=False)
        if not clip_res.get("ok"):
            return clip_res
        time.sleep(0.03)
        paste_res = send_hotkey_combo("ctrl+v", dry_run=False)
        restored = False
        if previous_clip is not None:
            time.sleep(0.08)
            restored = bool(set_clipboard_text(previous_clip, dry_run=False).get("ok"))
        return {
            "ok": bool(paste_res.get("ok")),
            "method": "clipboard",
            "dry_run": False,
            "chars": len(text),
            "code_units": len(code_units),
            "clipboard_restored": restored,
            "text_preview": preview,
        }

    events: list[_INPUT] = []
    for unit in code_units:
        if unit == 0x000A:  # Newline -> physical VK_RETURN for universal app compatibility
            vk = RU_LAYOUT_SAFE_VK["enter"]
            events.append(_INPUT(type=INPUT_KEYBOARD, ki=_KEYBDINPUT(wVk=vk, wScan=0, dwFlags=0)))
            events.append(
                _INPUT(
                    type=INPUT_KEYBOARD,
                    ki=_KEYBDINPUT(wVk=vk, wScan=0, dwFlags=KEYEVENTF_KEYUP),
                )
            )
            continue
        events.append(
            _INPUT(
                type=INPUT_KEYBOARD,
                ki=_KEYBDINPUT(wVk=0, wScan=unit, dwFlags=KEYEVENTF_UNICODE),
            )
        )
        events.append(
            _INPUT(
                type=INPUT_KEYBOARD,
                ki=_KEYBDINPUT(wVk=0, wScan=unit, dwFlags=KEYEVENTF_UNICODE | KEYEVENTF_KEYUP),
            )
        )

    sent = _send_win32_inputs(events)
    return {
        "ok": sent == len(events),
        "method": "sendinput",
        "dry_run": False,
        "chars": len(text),
        "code_units": len(code_units),
        "events_sent": sent,
        "text_preview": preview,
    }


def send_hotkey_combo(combo: str, dry_run: bool = False) -> dict[str, Any]:
    """Send a layout-independent physical hotkey combination (e.g. `'ctrl+c'`, `'alt+tab'`, `'win+d'`)."""
    vk_codes = parse_hotkey_combo(combo)
    if dry_run:
        return {
            "ok": True,
            "combo": combo.strip().lower(),
            "vk_codes": vk_codes,
            "dry_run": True,
        }

    if sys.platform != "win32":
        return {
            "ok": False,
            "combo": combo.strip().lower(),
            "vk_codes": vk_codes,
            "dry_run": False,
            "error": "Win32 physical hotkey SendInput доступен только в Windows.",
        }

    events: list[_INPUT] = []
    for vk in vk_codes:
        flags = KEYEVENTF_EXTENDEDKEY if vk in _EXTENDED_VKS else 0
        events.append(_INPUT(type=INPUT_KEYBOARD, ki=_KEYBDINPUT(wVk=vk, wScan=0, dwFlags=flags)))
    for vk in reversed(vk_codes):
        flags = KEYEVENTF_KEYUP | (KEYEVENTF_EXTENDEDKEY if vk in _EXTENDED_VKS else 0)
        events.append(_INPUT(type=INPUT_KEYBOARD, ki=_KEYBDINPUT(wVk=vk, wScan=0, dwFlags=flags)))

    sent = _send_win32_inputs(events)
    return {
        "ok": sent == len(events),
        "combo": combo.strip().lower(),
        "vk_codes": vk_codes,
        "events_sent": sent,
        "dry_run": False,
    }


def mouse_click(
    x: int,
    y: int,
    *,
    double: bool = False,
    button: str = "left",
    dry_run: bool = False,
) -> dict[str, Any]:
    """Move cursor to physical pixel `(x, y)` and click via Win32 `ctypes` (zero `pyautogui` needed)."""
    btn = button.strip().lower()
    if btn not in {"left", "right"}:
        raise ValueError(f"Unsupported mouse button: {button!r}")

    if dry_run:
        return {
            "ok": True,
            "action": "double_click" if double else "click",
            "x": int(x),
            "y": int(y),
            "button": btn,
            "dry_run": True,
        }

    if sys.platform != "win32":
        return {
            "ok": False,
            "action": "double_click" if double else "click",
            "x": int(x),
            "y": int(y),
            "button": btn,
            "dry_run": False,
            "error": "Win32 mouse_click доступен только в Windows.",
        }

    ctypes.windll.user32.SetCursorPos(int(x), int(y))
    down_flag = MOUSEEVENTF_LEFTDOWN if btn == "left" else MOUSEEVENTF_RIGHTDOWN
    up_flag = MOUSEEVENTF_LEFTUP if btn == "left" else MOUSEEVENTF_RIGHTUP

    clicks = 2 if double else 1
    total_sent = 0
    for idx in range(clicks):
        batch = [
            _INPUT(type=INPUT_MOUSE, mi=_MOUSEINPUT(dwFlags=down_flag)),
            _INPUT(type=INPUT_MOUSE, mi=_MOUSEINPUT(dwFlags=up_flag)),
        ]
        total_sent += _send_win32_inputs(batch)
        if idx == 0 and double:
            time.sleep(0.05)

    return {
        "ok": total_sent == clicks * 2,
        "action": "double_click" if double else "click",
        "x": int(x),
        "y": int(y),
        "button": btn,
        "events_sent": total_sent,
        "dry_run": False,
    }


def mouse_scroll(delta: int, dry_run: bool = False) -> dict[str, Any]:
    """Scroll mouse wheel vertically (`delta > 0` scrolls up, `delta < 0` scrolls down)."""
    wheel_units = int(delta)
    if dry_run:
        return {"ok": True, "action": "scroll", "delta": wheel_units, "dry_run": True}

    if sys.platform != "win32":
        return {
            "ok": False,
            "action": "scroll",
            "delta": wheel_units,
            "dry_run": False,
            "error": "Win32 mouse_scroll доступен только в Windows.",
        }

    # Win32 MOUSEEVENTF_WHEEL expects signed 32-bit wheel delta stored in uint32 field (120 per notch).
    wheel_data = ctypes.c_uint32(wheel_units).value
    sent = _send_win32_inputs(
        [_INPUT(type=INPUT_MOUSE, mi=_MOUSEINPUT(mouseData=wheel_data, dwFlags=MOUSEEVENTF_WHEEL))]
    )
    return {"ok": sent == 1, "action": "scroll", "delta": wheel_units, "dry_run": False}


class _POINT(ctypes.Structure):
    _fields_ = [("x", ctypes.c_long), ("y", ctypes.c_long)]


class _RECT(ctypes.Structure):
    _fields_ = [
        ("left", ctypes.c_long),
        ("top", ctypes.c_long),
        ("right", ctypes.c_long),
        ("bottom", ctypes.c_long),
    ]


def get_cursor_pos() -> tuple[int, int] | None:
    """Return physical `(x, y)` mouse cursor coordinates via Win32 `GetCursorPos` (or `None` on non-Windows)."""
    if sys.platform != "win32":
        return None
    try:
        pt = _POINT()
        if ctypes.windll.user32.GetCursorPos(ctypes.byref(pt)):
            return int(pt.x), int(pt.y)
    except Exception:
        pass
    return None


def mouse_drag(
    x1: int,
    y1: int,
    x2: int,
    y2: int,
    *,
    steps: int = 12,
    duration: float = 0.25,
    button: str = "left",
    dry_run: bool = False,
) -> dict[str, Any]:
    """Smoothly drag the mouse from `(x1, y1)` to `(x2, y2)` via Win32 `ctypes`."""
    btn = button.strip().lower()
    if btn not in {"left", "right"}:
        raise ValueError(f"Unsupported mouse button for drag: {button!r}")

    steps_clamped = max(2, min(60, int(steps)))
    if dry_run:
        return {
            "ok": True,
            "action": "drag",
            "x1": int(x1),
            "y1": int(y1),
            "x2": int(x2),
            "y2": int(y2),
            "button": btn,
            "steps": steps_clamped,
            "dry_run": True,
        }

    if sys.platform != "win32":
        return {
            "ok": False,
            "action": "drag",
            "x1": int(x1),
            "y1": int(y1),
            "x2": int(x2),
            "y2": int(y2),
            "button": btn,
            "dry_run": False,
            "error": "Win32 mouse_drag доступен только в Windows.",
        }

    user32 = ctypes.windll.user32
    down_flag = MOUSEEVENTF_LEFTDOWN if btn == "left" else MOUSEEVENTF_RIGHTDOWN
    up_flag = MOUSEEVENTF_LEFTUP if btn == "left" else MOUSEEVENTF_RIGHTUP

    user32.SetCursorPos(int(x1), int(y1))
    _send_win32_inputs([_INPUT(type=INPUT_MOUSE, mi=_MOUSEINPUT(dwFlags=down_flag))])
    pause = max(0.005, float(duration) / steps_clamped)
    for i in range(1, steps_clamped + 1):
        frac = i / steps_clamped
        cx = round(x1 + (x2 - x1) * frac)
        cy = round(y1 + (y2 - y1) * frac)
        user32.SetCursorPos(int(cx), int(cy))
        time.sleep(pause)
    _send_win32_inputs([_INPUT(type=INPUT_MOUSE, mi=_MOUSEINPUT(dwFlags=up_flag))])

    return {
        "ok": True,
        "action": "drag",
        "x1": int(x1),
        "y1": int(y1),
        "x2": int(x2),
        "y2": int(y2),
        "button": btn,
        "steps": steps_clamped,
        "dry_run": False,
    }


def list_visible_windows(limit: int = 30) -> list[dict[str, Any]]:
    """Enumerate visible top-level desktop windows on Windows (returns `[]` on non-Windows)."""
    if sys.platform != "win32":
        return []
    windows: list[dict[str, Any]] = []
    try:
        user32 = ctypes.windll.user32
        enum_proc_type = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)

        def _cb(hwnd: int, _lparam: int) -> bool:
            if len(windows) >= limit:
                return False
            if not user32.IsWindowVisible(hwnd):
                return True
            length = int(user32.GetWindowTextLengthW(hwnd))
            if length <= 0:
                return True
            buf = ctypes.create_unicode_buffer(length + 1)
            user32.GetWindowTextW(hwnd, buf, length + 1)
            title = buf.value.strip()
            if not title:
                return True
            rect = _RECT()
            user32.GetWindowRect(hwnd, ctypes.byref(rect))
            width = max(0, int(rect.right - rect.left))
            height = max(0, int(rect.bottom - rect.top))
            if width < 40 or height < 30:
                return True
            windows.append(
                {
                    "hwnd": int(hwnd),
                    "title": title,
                    "left": int(rect.left),
                    "top": int(rect.top),
                    "width": width,
                    "height": height,
                }
            )
            return True

        user32.EnumWindows(enum_proc_type(_cb), 0)
    except Exception:
        return []
    return windows


def focus_window_by_title(query: str, *, dry_run: bool = False) -> dict[str, Any]:
    """Focus the first visible Windows window whose title matches `query` (case/ё-insensitive)."""
    cleaned = (query or "").strip()
    if not cleaned:
        raise ValueError("Window title query must not be empty.")
    norm_q = cleaned.casefold().replace("ё", "е")

    if dry_run:
        return {
            "ok": True,
            "action": "focus_window",
            "query": cleaned,
            "matched_title": cleaned,
            "dry_run": True,
        }

    if sys.platform != "win32":
        return {
            "ok": False,
            "action": "focus_window",
            "query": cleaned,
            "dry_run": False,
            "error": "Переключение окна по заголовку доступно только в Windows.",
        }

    candidates = list_visible_windows(limit=60)
    matched = None
    for win in candidates:
        norm_title = str(win["title"]).casefold().replace("ё", "е")
        if norm_q in norm_title:
            matched = win
            break
    if matched is None:
        return {
            "ok": False,
            "action": "focus_window",
            "query": cleaned,
            "dry_run": False,
            "error": f"Окно с заголовком «{cleaned}» не найдено среди открытых окон.",
        }

    try:
        user32 = ctypes.windll.user32
        hwnd = ctypes.c_void_p(int(matched["hwnd"]))
        SW_RESTORE = 9
        if user32.IsIconic(hwnd):
            user32.ShowWindow(hwnd, SW_RESTORE)
        user32.SetForegroundWindow(hwnd)
        return {
            "ok": True,
            "action": "focus_window",
            "query": cleaned,
            "matched_title": matched["title"],
            "hwnd": matched["hwnd"],
            "dry_run": False,
        }
    except Exception as exc:
        return {
            "ok": False,
            "action": "focus_window",
            "query": cleaned,
            "dry_run": False,
            "error": f"Не удалось активировать окно «{matched['title']}»: {exc}",
        }


def collect_foreground_ui_elements(
    monitor_left: int = 0,
    monitor_top: int = 0,
    monitor_width: int = 1920,
    monitor_height: int = 1080,
    *,
    max_elements: int = 30,
) -> list[dict[str, Any]]:
    """Collect labeled child controls of the foreground window with normalized `0..1000` centers.

    Uses Win32 `EnumChildWindows` (zero external dependencies) so Vision prompts receive
    exact control coordinates for native Windows dialogs, 1C, Office, and system settings.
    """
    if sys.platform != "win32" or monitor_width <= 0 or monitor_height <= 0:
        return []
    controls: list[dict[str, Any]] = []
    seen_keys: set[tuple[str, int, int]] = set()
    try:
        user32 = ctypes.windll.user32
        fg_hwnd = user32.GetForegroundWindow()
        if not fg_hwnd:
            return []
        enum_proc_type = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)

        def _cb(child_hwnd: int, _lparam: int) -> bool:
            if len(controls) >= max_elements:
                return False
            if not user32.IsWindowVisible(child_hwnd):
                return True
            length = int(user32.GetWindowTextLengthW(child_hwnd))
            if length <= 0 or length > 140:
                return True
            buf = ctypes.create_unicode_buffer(length + 1)
            user32.GetWindowTextW(child_hwnd, buf, length + 1)
            text = buf.value.strip()
            if not text:
                return True
            rect = _RECT()
            if not user32.GetWindowRect(child_hwnd, ctypes.byref(rect)):
                return True
            w = int(rect.right - rect.left)
            h = int(rect.bottom - rect.top)
            if w < 12 or h < 10:
                return True
            cx_px = (rect.left + rect.right) / 2.0
            cy_px = (rect.top + rect.bottom) / 2.0
            nx = round(((cx_px - monitor_left) / monitor_width) * 1000.0)
            ny = round(((cy_px - monitor_top) / monitor_height) * 1000.0)
            if not (0 <= nx <= 1000 and 0 <= ny <= 1000):
                return True
            cls_buf = ctypes.create_unicode_buffer(64)
            user32.GetClassNameW(child_hwnd, cls_buf, 64)
            dedup_key = (text[:40], nx // 10, ny // 10)
            if dedup_key in seen_keys:
                return True
            seen_keys.add(dedup_key)
            controls.append(
                {
                    "text": text[:60],
                    "class": cls_buf.value[:32],
                    "x": nx,
                    "y": ny,
                }
            )
            return True

        user32.EnumChildWindows(fg_hwnd, enum_proc_type(_cb), 0)
    except Exception:
        return []
    return controls


def show_native_confirm_dialog(title: str, message: str) -> bool | None:
    """Display a topmost native Windows Yes/No confirmation box (`None` on non-Windows)."""
    if sys.platform != "win32":
        return None
    try:
        # MB_YESNO (0x4) | MB_ICONWARNING (0x30) | MB_DEFBUTTON2 (0x100) | MB_TOPMOST (0x40000) | MB_SETFOREGROUND (0x10000)
        flags = 0x00000004 | 0x00000030 | 0x00000100 | 0x00040000 | 0x00010000
        IDYES = 6
        result = int(ctypes.windll.user32.MessageBoxW(None, str(message), str(title), flags))
        return result == IDYES
    except Exception:
        return None
