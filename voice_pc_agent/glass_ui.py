"""Apple Liquid Glass UI toolkit for Windows `tkinter` (pure stdlib + Win32 DWM ctypes).

Zero external GUI packages. Delivers VisionOS / macOS Tahoe-inspired dark Liquid Glass:
  - Native Windows 11 DWM rounded corners, dark title bar, subtle sapphire rim & drop shadow
  - Rounded borderless floating capsules via Win32 `CreateRoundRectRgn` + translucent alpha
  - Specular top-rim glass reflections & luminous upper-dome sheen bands
  - Custom rounded `GlassPillButton`, recessed focus-glow `GlassEntry`, and macOS-style
    `GlassSegmentedControl`
  - Generated translucent cyan lightning app icon (replaces the default Tk feather icon).
"""

from __future__ import annotations

import ctypes
import math
import sys
from typing import Any, Callable

# Apple Dark Liquid Glass color system (tuned for crisp legibility over dark & light wallpapers)
GLASS: dict[str, str] = {
    "backdrop": "#0c1424",
    "backdrop_deep": "#09101d",
    "surface": "#121e33",
    "sheen": "#192a46",
    "sheen_soft": "#142239",
    "well_bg": "#080f1c",
    "well_border": "#2b4163",
    "well_focus": "#38bdf8",
    "rim_outer": "#2c4366",
    "rim_specular": "#7ab8f5",
    "rim_soft": "#43628e",
    "divider": "#20324f",
    "text_primary": "#f8fafc",
    "text_secondary": "#cbd5e1",
    "text_muted": "#8298b8",
    "text_placeholder": "#607799",
    "accent_cyan": "#38bdf8",
    "accent_mint": "#34d399",
    "accent_amber": "#fbbf24",
    "accent_coral": "#f87171",
}

# Variant -> (fill, upper_sheen, border, top_specular, hover_fill, hover_border, fg)
PILL_VARIANTS: dict[str, tuple[str, str, str, str, str, str, str]] = {
    "blue": ("#0b6fd1", "#1d82e6", "#38bdf8", "#bae6fd", "#1580e8", "#7dd3fc", "#ffffff"),
    "mint": ("#0d9668", "#18ac7b", "#34d399", "#bbf7d0", "#11ad79", "#6ee7b7", "#ffffff"),
    "ruby": ("#c82333", "#dc3747", "#f87171", "#fecaca", "#dc2626", "#fca5a5", "#ffffff"),
    "amber": ("#d45a0d", "#e56d1f", "#fb923c", "#fed7aa", "#ea6614", "#fdba74", "#ffffff"),
    "frost": ("#16243d", "#1d2e4c", "#324c73", "#7aa2d4", "#213558", "#5885bd", "#e2e8f0"),
    "frost_accent": ("#152946", "#1d365b", "#2f6496", "#7cc4fa", "#1e3a61", "#38bdf8", "#7dd3fc"),
    "ghost": ("#111c30", "#16243d", "#243857", "#5273a3", "#1d2e4c", "#476691", "#cbd5e1"),
    "danger_ghost": ("#111c30", "#16243d", "#243857", "#5273a3", "#991b1b", "#f87171", "#cbd5e1"),
}


def rounded_rect_points(
    x1: float,
    y1: float,
    x2: float,
    y2: float,
    radius: float,
) -> list[float]:
    """Return smooth spline polygon coordinates for a rounded rectangle."""
    r = max(2.0, min(float(radius), (x2 - x1) / 2.0, (y2 - y1) / 2.0))
    return [
        x1 + r, y1,
        x2 - r, y1,
        x2, y1,
        x2, y1 + r,
        x2, y2 - r,
        x2, y2,
        x2 - r, y2,
        x1 + r, y2,
        x1, y2,
        x1, y2 - r,
        x1, y1 + r,
        x1, y1,
    ]


def draw_rounded_rect(
    canvas: Any,
    x1: float,
    y1: float,
    x2: float,
    y2: float,
    radius: float,
    **kwargs: Any,
) -> int:
    """Draw a smooth rounded rectangle polygon on a `tk.Canvas`."""
    pts = rounded_rect_points(x1, y1, x2, y2, radius)
    return int(canvas.create_polygon(pts, smooth=True, splinesteps=24, **kwargs))


