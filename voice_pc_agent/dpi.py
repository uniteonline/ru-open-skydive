"""DPI awareness and normalized (0..1000) -> physical pixel coordinate conversion.

Handles Windows 125% / 150% / 200% display scaling and multi-monitor layouts
including negative left/top coordinates (e.g. a secondary monitor to the left of primary).
"""

from __future__ import annotations

import ctypes
import sys
from dataclasses import dataclass

NORMALIZED_MAX = 1000.0


@dataclass(frozen=True)
class MonitorGeometry:
    """Geometry of a target monitor.

    By default (`is_logical=False`), `left`, `top`, `width`, `height` represent
    physical screen pixels (as returned by `mss` / DPI-aware Win32 APIs), while
    `scale_factor` records the OS DPI scale (e.g. `1.25`, `1.5`, `2.0`).

    When `is_logical=True`, `left`, `top`, `width`, `height` represent logical
    device-independent coordinates (DIPs) and are multiplied by `scale_factor`
    before mapping `0..1000` model coordinates into physical screen pixels.
    """

    left: int = 0
    top: int = 0
    width: int = 1920
    height: int = 1080
    scale_factor: float = 1.0
    is_logical: bool = False

    def __post_init__(self) -> None:
        if self.width <= 0 or self.height <= 0:
            raise ValueError(
                f"Monitor width and height must be positive, got {self.width}x{self.height}."
            )
        if self.scale_factor <= 0:
            raise ValueError(f"Monitor scale_factor must be positive, got {self.scale_factor}.")

    @property
    def physical_bounds(self) -> tuple[int, int, int, int]:
        """Return `(phys_left, phys_top, phys_width, phys_height)` in physical pixels."""
        if self.is_logical:
            phys_left = round(self.left * self.scale_factor)
            phys_top = round(self.top * self.scale_factor)
            phys_width = max(1, round(self.width * self.scale_factor))
            phys_height = max(1, round(self.height * self.scale_factor))
            return phys_left, phys_top, phys_width, phys_height
        return int(self.left), int(self.top), int(self.width), int(self.height)

    @property
    def right(self) -> int:
        """Inclusive right-most physical X coordinate."""
        phys_left, _, phys_width, _ = self.physical_bounds
        return phys_left + phys_width - 1

    @property
    def bottom(self) -> int:
        """Inclusive bottom-most physical Y coordinate."""
        _, phys_top, _, phys_height = self.physical_bounds
        return phys_top + phys_height - 1

    @property
    def logical_size(self) -> tuple[float, float]:
        """Return logical `(width, height)` in DIPs."""
        if self.is_logical:
            return float(self.width), float(self.height)
        return self.width / self.scale_factor, self.height / self.scale_factor


def normalized_to_pixel(nx: float, ny: float, monitor: MonitorGeometry) -> tuple[int, int]:
    """Convert normalized `0..1000` vision-model coordinates into clamped physical screen pixels.

    - Coordinates outside `0..1000` are safely clamped inside monitor bounds.
    - Multi-monitor offsets (`left < 0`, `left > 0`, `top != 0`) are preserved accurately.
    - Supports both DPI-aware physical geometry (`is_logical=False`) and logical DIP geometry
      scaled by Windows 125% / 150% / 200% DPI (`is_logical=True`).
    """
    phys_left, phys_top, phys_width, phys_height = monitor.physical_bounds

    clamped_nx = max(0.0, min(NORMALIZED_MAX, float(nx)))
    clamped_ny = max(0.0, min(NORMALIZED_MAX, float(ny)))

    rel_x = round((clamped_nx / NORMALIZED_MAX) * phys_width)
    rel_y = round((clamped_ny / NORMALIZED_MAX) * phys_height)

    rel_x = max(0, min(phys_width - 1, rel_x))
    rel_y = max(0, min(phys_height - 1, rel_y))

    return phys_left + rel_x, phys_top + rel_y


def pixel_to_normalized(px: int, py: int, monitor: MonitorGeometry) -> tuple[float, float]:
    """Inverse mapping from physical screen pixels to `0..1000` normalized coordinates."""
    phys_left, phys_top, phys_width, phys_height = monitor.physical_bounds
    nx = ((float(px) - phys_left) / phys_width) * NORMALIZED_MAX
    ny = ((float(py) - phys_top) / phys_height) * NORMALIZED_MAX
    return max(0.0, min(NORMALIZED_MAX, nx)), max(0.0, min(NORMALIZED_MAX, ny))


def logical_to_physical(x: float, y: float, scale_factor: float) -> tuple[int, int]:
    """Scale logical Windows DIP coordinates into physical screen pixels."""
    if scale_factor <= 0:
        raise ValueError(f"scale_factor must be positive, got {scale_factor}.")
    return round(x * scale_factor), round(y * scale_factor)


def physical_to_logical(x: int, y: int, scale_factor: float) -> tuple[int, int]:
    """Scale physical screen pixels into logical Windows DIP coordinates."""
    if scale_factor <= 0:
        raise ValueError(f"scale_factor must be positive, got {scale_factor}.")
    return round(x / scale_factor), round(y / scale_factor)


def enable_windows_dpi_awareness() -> str:
    """Enable Per-Monitor DPI Awareness v2 on Windows via `ctypes` (no-op on non-Windows).

    Returns a diagnostic mode string describing the awareness level that succeeded.
    """
    if sys.platform != "win32":
        return "non_windows"

    # DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 == (HANDLE)-4
    try:
        user32 = ctypes.windll.user32
        set_ctx = getattr(user32, "SetProcessDpiAwarenessContext", None)
        if set_ctx is not None:
            set_ctx.argtypes = [ctypes.c_void_p]
            set_ctx.restype = ctypes.c_bool
            if set_ctx(ctypes.c_void_p(-4)):
                return "per_monitor_v2"
    except Exception:
        pass

    # Fallback: Windows 8.1+ Shcore.SetProcessDpiAwareness(PROCESS_PER_MONITOR_DPI_AWARE = 2)
    try:
        shcore = ctypes.windll.shcore
        res = shcore.SetProcessDpiAwareness(2)
        # S_OK (0) or E_ACCESSDENIED (already set in process: -2147024891)
        if res in (0, -2147024891):
            return "per_monitor_v1"
    except Exception:
        pass

    # Legacy fallback: Vista+ user32.SetProcessDPIAware()
    try:
        if ctypes.windll.user32.SetProcessDPIAware():
            return "system_dpi"
    except Exception:
        pass

    return "unavailable"


def get_primary_monitor() -> MonitorGeometry:
    """Detect primary monitor geometry and Windows DPI scale factor safely via `ctypes`."""
    if sys.platform != "win32":
        return MonitorGeometry(left=0, top=0, width=1920, height=1080, scale_factor=1.0)

    try:
        user32 = ctypes.windll.user32
        width = int(user32.GetSystemMetrics(0)) or 1920
        height = int(user32.GetSystemMetrics(1)) or 1080
        scale = 1.0
        get_dpi = getattr(user32, "GetDpiForSystem", None)
        if get_dpi is not None:
            dpi = int(get_dpi())
            if dpi > 0:
                scale = round(dpi / 96.0, 2)
        return MonitorGeometry(left=0, top=0, width=width, height=height, scale_factor=scale)
    except Exception:
        return MonitorGeometry(left=0, top=0, width=1920, height=1080, scale_factor=1.0)
