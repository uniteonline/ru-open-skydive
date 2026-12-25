"""Click-through transparent on-screen annotator and double-Esc abort monitor (v0.3.0).

Renders Skydive-style pulsing click targets and Guide Mode highlight callouts directly
on top of Windows applications using Python's built-in `tkinter` + Win32 `WS_EX_TRANSPARENT`
so mouse clicks pass straight through the visual indicator without obstruction.

Safe on headless/Linux environments: automatically falls back to recording annotation
events in memory when no display or `tkinter` root is attached.
"""

from __future__ import annotations

import ctypes
import queue
import sys
import time
from dataclasses import dataclass
from typing import Any

from voice_pc_agent.dpi import get_primary_monitor

_TRANSPARENT_KEY = "#010203"
_GWL_EXSTYLE = -20
_WS_EX_LAYERED = 0x00080000
_WS_EX_TRANSPARENT = 0x00000020
_WS_EX_TOOLWINDOW = 0x00000080
_WS_EX_TOPMOST = 0x00000008


class DoubleEscMonitor:
    """Tracks Escape keypresses to distinguish rapid double-Esc emergency stops cleanly."""

    def __init__(self, window_seconds: float = 0.65) -> None:
        self.window_seconds = max(0.15, float(window_seconds))
        self._last_press: float | None = None

    def record_press(self, now: float | None = None) -> bool:
        """Record an Esc press and return `True` if it completes a double-Esc within the window."""
        ts = time.monotonic() if now is None else float(now)
        if self._last_press is not None and (ts - self._last_press) <= self.window_seconds:
            self._last_press = None
            return True
        self._last_press = ts
        return False

    def reset(self) -> None:
        self._last_press = None


@dataclass(frozen=True)
class AnnotationEvent:
    """Recorded visual overlay event (used for diagnostics and unit tests)."""

    kind: str  # click_ring | guide_box | clear
    x: int = 0
    y: int = 0
    width: int = 0
    height: int = 0
    label_ru: str = ""
    color: str = "#22d3ee"
    duration_ms: int = 1400


def _apply_win32_clickthrough(tk_window: Any) -> bool:
    """Set `WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW` so clicks pass through the overlay."""
    if sys.platform != "win32":
        return False
    try:
        tk_window.update_idletasks()
        hwnd = int(tk_window.winfo_id())
        user32 = ctypes.windll.user32
        # For borderless Toplevel, GetParent may return the outer frame HWND on Windows.
        parent = int(user32.GetParent(hwnd))
        target_hwnd = parent if parent else hwnd
        style = int(user32.GetWindowLongW(target_hwnd, _GWL_EXSTYLE))
        new_style = style | _WS_EX_LAYERED | _WS_EX_TRANSPARENT | _WS_EX_TOOLWINDOW | _WS_EX_TOPMOST
        user32.SetWindowLongW(target_hwnd, _GWL_EXSTYLE, new_style)
        return True
    except Exception:
        return False