def draw_liquid_glass_panel(
    canvas: Any,
    width: int,
    height: int,
    *,
    radius: int = 18,
    fill: str = GLASS["backdrop"],
    sheen: str = GLASS["sheen_soft"],
    border: str = GLASS["rim_outer"],
    specular: str = GLASS["rim_specular"],
    accent_bar: str | None = None,
) -> None:
    """Render a layered Apple Liquid Glass surface (body + dome sheen + specular rim)."""
    canvas.delete("glass_bg")
    w = max(20, int(width))
    h = max(20, int(height))
    r = max(6, min(int(radius), min(w, h) // 2))

    # 1. Outer translucent glass slab
    draw_rounded_rect(
        canvas,
        1,
        1,
        w - 2,
        h - 2,
        r,
        fill=fill,
        outline=border,
        width=1,
        tags="glass_bg",
    )

    # 2. Delicate inner glass rim for smooth curved edge refraction (zero seam behind child frames)
    draw_rounded_rect(
        canvas,
        2,
        2,
        w - 3,
        h - 3,
        max(4, r - 1),
        fill="",
        outline=GLASS["rim_soft"],
        width=1,
        tags="glass_bg",
    )

    # 3. Crisp luminous top specular highlight arc + soft bottom bounce light
    pad = max(14, r)
    if w - pad > pad + 8:
        canvas.create_line(pad, 2, w - pad, 2, fill=specular, width=1, tags="glass_bg")
        canvas.create_line(pad + 6, 3, w - pad - 6, 3, fill=sheen, width=1, tags="glass_bg")
        canvas.create_line(pad + 8, h - 3, w - pad - 8, h - 3, fill="#243857", width=1, tags="glass_bg")

    # 4. Optional colored status refraction strip on top edge (for Result Cards)
    if accent_bar and w - pad > pad + 16:
        canvas.create_line(
            pad + 8,
            1,
            w - pad - 8,
            1,
            fill=accent_bar,
            width=2,
            tags="glass_bg",
        )

    canvas.tag_lower("glass_bg")


def apply_win32_glass_chrome(
    tk_window: Any,
    *,
    dark_titlebar: bool = True,
    rounded_corners: bool = True,
    border_colorref: int | None = 0x0066432C,  # Win32 COLORREF 0x00BBGGRR (~#2c4366)
    alpha: float | None = None,
) -> bool:
    """Apply native Windows 11 DWM dark title bar, rounded corners, and sapphire border tint."""
    if alpha is not None:
        try:
            tk_window.attributes("-alpha", float(alpha))
        except Exception:
            pass
    if sys.platform != "win32":
        return False
    applied = False
    try:
        tk_window.update_idletasks()
        hwnd = int(tk_window.winfo_id())
        user32 = ctypes.windll.user32
        parent = int(user32.GetParent(hwnd) or 0)
        target_hwnd = parent if parent else hwnd
        dwmapi = ctypes.windll.dwmapi

        if dark_titlebar:
            val = ctypes.c_int(1)
            for attr in (20, 19):
                if dwmapi.DwmSetWindowAttribute(
                    ctypes.c_void_p(target_hwnd),
                    ctypes.c_uint(attr),
                    ctypes.byref(val),
                    ctypes.sizeof(val),
                ) == 0:
                    applied = True
                    break

        if rounded_corners:
            # DWMWA_WINDOW_CORNER_PREFERENCE = 33, DWMWCP_ROUND = 2
            pref = ctypes.c_int(2)
            if dwmapi.DwmSetWindowAttribute(
                ctypes.c_void_p(target_hwnd),
                ctypes.c_uint(33),
                ctypes.byref(pref),
                ctypes.sizeof(pref),
            ) == 0:
                applied = True

        if border_colorref is not None:
            # DWMWA_BORDER_COLOR = 34
            col = ctypes.c_uint(int(border_colorref))
            dwmapi.DwmSetWindowAttribute(
                ctypes.c_void_p(target_hwnd),
                ctypes.c_uint(34),
                ctypes.byref(col),
                ctypes.sizeof(col),
            )
    except Exception:
        pass
    return applied


def apply_win32_round_region(tk_window: Any, width: int, height: int, radius: int = 18) -> bool:
    """Clip a borderless `overrideredirect(True)` Windows window to smooth rounded corners."""
    if sys.platform != "win32":
        return False
    try:
        tk_window.update_idletasks()
        hwnd = int(tk_window.winfo_id())
        user32 = ctypes.windll.user32
        gdi32 = ctypes.windll.gdi32
        parent = int(user32.GetParent(hwnd) or 0)
        target_hwnd = parent if parent else hwnd
        rgn = gdi32.CreateRoundRectRgn(0, 0, int(width) + 1, int(height) + 1, int(radius) * 2, int(radius) * 2)
        if rgn:
            user32.SetWindowRgn(target_hwnd, rgn, True)
            return True
    except Exception:
        pass
    return False


def make_glass_app_icon(tk_mod: Any) -> Any:
    """Generate a minimalist cyan Liquid Glass lightning icon (`tk.PhotoImage`, zero external files)."""
    size = 24
    img = tk_mod.PhotoImage(width=size, height=size)
    # Build pixel rows in memory
    cx, cy = (size - 1) / 2.0, (size - 1) / 2.0
    rows: list[str] = []
    for y in range(size):
        row_colors: list[str] = []
        for x in range(size):
            dx, dy = abs(x - cx), abs(y - cy)
            # Squircle glass badge
            dist = math.hypot(max(0.0, dx - 6.0), max(0.0, dy - 6.0))
            if dist <= 5.2:
                if dist >= 4.2:
                    color = "#68b5f8" if y < cy else "#2b4d78"
                else:
                    color = "#163056" if y < cy else "#0d1f3a"
                # Crisp white-cyan lightning bolt glyph in center
                in_bolt = (
                    (5 <= y <= 11 and 12 - (y - 5) * 0.55 <= x <= 15 - (y - 5) * 0.45)
                    or (11 <= y <= 12 and 8 <= x <= 16)
                    or (12 <= y <= 18 and 11 - (y - 12) * 0.45 <= x <= 14 - (y - 12) * 0.55)
                )
                if in_bolt:
                    color = "#e0f2fe" if y < 12 else "#38bdf8"
                row_colors.append(color)
            else:
                row_colors.append("#0c1424")
        rows.append("{" + " ".join(row_colors) + "}")
    img.put(" ".join(rows))
    return img


class GlassPillButton:
    """Smooth rounded Apple Liquid Glass pill button rendered on a `tk.Canvas`."""

    def __init__(
        self,
        parent: Any,
        tk_mod: Any,
        *,
        text: str,
        command: Callable[[], Any] | None = None,
        variant: str = "frost",
        height: int = 30,
        pad_x: int = 12,
        min_width: int = 28,
        font: tuple[Any, ...] = ("Segoe UI", 9, "bold"),
        parent_bg: str = GLASS["backdrop"],
    ) -> None:
        self._tk = tk_mod
        self._command = command
        self._text = text
        self._variant = variant if variant in PILL_VARIANTS else "frost"
        self._height = max(22, int(height))
        self._pad_x = max(6, int(pad_x))
        self._min_width = max(24, int(min_width))
        self._font = font
        self._parent_bg = parent_bg
        self._hovered = False
        self._pressed = False

        try:
            from tkinter import font as tkfont

            fobj = tkfont.Font(family=font[0], size=font[1], weight=font[2] if len(font) > 2 else "normal")
            text_w = int(fobj.measure(text))
        except Exception:
            text_w = len(text) * 8

        self._width = max(self._min_width, text_w + self._pad_x * 2)
        self.widget = tk_mod.Canvas(
            parent,
            width=self._width,
            height=self._height,
            bg=parent_bg,
            highlightthickness=0,
            bd=0,
            cursor="hand2",
        )
        self.widget.bind("<Enter>", self._on_enter)
        self.widget.bind("<Leave>", self._on_leave)
        self.widget.bind("<ButtonPress-1>", self._on_press)
        self.widget.bind("<ButtonRelease-1>", self._on_release)
        self._redraw()

    def pack(self, **kwargs: Any) -> "GlassPillButton":
        self.widget.pack(**kwargs)
        return self

    def grid(self, **kwargs: Any) -> "GlassPillButton":
        self.widget.grid(**kwargs)
        return self

    def configure_pill(
        self,
        *,
        text: str | None = None,
        variant: str | None = None,
        command: Callable[[], Any] | None = None,
    ) -> None:
        if text is not None:
            self._text = text
            try:
                from tkinter import font as tkfont

                fobj = tkfont.Font(
                    family=self._font[0],
                    size=self._font[1],
                    weight=self._font[2] if len(self._font) > 2 else "normal",
                )
                text_w = int(fobj.measure(text))
            except Exception:
                text_w = len(text) * 8
            new_w = max(self._min_width, text_w + self._pad_x * 2)
            if new_w != self._width:
                self._width = new_w
                self.widget.configure(width=self._width)
        if variant is not None and variant in PILL_VARIANTS:
            self._variant = variant
        if command is not None:
            self._command = command
        self._redraw()

    def _on_enter(self, _e: Any) -> None:
        self._hovered = True
        self._redraw()

    def _on_leave(self, _e: Any) -> None:
        self._hovered = False
        self._pressed = False
        self._redraw()

    def _on_press(self, _e: Any) -> None:
        self._pressed = True
        self._redraw()

    def _on_release(self, event: Any) -> None:
        was_pressed = self._pressed
        self._pressed = False
        self._redraw()
        if was_pressed and 0 <= event.x <= self._width and 0 <= event.y <= self._height:
            if callable(self._command):
                self._command()

    def _redraw(self) -> None:
        c = self.widget
        c.delete("all")
        fill, sheen, border, spec, h_fill, h_border, fg = PILL_VARIANTS[self._variant]
        w, h = self._width, self._height
        r = min(h / 2.0, 14.0)
        dy = 1 if self._pressed else 0

        body_fill = h_fill if self._hovered else fill
        body_border = h_border if self._hovered else border

        # Main rounded capsule
        draw_rounded_rect(c, 1, 1 + dy, w - 2, h - 2, r, fill=body_fill, outline=body_border, width=1)
        # Upper glass sheen highlight
        if not self._pressed and h >= 24:
            draw_rounded_rect(
                c,
                3,
                2,
                w - 4,
                max(10, int(h * 0.48)),
                max(4.0, r - 2.0),
                fill=sheen if not self._hovered else body_fill,
                outline="",
            )
            pad = max(8, int(r * 0.85))
            if w - pad > pad + 4:
                c.create_line(pad, 2, w - pad, 2, fill=spec, width=1)

        c.create_text(
            w / 2.0,
            h / 2.0 + dy,
            text=self._text,
            fill=fg,
            font=self._font,
        )


class GlassEntry:
    """Recessed Apple Liquid Glass rounded text field with live cyan focus glow."""

    def __init__(
        self,
        parent: Any,
        tk_mod: Any,
        *,
        textvariable: Any = None,
        height: int = 34,
        font: tuple[Any, ...] = ("Segoe UI", 10),
        parent_bg: str = GLASS["backdrop"],
    ) -> None:
        self._height = max(28, int(height))
        self._focused = False

        self.canvas = tk_mod.Canvas(
            parent,
            height=self._height,
            bg=parent_bg,
            highlightthickness=0,
            bd=0,
        )
        self.entry = tk_mod.Entry(
            self.canvas,
            textvariable=textvariable,
            bg=GLASS["well_bg"],
            fg=GLASS["text_primary"],
            insertbackground=GLASS["accent_cyan"],
            selectbackground="#1d4ed8",
            selectforeground="#ffffff",
            relief="flat",
            bd=0,
            highlightthickness=0,
            font=font,
        )
        self._win_id = self.canvas.create_window(12, self._height / 2, window=self.entry, anchor="w")
        self.canvas.bind("<Configure>", self._on_resize)
        self.entry.bind("<FocusIn>", self._on_focus_in, add="+")
        self.entry.bind("<FocusOut>", self._on_focus_out, add="+")
        self._draw_shell(240)

    def pack(self, **kwargs: Any) -> "GlassEntry":
        self.canvas.pack(**kwargs)
        return self

    def _on_resize(self, event: Any) -> None:
        w = max(40, int(event.width))
        self._draw_shell(w)
        self.canvas.coords(self._win_id, 12, self._height / 2)
        self.canvas.itemconfigure(self._win_id, width=max(20, w - 24))

    def _on_focus_in(self, _e: Any) -> None:
        self._focused = True
        self._draw_shell(max(40, self.canvas.winfo_width()))

    def _on_focus_out(self, _e: Any) -> None:
        self._focused = False
        self._draw_shell(max(40, self.canvas.winfo_width()))

    def _draw_shell(self, width: int) -> None:
        c = self.canvas
        c.delete("well")
        h = self._height
        r = min(14.0, h / 2.0)
        border = GLASS["well_focus"] if self._focused else GLASS["well_border"]
        draw_rounded_rect(c, 1, 1, width - 2, h - 2, r, fill=GLASS["well_bg"], outline=border, width=1, tags="well")
        if self._focused and width > 32:
            c.create_line(14, 2, width - 14, 2, fill="#7dd3fc", width=1, tags="well")
        c.tag_lower("well")


class GlassSegmentedControl:
    """macOS Tahoe-style Liquid Glass segmented tab bar with luminous active capsule."""

    def __init__(
        self,
        parent: Any,
        tk_mod: Any,
        *,
        options: list[tuple[str, str]],
        initial: str,
        on_change: Callable[[str], Any],
        height: int = 38,
        parent_bg: str = GLASS["backdrop"],
    ) -> None:
        self._options = options
        self._selected = initial
        self._on_change = on_change
        self._height = max(32, int(height))
        self._hover_idx: int = -1

        self.canvas = tk_mod.Canvas(
            parent,
            height=self._height,
            bg=parent_bg,
            highlightthickness=0,
            bd=0,
            cursor="hand2",
        )
        self.canvas.bind("<Configure>", lambda _e: self._redraw())
        self.canvas.bind("<Button-1>", self._on_click)
        self.canvas.bind("<Motion>", self._on_motion)
        self.canvas.bind("<Leave>", self._on_leave)

    def pack(self, **kwargs: Any) -> "GlassSegmentedControl":
        self.canvas.pack(**kwargs)
        return self

    def set_value(self, key: str, *, notify: bool = False) -> None:
        self._selected = key
        self._redraw()
        if notify and callable(self._on_change):
            self._on_change(key)

    def _index_at(self, x: float) -> int:
        w = max(1, self.canvas.winfo_width())
        n = max(1, len(self._options))
        return max(0, min(n - 1, int(x / (w / n))))

    def _on_click(self, event: Any) -> None:
        idx = self._index_at(event.x)
        key = self._options[idx][0]
        if key != self._selected:
            self._selected = key
            self._redraw()
            if callable(self._on_change):
                self._on_change(key)

    def _on_motion(self, event: Any) -> None:
        idx = self._index_at(event.x)
        if idx != self._hover_idx:
            self._hover_idx = idx
            self._redraw()

    def _on_leave(self, _e: Any) -> None:
        self._hover_idx = -1
        self._redraw()

    def _redraw(self) -> None:
        c = self.canvas
        c.delete("all")
        w = max(120, c.winfo_width())
        h = self._height
        n = max(1, len(self._options))
        seg_w = (w - 8) / n

        # Outer recessed glass track
        draw_rounded_rect(c, 1, 1, w - 2, h - 2, 14, fill=GLASS["well_bg"], outline=GLASS["well_border"], width=1)
        if w > 36:
            c.create_line(14, 2, w - 14, 2, fill="#355078", width=1)

        for idx, (key, label) in enumerate(self._options):
            x1 = 4 + idx * seg_w
            x2 = x1 + seg_w
            is_sel = key == self._selected
            if is_sel:
                draw_rounded_rect(
                    c,
                    x1,
                    4,
                    x2,
                    h - 4,
                    11,
                    fill="#0d72d6",
                    outline="#38bdf8",
                    width=1,
                )
                draw_rounded_rect(
                    c,
                    x1 + 2,
                    5,
                    x2 - 2,
                    max(14, int(h * 0.48)),
                    8,
                    fill="#268ef2",
                    outline="",
                )
                if x2 - x1 > 28:
                    c.create_line(x1 + 12, 5, x2 - 12, 5, fill="#bae6fd", width=1)
                fg = "#ffffff"
                font = ("Segoe UI", 9, "bold")
            else:
                if idx == self._hover_idx:
                    draw_rounded_rect(c, x1, 4, x2, h - 4, 11, fill="#152238", outline="", width=0)
                fg = "#cbd5e1" if idx == self._hover_idx else "#8fa6c7"
                font = ("Segoe UI", 9, "bold")
            c.create_text((x1 + x2) / 2.0, h / 2.0, text=label, fill=fg, font=font)