class ScreenAnnotator:
    """Thread-safe Skydive-style on-screen click ring & Guide Mode highlight overlay."""

    def __init__(self, tk_root: Any = None, *, enabled: bool = True) -> None:
        self.enabled = bool(enabled)
        self._root = tk_root
        self._overlay: Any = None
        self._canvas: Any = None
        self._clear_after_id: Any = None
        self._queue: queue.Queue[AnnotationEvent] = queue.Queue()
        self.recorded_events: list[AnnotationEvent] = []
        self._monitor_left = 0
        self._monitor_top = 0

        if self.enabled and self._root is not None:
            self._init_tk_overlay()

    def _init_tk_overlay(self) -> None:
        try:
            import tkinter as tk
        except Exception:
            self._root = None
            return

        mon = get_primary_monitor()
        left, top, width, height = mon.physical_bounds
        self._monitor_left = left
        self._monitor_top = top

        win = tk.Toplevel(self._root)
        win.overrideredirect(True)
        win.attributes("-topmost", True)
        win.configure(bg=_TRANSPARENT_KEY)
        if sys.platform == "win32":
            try:
                win.attributes("-transparentcolor", _TRANSPARENT_KEY)
            except Exception:
                pass
        win.geometry(f"{width}x{height}+{left}+{top}")
        win.withdraw()

        canvas = tk.Canvas(
            win,
            width=width,
            height=height,
            bg=_TRANSPARENT_KEY,
            highlightthickness=0,
            bd=0,
        )
        canvas.pack(fill="both", expand=True)
        _apply_win32_clickthrough(win)

        self._overlay = win
        self._canvas = canvas
        self._schedule_pump()

    def _schedule_pump(self) -> None:
        if self._root is None:
            return
        try:
            self._pump_queue()
            self._root.after(40, self._schedule_pump)
        except Exception:
            pass

    def _pump_queue(self) -> None:
        while True:
            try:
                evt = self._queue.get_nowait()
            except queue.Empty:
                break
            self._render_event_on_ui_thread(evt)

    def show_click_ring(
        self,
        px: int,
        py: int,
        label_ru: str = "",
        *,
        color: str = "#22d3ee",
        duration_ms: int = 1400,
    ) -> None:
        """Display a click-through glowing target ring + caption at physical screen pixel `(px, py)`."""
        evt = AnnotationEvent(
            kind="click_ring",
            x=int(px),
            y=int(py),
            label_ru=(label_ru or "")[:48],
            color=color,
            duration_ms=max(300, int(duration_ms)),
        )
        self.recorded_events.append(evt)
        if self.enabled and self._overlay is not None:
            self._queue.put(evt)

    def show_guide_callout(
        self,
        px: int,
        py: int,
        label_ru: str,
        *,
        box_width: int = 140,
        box_height: int = 56,
        color: str = "#f59e0b",
        duration_ms: int = 5500,
    ) -> None:
        """Display a bright Guide Mode highlight frame & callout without clicking."""
        evt = AnnotationEvent(
            kind="guide_box",
            x=int(px),
            y=int(py),
            width=max(48, int(box_width)),
            height=max(32, int(box_height)),
            label_ru=(label_ru or "Здесь")[:48],
            color=color,
            duration_ms=max(1000, int(duration_ms)),
        )
        self.recorded_events.append(evt)
        if self.enabled and self._overlay is not None:
            self._queue.put(evt)

    def clear(self) -> None:
        """Hide any active on-screen annotation."""
        evt = AnnotationEvent(kind="clear")
        self.recorded_events.append(evt)
        if self.enabled and self._overlay is not None:
            self._queue.put(evt)

    def handle_router_event(self, event: dict[str, Any]) -> None:
        """Bridge `LLMRouter` `on_step_event` payloads directly onto the on-screen annotator."""
        if not self.enabled or not isinstance(event, dict):
            return
        etype = str(event.get("type", ""))
        if etype == "guide":
            self.show_guide_callout(
                int(event.get("pixel_x", 0)),
                int(event.get("pixel_y", 0)),
                str(event.get("label_ru") or "Цель"),
                box_width=int(event.get("box_width", 140)),
                box_height=int(event.get("box_height", 56)),
            )
            return
        if etype == "action":
            act = event.get("action") or {}
            kind = str(act.get("action", ""))
            reason = str(act.get("reason") or kind)
            if kind in {"click", "double_click", "right_click", "highlight"} and "pixel_x" in act:
                color = "#f59e0b" if kind == "highlight" else "#22d3ee"
                dur = 3500 if kind == "highlight" else 1400
                self.show_click_ring(int(act["pixel_x"]), int(act["pixel_y"]), reason, color=color, duration_ms=dur)
            elif kind == "drag" and "pixel_x" in act:
                self.show_click_ring(int(act["pixel_x"]), int(act["pixel_y"]), f"Перетаскивание: {reason}", color="#a78bfa", duration_ms=1600)

    def _render_event_on_ui_thread(self, evt: AnnotationEvent) -> None:
        if self._overlay is None or self._canvas is None:
            return
        try:
            if self._clear_after_id is not None:
                self._root.after_cancel(self._clear_after_id)
                self._clear_after_id = None
        except Exception:
            pass

        self._canvas.delete("all")
        if evt.kind == "clear":
            self._overlay.withdraw()
            return

        cx = evt.x - self._monitor_left
        cy = evt.y - self._monitor_top
        self._overlay.deiconify()
        self._overlay.lift()
        _apply_win32_clickthrough(self._overlay)

        if evt.kind == "click_ring":
            # Outer halo + inner precision ring + crosshair
            self._canvas.create_oval(cx - 28, cy - 28, cx + 28, cy + 28, outline=evt.color, width=3)
            self._canvas.create_oval(cx - 12, cy - 12, cx + 12, cy + 12, outline="#f8fafc", width=2)
            self._canvas.create_line(cx - 36, cy, cx - 16, cy, fill=evt.color, width=2)
            self._canvas.create_line(cx + 16, cy, cx + 36, cy, fill=evt.color, width=2)
            self._canvas.create_line(cx, cy - 36, cx, cy - 16, fill=evt.color, width=2)
            self._canvas.create_line(cx, cy + 16, cx, cy + 36, fill=evt.color, width=2)
            if evt.label_ru:
                self._draw_label_pill(cx + 34, max(24, cy - 14), evt.label_ru, border=evt.color)
        elif evt.kind == "guide_box":
            hw = evt.width // 2
            hh = evt.height // 2
            # Outer glow frame + inner crisp focus border
            self._canvas.create_rectangle(
                cx - hw - 4,
                cy - hh - 4,
                cx + hw + 4,
                cy + hh + 4,
                outline="#fbbf24",
                width=2,
            )
            self._canvas.create_rectangle(
                cx - hw,
                cy - hh,
                cx + hw,
                cy + hh,
                outline=evt.color,
                width=4,
            )
            pill_y = max(24, cy - hh - 42)
            self._draw_label_pill(cx - hw, pill_y, f"🎯 {evt.label_ru}", border=evt.color)

        self._clear_after_id = self._root.after(evt.duration_ms, self._hide_now)

    def _draw_label_pill(self, x: int, y: int, text: str, *, border: str) -> None:
        if self._canvas is None:
            return
        pad_x = 12
        est_w = max(90, len(text) * 8 + pad_x * 2)
        h = 30
        self._canvas.create_rectangle(
            x,
            y,
            x + est_w,
            y + h,
            fill="#0f172a",
            outline=border,
            width=2,
        )
        self._canvas.create_text(
            x + pad_x,
            y + h // 2,
            text=text,
            fill="#f8fafc",
            anchor="w",
            font=("Segoe UI", 10, "bold"),
        )

    def _hide_now(self) -> None:
        self._clear_after_id = None
        if self._canvas is not None:
            self._canvas.delete("all")
        if self._overlay is not None:
            self._overlay.withdraw()
