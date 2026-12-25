"""Skydive-style Apple Liquid Glass floating HUD for Windows (`--hud`, v0.4).

Built purely on Python's stdlib `tkinter` + Win32 `ctypes` (zero extra GUI packages):
  - Apple Liquid Glass translucent floating capsule with smooth rounded corners,
    upper-dome glass sheen, specular top-rim reflection, and Dynamic Island collapse pill
  - Live external-window tracker & PrivacyGuard shield (protects banking windows even
    when clicking the HUD, restores focus before typing/hotkeys, hides HUD during capture)
  - Adaptive VAD voice pill (`🎙 Голос` -> click again `⏹ Готово` to finish early)
  - Spotlight-style recessed glass command field with focus glow, placeholder, ↑/↓ history,
    and RU-layout-safe `Ctrl+V / Ctrl+C / Ctrl+X / Ctrl+A` + dark right-click menu
  - Copyable, scrollable, HUD-tracking Liquid Glass Result Card with smart auto-dismiss
  - Native Windows 11 dark-glass Settings window with Apple segmented provider switcher
    (`☁ Modelseed` curated whitelist + clipboard key auto-detect + 0-credit live verify |
    `🦙 Локальный Ollama` auto-scanning installed local models via `/api/tags`).
"""

from __future__ import annotations

import ctypes
import dataclasses
import json
import os
import queue
import sys
import threading
import time
import webbrowser
from pathlib import Path
from typing import Any

from voice_pc_agent.audio import WhisperSTTClient, record_microphone_vad_wav, speak_russian
from voice_pc_agent.config import (
    DEFAULT_FAST_MODEL,
    DEFAULT_OLLAMA_BASE_URL,
    DEFAULT_VISION_MODEL,
    MODELSEED_FAST_MODELS,
    MODELSEED_VISION_MODELS,
    AgentConfig,
    discover_ollama_models,
    extract_clipboard_modelseed_key,
    format_friendly_error_ru,
    format_model_option,
    infer_vision_protocol,
    load_dotenv,
    parse_model_option,
    pick_default_ollama_models,
    sanitize_modelseed_model,
    verify_api_key,
)
from voice_pc_agent.cua_backend import find_cua_driver_binary
from voice_pc_agent.cyrillic_input import (
    get_clipboard_text,
    set_clipboard_text,
    show_native_confirm_dialog,
)
from voice_pc_agent.dpi import enable_windows_dpi_awareness, get_primary_monitor
from voice_pc_agent.fast_tools import FastToolExecutor, try_local_fast_plan
from voice_pc_agent.glass_ui import (
    GLASS,
    GlassEntry,
    GlassPillButton,
    GlassSegmentedControl,
    apply_win32_glass_chrome,
    apply_win32_round_region,
    draw_liquid_glass_panel,
    make_glass_app_icon,
)
from voice_pc_agent.llm_router import (
    LLMRouter,
    SessionMemory,
    capture_screen_optimized_base64,
)
from voice_pc_agent.overlay import ScreenAnnotator
from voice_pc_agent.privacy import PrivacyGuard, get_foreground_window_title

HUD_WINDOW_TITLE = "ru-open-skydive HUD"
SETTINGS_WINDOW_TITLE = "Настройка ru-open-skydive"
HUD_SIGNUP_URL = (
    "https://console.modelseed.dev/sign-up"
    "?model=ru-open-skydive&tool=ru-open-skydive"
    "&utm_source=hud&utm_medium=onboarding&utm_campaign=ru-open-skydive"
)
COMMAND_PLACEHOLDER = "Напишите команду или нажмите Alt+Space… (например: «открой калькулятор»)"

QUICK_WORKFLOWS: tuple[dict[str, str], ...] = (
    {
        "label": "🔍 Объясни экран",
        "mode": "ask_screen",
        "command": "Объясни, что сейчас открыто на экране, и если есть ошибка — как её исправить.",
    },
    {
        "label": "🎯 Покажи кнопку",
        "mode": "guide",
        "command": "Покажи, где на экране кнопка настроек или главное меню",
    },
    {
        "label": "🛒 Найти на Ozon",
        "mode": "auto",
        "command": "Открой Ozon и найди SSD 2 ТБ",
    },
    {
        "label": "🧮 Калькулятор",
        "mode": "auto",
        "command": "Открой калькулятор",
    },
)


def save_env_values(updates: dict[str, str], env_path: str | Path = ".env") -> Path:
    """Safely update or append KEY=VALUE entries in `.env` while preserving comments and other keys."""
    path = Path(env_path)
    existing_lines = path.read_text(encoding="utf-8").splitlines() if path.is_file() else []
    remaining = {k.strip(): str(v).strip() for k, v in updates.items() if k.strip()}
    out_lines: list[str] = []

    for line in existing_lines:
        stripped = line.strip()
        if not stripped or stripped.startswith("#") or "=" not in stripped:
            out_lines.append(line)
            continue
        key = stripped.split("=", 1)[0].strip()
        if key in remaining:
            out_lines.append(f"{key}={remaining.pop(key)}")
        else:
            out_lines.append(line)

    for key, value in remaining.items():
        out_lines.append(f"{key}={value}")

    path.write_text("\n".join(out_lines) + "\n", encoding="utf-8")
    for key, value in updates.items():
        os.environ[key.strip()] = str(value).strip()
    return path


def apply_modelseed_preset_env(
    raw_key: str,
    *,
    env_path: str | Path = ".env",
    region: str = "ru",
    fast_model: str | None = None,
    vision_model: str | None = None,
) -> AgentConfig:
    """Persist Modelseed key and validated Fast/Vision models (auto-matching protocol) in `.env`."""
    resolved_fast = sanitize_modelseed_model(
        parse_model_option(fast_model or ""),
        default=DEFAULT_FAST_MODEL,
    )
    resolved_vision = sanitize_modelseed_model(
        parse_model_option(vision_model or ""),
        default=DEFAULT_VISION_MODEL,
    )
    resolved_protocol = infer_vision_protocol(resolved_vision)
    save_env_values(
        {
            "AGENT_PRESET": "modelseed",
            "MODELSEED_REGION": region,
            "MODELSEED_API_KEY": raw_key.strip(),
            "FAST_MODEL": resolved_fast,
            "VISION_MODEL": resolved_vision,
            "VISION_PROTOCOL": resolved_protocol,
        },
        env_path=env_path,
    )
    load_dotenv(env_path, override=True)
    return AgentConfig.from_env(preset="modelseed")


def apply_ollama_preset_env(
    *,
    base_url: str = DEFAULT_OLLAMA_BASE_URL,
    fast_model: str | None = None,
    vision_model: str | None = None,
    env_path: str | Path = ".env",
) -> AgentConfig:
    """Persist local Ollama endpoint and user-selected local models in `.env`."""
    clean_url = (base_url or DEFAULT_OLLAMA_BASE_URL).strip().rstrip("/")
    if clean_url.endswith("/v1"):
        clean_url = clean_url[:-3].rstrip("/")
    chosen_fast = parse_model_option(fast_model or "") or "qwen2.5:7b"
    chosen_vision = parse_model_option(vision_model or "") or chosen_fast
    save_env_values(
        {
            "AGENT_PRESET": "ollama",
            "OLLAMA_BASE_URL": clean_url or DEFAULT_OLLAMA_BASE_URL,
            "FAST_MODEL": chosen_fast,
            "VISION_MODEL": chosen_vision,
            "VISION_PROTOCOL": "openai",
        },
        env_path=env_path,
    )
    load_dotenv(env_path, override=True)
    return AgentConfig.from_env(preset="ollama")


def _get_foreground_hwnd_and_title() -> tuple[int, str]:
    """Return `(hwnd, title)` of the current Windows foreground window (safe fallback elsewhere)."""
    if sys.platform != "win32":
        return 0, get_foreground_window_title()
    try:
        user32 = ctypes.windll.user32
        hwnd = int(user32.GetForegroundWindow() or 0)
        if not hwnd:
            return 0, ""
        length = int(user32.GetWindowTextLengthW(hwnd))
        if length <= 0:
            return hwnd, ""
        buf = ctypes.create_unicode_buffer(length + 1)
        user32.GetWindowTextW(hwnd, buf, length + 1)
        return hwnd, buf.value
    except Exception:
        return 0, ""


def _restore_foreground_hwnd(hwnd: int) -> bool:
    """Best-effort focus restoration to the user's previous window before sending keys/hotkeys."""
    if sys.platform != "win32" or not hwnd:
        return False
    try:
        user32 = ctypes.windll.user32
        if not user32.IsWindow(hwnd):
            return False
        user32.SetForegroundWindow(hwnd)
        return True
    except Exception:
        return False


def bind_ru_safe_entry_shortcuts(entry: Any, tk_mod: Any) -> None:
    """Fix Windows Tkinter RU-layout (`ЙЦУКЕН`) Ctrl+V/C/X/A and attach a dark right-click menu."""

    def _on_ctrl_key(event: Any) -> str | None:
        if not (getattr(event, "state", 0) & 0x4):
            return None
        kc = getattr(event, "keycode", 0)
        sym = str(getattr(event, "keysym", "")).lower()
        if kc == 86 or sym in {"v", "cyrillic_em"}:
            entry.event_generate("<<Paste>>")
            return "break"
        if kc == 67 or sym in {"c", "cyrillic_es"}:
            entry.event_generate("<<Copy>>")
            return "break"
        if kc == 88 or sym in {"x", "cyrillic_che"}:
            entry.event_generate("<<Cut>>")
            return "break"
        if kc == 65 or sym in {"a", "cyrillic_ef"}:
            entry.selection_range(0, "end")
            entry.icursor("end")
            return "break"
        return None

    entry.bind("<Control-KeyPress>", _on_ctrl_key)

    menu = tk_mod.Menu(
        entry,
        tearoff=0,
        bg=GLASS["surface"],
        fg=GLASS["text_primary"],
        activebackground="#0d72d6",
        activeforeground="#ffffff",
        bd=0,
    )
    menu.add_command(label="📋 Вставить", command=lambda: entry.event_generate("<<Paste>>"))
    menu.add_command(label="Копировать", command=lambda: entry.event_generate("<<Copy>>"))
    menu.add_command(label="Вырезать", command=lambda: entry.event_generate("<<Cut>>"))
    menu.add_separator()
    menu.add_command(
        label="Выделить всё",
        command=lambda: (entry.selection_range(0, "end"), entry.icursor("end")),
    )

    def _popup(event: Any) -> str:
        try:
            entry.focus_set()
            menu.tk_popup(event.x_root, event.y_root)
        finally:
            try:
                menu.grab_release()
            except Exception:
                pass
        return "break"

    entry.bind("<Button-3>", _popup)


class SkydiveHUD:
    """Apple Liquid Glass floating desktop capsule UI with voice VAD, Guide & PrivacyGuard."""

    def __init__(self, config: AgentConfig, *, env_path: str | Path = ".env", speak: bool = False) -> None:
        self.config = config
        self.env_path = Path(env_path)
        self.speak = bool(speak or (config.tts_backend and config.tts_backend != "none"))
        self.guard = PrivacyGuard(
            extra_blocked_windows=config.extra_blocked_windows,
            extra_risky_keywords=config.extra_risky_keywords,
        )
        self.memory = SessionMemory(max_turns=config.session_memory_turns)
        self.abort_event = threading.Event()
        self._voice_stop_event = threading.Event()
        self._busy = False
        self._recording_voice = False
        self._collapsed = False
        self._placeholder_active = False
        self._command_history: list[str] = []
        self._history_index: int = -1

        self._last_external_hwnd: int = 0
        self._last_external_title: str = ""
        self._own_hwnds: set[int] = set()

        self._ui_queue: queue.Queue[tuple[str, Any]] = queue.Queue()
        self._selected_mode = "auto"  # auto | guide | ask_screen
        self._drag_origin = (0, 0)
        self._expanded_geometry: tuple[int, int, int, int] = (700, 134, 200, 500)

        self._app_icon: Any = None
        self._onboarding_win: Any = None
        self._toast_win: Any = None
        self._toast_canvas: Any = None
        self._toast_text_widget: Any = None
        self._toast_copy_btn: GlassPillButton | None = None
        self._toast_full_message: str = ""
        self._toast_border_color: str = GLASS["accent_cyan"]
        self._toast_hide_after_id: Any = None
        self._toast_hovered: bool = False

        self._annotator: ScreenAnnotator | None = None
        self._root: Any = None
        self._expanded_canvas: Any = None
        self._collapsed_canvas: Any = None
        self._entry: Any = None
        self._privacy_lbl: Any = None
        self._status_lbl: Any = None
        self._mode_btn: GlassPillButton | None = None
        self._voice_btn: GlassPillButton | None = None
        self._action_btn: GlassPillButton | None = None
        self._hotkey_listener: Any = None

    def run(self) -> int:
        try:
            import tkinter as tk
        except ImportError:
            print(
                "Tkinter не найден в текущей сборке Python. "
                "В Windows переустановите Python с компонентом 'tcl/tk and IDLE' или используйте --listen / --once.",
                file=sys.stderr,
            )
            return 1

        enable_windows_dpi_awareness()
        root = tk.Tk()
        self._root = root
        root.title(HUD_WINDOW_TITLE)
        root.overrideredirect(True)
        root.attributes("-topmost", True)
        try:
            root.attributes("-alpha", 0.95)
        except Exception:
            pass
        root.configure(bg=GLASS["backdrop"])

        try:
            self._app_icon = make_glass_app_icon(tk)
            root.iconphoto(True, self._app_icon)
        except Exception:
            pass

        mon = get_primary_monitor()
        _, _, phys_w, phys_h = mon.physical_bounds
        hud_w = min(710, max(600, int(phys_w * 0.44)))
        hud_h = 134
        pos_x = max(12, (phys_w - hud_w) // 2)
        pos_y = max(40, phys_h - hud_h - 64)
        self._expanded_geometry = (hud_w, hud_h, pos_x, pos_y)
        root.geometry(f"{hud_w}x{hud_h}+{pos_x}+{pos_y}")

        self._build_ui(tk, root)
        apply_win32_round_region(root, hud_w, hud_h, radius=20)
        self._register_own_hwnd(root)
        self._annotator = ScreenAnnotator(root, enabled=self.config.enable_overlay)
        self._start_global_hotkeys_best_effort()
        self._poll_ui_queue()
        self._poll_privacy_status()

        if not self.config.openai_api_key and self.config.preset != "ollama":
            root.after(300, self._open_onboarding_card)

        try:
            root.mainloop()
        finally:
            self._stop_hotkeys()
        return 0

    def _register_own_hwnd(self, win: Any) -> None:
        if sys.platform != "win32" or win is None:
            return
        try:
            win.update_idletasks()
            hwnd = int(win.winfo_id())
            self._own_hwnds.add(hwnd)
            parent = int(ctypes.windll.user32.GetParent(hwnd) or 0)
            if parent:
                self._own_hwnds.add(parent)
        except Exception:
            pass

    def _is_own_window(self, hwnd: int, title: str) -> bool:
        if hwnd and hwnd in self._own_hwnds:
            return True
        low = (title or "").lower()
        return (
            HUD_WINDOW_TITLE.lower() in low
            or SETTINGS_WINDOW_TITLE.lower() in low
            or "ru-open-skydive" in low
        )

    def _ready_status_text(self) -> str:
        prefix = f"Ollama · {self.config.fast_model}" if self.config.preset == "ollama" else self.config.fast_model
        return f"{prefix} · {self.config.hotkey.upper()}"

    def _build_ui(self, tk: Any, root: Any) -> None:
        hud_w, hud_h, _, _ = self._expanded_geometry
        # ==================== EXPANDED LIQUID GLASS CAPSULE ====================
        canvas = tk.Canvas(
            root,
            width=hud_w,
            height=hud_h,
            bg=GLASS["backdrop"],
            highlightthickness=0,
            bd=0,
        )
        canvas.pack(fill="both", expand=True)
        self._expanded_canvas = canvas

        content = tk.Frame(canvas, bg=GLASS["backdrop"])
        win_id = canvas.create_window(12, 8, window=content, anchor="nw", width=hud_w - 24, height=hud_h - 16)

        def _redraw_expanded(event: Any = None) -> None:
            w = max(560, canvas.winfo_width() if event is None else int(event.width))
            h = max(124, canvas.winfo_height() if event is None else int(event.height))
            draw_liquid_glass_panel(
                canvas,
                w,
                h,
                radius=20,
                fill=GLASS["backdrop"],
                sheen=GLASS["sheen_soft"],
                border=GLASS["rim_outer"],
                specular=GLASS["rim_specular"],
            )
            canvas.itemconfigure(win_id, width=max(100, w - 24), height=max(80, h - 16))
            apply_win32_round_region(root, w, h, radius=20)

        canvas.bind("<Configure>", _redraw_expanded)
        _redraw_expanded()

        # Row 1: Liquid Glass Header
        top = tk.Frame(content, bg=GLASS["backdrop"])
        top.pack(fill="x", pady=(1, 7))
        for drag_w in (top,):
            drag_w.bind("<ButtonPress-1>", self._on_drag_start)
            drag_w.bind("<B1-Motion>", self._on_drag_move)

        brand = tk.Label(
            top,
            text="⚡ Skydive",
            fg=GLASS["accent_cyan"],
            bg=GLASS["backdrop"],
            font=("Segoe UI", 9, "bold"),
            cursor="fleur",
        )
        brand.pack(side="left", padx=(2, 8))
        brand.bind("<ButtonPress-1>", self._on_drag_start)
        brand.bind("<B1-Motion>", self._on_drag_move)

        self._privacy_lbl = tk.Label(
            top,
            text="● Защита",
            fg=GLASS["accent_mint"],
            bg=GLASS["backdrop"],
            font=("Segoe UI", 8, "bold"),
        )
        self._privacy_lbl.pack(side="left", padx=(0, 8))

        # Right-side frosted glass controls (packed right-to-left so they NEVER clip)
        GlassPillButton(
            top,
            tk,
            text="✕",
            command=self._on_close,
            variant="danger_ghost",
            height=24,
            pad_x=7,
            min_width=24,
            font=("Segoe UI", 8, "bold"),
            parent_bg=GLASS["backdrop"],
        ).pack(side="right", padx=(3, 0))

        GlassPillButton(
            top,
            tk,
            text="—",
            command=self._toggle_collapse,
            variant="ghost",
            height=24,
            pad_x=7,
            min_width=24,
            font=("Segoe UI", 8, "bold"),
            parent_bg=GLASS["backdrop"],
        ).pack(side="right", padx=(3, 0))

        GlassPillButton(
            top,
            tk,
            text="⚙ Настройки",
            command=self._open_onboarding_card,
            variant="frost",
            height=24,
            pad_x=9,
            font=("Segoe UI", 8, "bold"),
            parent_bg=GLASS["backdrop"],
        ).pack(side="right", padx=(4, 2))

        self._mode_btn = GlassPillButton(
            top,
            tk,
            text="Авто",
            command=self._cycle_mode,
            variant="frost_accent",
            height=24,
            pad_x=9,
            font=("Segoe UI", 8, "bold"),
            parent_bg=GLASS["backdrop"],
        )
        self._mode_btn.pack(side="right", padx=(4, 0))

        self._status_lbl = tk.Label(
            top,
            text=self._ready_status_text(),
            fg=GLASS["text_muted"],
            bg=GLASS["backdrop"],
            font=("Segoe UI", 8),
            anchor="w",
        )
        self._status_lbl.pack(side="left", fill="x", expand=True, padx=(0, 6))
        self._status_lbl.bind("<ButtonPress-1>", self._on_drag_start)
        self._status_lbl.bind("<B1-Motion>", self._on_drag_move)

        # Row 2: Spotlight Liquid Glass Command Bar
        mid = tk.Frame(content, bg=GLASS["backdrop"])
        mid.pack(fill="x", pady=(0, 8))

        self._voice_btn = GlassPillButton(
            mid,
            tk,
            text="🎙 Голос",
            command=self._trigger_voice,
            variant="blue",
            height=34,
            pad_x=14,
            font=("Segoe UI", 9, "bold"),
            parent_bg=GLASS["backdrop"],
        )
        self._voice_btn.pack(side="left", padx=(0, 8))

        self._action_btn = GlassPillButton(
            mid,
            tk,
            text="▶ Пуск",
            command=self._on_action_btn,
            variant="mint",
            height=34,
            pad_x=14,
            font=("Segoe UI", 9, "bold"),
            parent_bg=GLASS["backdrop"],
        )
        self._action_btn.pack(side="right", padx=(8, 0))

        glass_entry = GlassEntry(
            mid,
            tk,
            height=34,
            font=("Segoe UI", 10),
            parent_bg=GLASS["backdrop"],
        )
        glass_entry.pack(side="left", fill="x", expand=True)
        self._entry = glass_entry.entry
        bind_ru_safe_entry_shortcuts(self._entry, tk)
        self._entry.bind("<FocusIn>", self._on_entry_focus_in, add="+")
        self._entry.bind("<FocusOut>", self._on_entry_focus_out, add="+")
        self._entry.bind("<Return>", lambda _e: self._trigger_text())
        self._entry.bind("<Escape>", lambda _e: self._trigger_stop())
        self._entry.bind("<Up>", lambda _e: self._navigate_history(-1))
        self._entry.bind("<Down>", lambda _e: self._navigate_history(1))
        self._set_entry_placeholder()

        # Row 3: 4 Translucent Frosted Quick-Action Glass Pills
        chips = tk.Frame(content, bg=GLASS["backdrop"])
        chips.pack(fill="x")
        for wf in QUICK_WORKFLOWS:
            GlassPillButton(
                chips,
                tk,
                text=wf["label"],
                command=lambda w=wf: self._run_command_async(
                    w["command"],
                    force_mode=None if w["mode"] == "auto" else w["mode"],
                ),
                variant="frost",
                height=26,
                pad_x=10,
                font=("Segoe UI", 8),
                parent_bg=GLASS["backdrop"],
            ).pack(side="left", padx=(0, 6))

        # ==================== COLLAPSED DYNAMIC ISLAND PILL ====================
        pill_w, pill_h = 260, 44
        pill_canvas = tk.Canvas(
            root,
            width=pill_w,
            height=pill_h,
            bg=GLASS["backdrop"],
            highlightthickness=0,
            bd=0,
        )
        self._collapsed_canvas = pill_canvas
        pill_inner = tk.Frame(pill_canvas, bg=GLASS["backdrop"])
        pill_win_id = pill_canvas.create_window(16, 8, window=pill_inner, anchor="nw", width=pill_w - 32, height=pill_h - 16)

        def _redraw_pill(event: Any = None) -> None:
            w = max(220, pill_canvas.winfo_width() if event is None else int(event.width))
            h = max(40, pill_canvas.winfo_height() if event is None else int(event.height))
            draw_liquid_glass_panel(
                pill_canvas,
                w,
                h,
                radius=h // 2,
                fill=GLASS["backdrop"],
                sheen=GLASS["sheen_soft"],
                border=GLASS["rim_outer"],
                specular=GLASS["rim_specular"],
            )
            pill_canvas.itemconfigure(pill_win_id, width=max(120, w - 32), height=max(24, h - 16))
            if self._collapsed:
                apply_win32_round_region(root, w, h, radius=h // 2)

        pill_canvas.bind("<Configure>", _redraw_pill)
        _redraw_pill()

        pill_brand = tk.Label(
            pill_inner,
            text="⚡ Skydive",
            fg=GLASS["accent_cyan"],
            bg=GLASS["backdrop"],
            font=("Segoe UI", 9, "bold"),
            cursor="fleur",
        )
        pill_brand.pack(side="left", padx=(2, 4))
        pill_brand.bind("<ButtonPress-1>", self._on_drag_start)
        pill_brand.bind("<B1-Motion>", self._on_drag_move)

        GlassPillButton(
            pill_inner,
            tk,
            text="✕",
            command=self._on_close,
            variant="danger_ghost",
            height=26,
            pad_x=7,
            min_width=26,
            font=("Segoe UI", 8, "bold"),
            parent_bg=GLASS["backdrop"],
        ).pack(side="right", padx=(3, 0))

        GlassPillButton(
            pill_inner,
            tk,
            text="↗",
            command=self._toggle_collapse,
            variant="frost",
            height=26,
            pad_x=8,
            min_width=28,
            font=("Segoe UI", 9, "bold"),
            parent_bg=GLASS["backdrop"],
        ).pack(side="right", padx=(3, 0))

        GlassPillButton(
            pill_inner,
            tk,
            text="🎙",
            command=self._expand_and_voice,
            variant="blue",
            height=26,
            pad_x=9,
            min_width=32,
            font=("Segoe UI", 9, "bold"),
            parent_bg=GLASS["backdrop"],
        ).pack(side="right", padx=(3, 0))

    def _set_entry_placeholder(self) -> None:
        if self._entry is None:
            return
        self._entry.delete(0, "end")
        self._entry.insert(0, COMMAND_PLACEHOLDER)
        self._entry.configure(fg=GLASS["text_placeholder"])
        self._placeholder_active = True

    def _clear_entry_placeholder(self) -> None:
        if self._entry is None or not self._placeholder_active:
            return
        self._entry.delete(0, "end")
        self._entry.configure(fg=GLASS["text_primary"])
        self._placeholder_active = False

    def _on_entry_focus_in(self, _event: Any = None) -> None:
        self._clear_entry_placeholder()

    def _on_entry_focus_out(self, _event: Any = None) -> None:
        if self._entry is not None and not self._entry.get().strip():
            self._set_entry_placeholder()

    def _navigate_history(self, delta: int) -> str:
        if not self._command_history or self._entry is None:
            return "break"
        if self._history_index == -1:
            if delta < 0:
                self._history_index = len(self._command_history) - 1
            else:
                return "break"
        else:
            self._history_index = max(0, min(len(self._command_history), self._history_index + delta))

        self._clear_entry_placeholder()
        self._entry.delete(0, "end")
        if self._history_index >= len(self._command_history):
            self._history_index = -1
        else:
            self._entry.insert(0, self._command_history[self._history_index])
            self._entry.icursor("end")
        return "break"

    def _toggle_collapse(self) -> None:
        if self._root is None or self._expanded_canvas is None or self._collapsed_canvas is None:
            return
        if not self._collapsed:
            self._expanded_geometry = (
                max(600, self._root.winfo_width()),
                max(130, self._root.winfo_height()),
                self._root.winfo_x(),
                self._root.winfo_y(),
            )
            self._expanded_canvas.pack_forget()
            self._collapsed_canvas.pack(fill="both", expand=True)
            pill_w, pill_h = 260, 44
            ew, eh, hx, hy = self._expanded_geometry
            px = max(12, hx + ew - pill_w)
            py = max(40, hy + eh - pill_h)
            self._collapsed = True
            self._root.geometry(f"{pill_w}x{pill_h}+{px}+{py}")
            apply_win32_round_region(self._root, pill_w, pill_h, radius=pill_h // 2)
            if self._toast_win is not None and self._toast_win.winfo_exists():
                self._toast_win.withdraw()
        else:
            self._collapsed_canvas.pack_forget()
            self._expanded_canvas.pack(fill="both", expand=True)
            ew, eh, hx, hy = self._expanded_geometry
            self._collapsed = False
            self._root.geometry(f"{ew}x{eh}+{hx}+{hy}")
            apply_win32_round_region(self._root, ew, eh, radius=20)

    def _expand_and_voice(self) -> None:
        if self._collapsed:
            self._toggle_collapse()
        self._trigger_voice()

    def _sync_action_button(self, busy: bool) -> None:
        if self._action_btn is None:
            return
        if busy:
            self._action_btn.configure_pill(text="■ Стоп", variant="ruby")
        else:
            self._action_btn.configure_pill(text="▶ Пуск", variant="mint")

    def _on_action_btn(self) -> None:
        if self._busy:
            self._trigger_stop()
        else:
            self._trigger_text()

    def _on_drag_start(self, event: Any) -> None:
        self._drag_origin = (event.x, event.y)

    def _on_drag_move(self, event: Any) -> None:
        if self._root is None:
            return
        nx = self._root.winfo_x() + (event.x - self._drag_origin[0])
        ny = self._root.winfo_y() + (event.y - self._drag_origin[1])
        self._root.geometry(f"+{nx}+{ny}")
        self._reposition_toast()

    def _cycle_mode(self) -> None:
        order = ("auto", "guide", "ask_screen")
        labels = {
            "auto": "Авто",
            "guide": "🎯 Показать",
            "ask_screen": "🔍 Экран",
        }
        hints = {
            "auto": "Режим Авто: агент сам выбирает быстрые команды или клики по экрану.",
            "guide": "Режим «Только показать»: агент подсветит нужную кнопку, но НЕ будет кликать.",
            "ask_screen": "Режим «Экран»: агент только прочитает и объяснит то, что на экране.",
        }
        idx = (order.index(self._selected_mode) + 1) % len(order)
        self._selected_mode = order[idx]
        if self._mode_btn is not None:
            self._mode_btn.configure_pill(text=labels[self._selected_mode])
        self._show_toast(hints[self._selected_mode], GLASS["accent_cyan"], auto_hide_ms=4500)

    def _trigger_text(self) -> None:
        if self._entry is None or self._placeholder_active:
            return
        cmd = self._entry.get().strip()
        if not cmd:
            return
        if not self._command_history or self._command_history[-1] != cmd:
            self._command_history.append(cmd)
            if len(self._command_history) > 30:
                self._command_history = self._command_history[-30:]
        self._history_index = -1
        self._entry.delete(0, "end")
        force = None if self._selected_mode == "auto" else self._selected_mode
        self._run_command_async(cmd, force_mode=force)

    def _trigger_voice(self) -> None:
        if self._collapsed:
            self._toggle_collapse()
        if self._recording_voice:
            self._voice_stop_event.set()
            self._set_status("Распознаю речь...", GLASS["accent_amber"])
            return
        if self._busy:
            return

        self._busy = True
        self._recording_voice = True
        self.abort_event.clear()
        self._voice_stop_event.clear()
        self._sync_action_button(True)
        self._set_status("🎙 Слушаю... (или нажмите «Готово»)", GLASS["accent_cyan"])
        if self._voice_btn is not None:
            self._voice_btn.configure_pill(text="⏹ Готово", variant="amber")

        def _worker() -> None:
            try:
                wav_bytes = record_microphone_vad_wav(
                    max_seconds=self.config.vad_max_seconds,
                    silence_seconds=self.config.vad_silence_seconds,
                    speech_threshold=self.config.vad_speech_threshold,
                    abort_check=self.abort_event.is_set,
                    stop_check=self._voice_stop_event.is_set,
                )
                self._recording_voice = False
                if self.abort_event.is_set():
                    self._ui_queue.put(("toast", ("Запись отменена.", GLASS["text_muted"], 4000)))
                    return
                self._ui_queue.put(("voice_done", None))
                self._ui_queue.put(("status", ("Распознаю речь...", GLASS["accent_amber"])))
                stt = WhisperSTTClient(
                    transcriptions_url=self.config.stt_transcriptions_url(),
                    api_key=self.config.stt_api_key,
                    model=self.config.stt_model,
                    language=self.config.stt_language,
                    backend=self.config.stt_backend,
                    timeout=self.config.timeout_seconds,
                    local_model_size=self.config.stt_local_model,
                    on_status=lambda msg: self._ui_queue.put(("status", (msg, GLASS["accent_amber"]))),
                )
                transcript = stt.transcribe_bytes(wav_bytes, filename="hud_vad.wav")
                if not transcript:
                    self._ui_queue.put(
                        ("toast", ("Речь не распознана — попробуйте сказать чуть громче.", GLASS["accent_amber"], 6000))
                    )
                    return
                self._ui_queue.put(("toast", (f"🎙 «{transcript}»", GLASS["accent_cyan"], 5000)))
                force = None if self._selected_mode == "auto" else self._selected_mode
                self._execute_command_sync(transcript, force_mode=force)
            except Exception as exc:
                self._recording_voice = False
                friendly = format_friendly_error_ru(exc)
                self._ui_queue.put(("toast", (friendly, GLASS["accent_coral"], 0)))
            finally:
                self._recording_voice = False
                self._ui_queue.put(("idle", None))

        threading.Thread(target=_worker, daemon=True).start()

    def _trigger_stop(self) -> None:
        self.abort_event.set()
        self._voice_stop_event.set()
        if self._annotator is not None:
            self._annotator.clear()
        if self._busy:
            self._set_status("⛔ Остановлено", GLASS["accent_coral"])
            self._show_toast("Выполнение остановлено (Стоп / Esc).", GLASS["accent_coral"], auto_hide_ms=4500)

    def _run_command_async(self, command: str, *, force_mode: str | None = None) -> None:
        if self._busy:
            self._show_toast("Агент уже выполняет команду — нажмите «■ Стоп», чтобы прервать.", GLASS["accent_amber"], auto_hide_ms=4000)
            return
        self._busy = True
        self.abort_event.clear()
        self._sync_action_button(True)
        self._set_status("⚙ Выполняю…", GLASS["accent_cyan"])

        def _worker() -> None:
            try:
                self._execute_command_sync(command, force_mode=force_mode)
            except Exception as exc:
                friendly = format_friendly_error_ru(exc)
                self._ui_queue.put(("toast", (friendly, GLASS["accent_coral"], 0)))
                if "401" in str(exc) or "invalid token" in str(exc).lower():
                    self._ui_queue.put(("open_onboarding", None))
            finally:
                self._ui_queue.put(("idle", None))

        threading.Thread(target=_worker, daemon=True).start()

    def _capture_clean_screen(self):
        """Briefly hide HUD & toast during screenshot capture so Vision sees an unobstructed desktop."""
        if self._root is None:
            return capture_screen_optimized_base64(
                max_dim=self.config.vision_max_image_dim,
                jpeg_quality=self.config.vision_jpeg_quality,
            )
        hidden_evt = threading.Event()
        self._ui_queue.put(("hide_for_capture", hidden_evt))
        hidden_evt.wait(timeout=0.35)
        time.sleep(0.05)
        try:
            return capture_screen_optimized_base64(
                max_dim=self.config.vision_max_image_dim,
                jpeg_quality=self.config.vision_jpeg_quality,
            )
        finally:
            self._ui_queue.put(("restore_after_capture", None))

    def _active_external_window_title(self) -> str:
        """Return the real foreground application title behind the HUD (protects banking windows!)."""
        hwnd, title = _get_foreground_hwnd_and_title()
        if title and not self._is_own_window(hwnd, title):
            self._last_external_hwnd = hwnd
            self._last_external_title = title
            return title
        return self._last_external_title

    def _execute_command_sync(self, command: str, *, force_mode: str | None = None) -> None:
        if not self.config.openai_api_key and self.config.preset != "ollama":
            local_plan = try_local_fast_plan(command)
            if local_plan is not None:
                if local_plan.get("tool") in {"type_text", "press_hotkey", "window_control"}:
                    if _restore_foreground_hwnd(self._last_external_hwnd):
                        time.sleep(0.06)
                executor = FastToolExecutor(dry_run=self.config.dry_run, privacy_guard=self.guard)
                res = executor.execute(local_plan["tool"], local_plan["args"])
                self._ui_queue.put(
                    (
                        "toast",
                        (
                            res.message_ru,
                            GLASS["accent_mint"] if res.ok else GLASS["accent_coral"],
                            6500 if res.ok else 0,
                        ),
                    )
                )
                return
            self._ui_queue.put(
                (
                    "toast",
                    (
                        "Для экранных команд (Vision, «Объясни экран» и «Покажи кнопку») "
                        "добавьте бесплатный ключ Modelseed или выберите локальный Ollama.",
                        GLASS["accent_amber"],
                        0,
                    ),
                )
            )
            self._ui_queue.put(("open_onboarding", None))
            return

        if force_mode is None and self._last_external_hwnd:
            low_cmd = command.lower()
            if any(k in low_cmd for k in ("напечатай", "введи", "напиши", "нажми", "скопируй", "вставь", "сверни", "закрой")):
                if _restore_foreground_hwnd(self._last_external_hwnd):
                    time.sleep(0.06)

        router = LLMRouter(self.config, privacy_guard=self.guard, memory=self.memory)

        def _on_step(evt: dict[str, Any]) -> None:
            if self._annotator is not None:
                self._annotator.handle_router_event(evt)
            etype = str(evt.get("type", ""))
            if etype == "action":
                act = evt.get("action") or {}
                reason = str(act.get("reason") or act.get("action") or "")
                step_no = evt.get("step", 1)
                self._ui_queue.put(("status", (f"Шаг {step_no}: {reason[:34]}", GLASS["accent_cyan"])))
            elif etype == "guide":
                self._ui_queue.put(("status", (f"🎯 {str(evt.get('label_ru', ''))[:34]}", GLASS["accent_amber"])))
            elif etype == "blocked_privacy":
                self._ui_queue.put(("toast", (str(evt.get("reason") or "Заблокировано PrivacyGuard"), GLASS["accent_coral"], 0)))
            elif etype == "paused_user_takeover":
                self._ui_queue.put(("toast", (str(evt.get("message") or "Управление передано вам."), GLASS["accent_amber"], 7000)))

        def _confirm(action: dict[str, Any], reason: str) -> bool:
            detail = json.dumps(action, ensure_ascii=False)
            res = show_native_confirm_dialog(
                "ru-open-skydive — Подтверждение безопасности",
                f"{reason}\n\nДетали действия:\n{detail}\n\nРазрешить выполнение?",
            )
            return bool(res)

        ext_window = self._active_external_window_title()
        outcome = router.handle_command(
            command,
            active_window=ext_window,
            active_window_fn=self._active_external_window_title,
            capture_fn=self._capture_clean_screen,
            confirm_callback=None if self.config.dry_run else _confirm,
            abort_check=self.abort_event.is_set,
            on_step_event=_on_step,
            force_mode=force_mode,
        )
        reply_text = str(outcome["reply_ru"])
        color = GLASS["accent_mint"] if outcome["ok"] else GLASS["accent_coral"]
        is_long_or_error = (not outcome["ok"]) or outcome.get("mode") == "ask_screen" or len(reply_text) > 120
        auto_hide_ms = 0 if is_long_or_error else 8000
        self._ui_queue.put(("toast", (reply_text, color, auto_hide_ms)))
        if self.speak and outcome.get("reply_ru"):
            try:
                tts_backend = self.config.tts_backend if self.config.tts_backend != "none" else "edge-tts"
                speak_russian(
                    reply_text,
                    backend=tts_backend,
                    voice=self.config.tts_voice,
                    dry_run=self.config.dry_run,
                )
            except Exception:
                pass

    def _set_status(self, text: str, color: str = GLASS["text_muted"]) -> None:
        if self._status_lbl is not None:
            self._status_lbl.configure(text=text[:40], fg=color)

    def _cancel_toast_timer(self) -> None:
        if self._root is not None and self._toast_hide_after_id is not None:
            try:
                self._root.after_cancel(self._toast_hide_after_id)
            except Exception:
                pass
            self._toast_hide_after_id = None

    def _schedule_toast_hide(self, delay_ms: int) -> None:
        self._cancel_toast_timer()
        if self._root is None or delay_ms <= 0:
            return

        def _maybe_hide() -> None:
            self._toast_hide_after_id = None
            if self._toast_hovered:
                self._schedule_toast_hide(3000)
                return
            if self._toast_win is not None and self._toast_win.winfo_exists():
                self._toast_win.withdraw()

        self._toast_hide_after_id = self._root.after(delay_ms, _maybe_hide)

    def _reposition_toast(self) -> None:
        if self._root is None or self._toast_win is None:
            return
        try:
            if not self._toast_win.winfo_exists() or self._toast_win.state() == "withdrawn":
                return
            tw = self._toast_win.winfo_width()
            th = self._toast_win.winfo_height()
            hx = self._root.winfo_x()
            hy = self._root.winfo_y()
            hw = self._root.winfo_width()
            tx = max(12, hx + (hw - tw) // 2)
            ty = max(16, hy - th - 12)
            self._toast_win.geometry(f"+{tx}+{ty}")
        except Exception:
            pass

    def _show_toast(
        self,
        message: str,
        border_color: str = GLASS["accent_cyan"],
        *,
        auto_hide_ms: int = 8000,
    ) -> None:
        if self._root is None:
            return
        try:
            import tkinter as tk
        except Exception:
            return

        self._toast_full_message = message
        self._toast_border_color = border_color
        self._cancel_toast_timer()

        if self._toast_win is None or not self._toast_win.winfo_exists():
            win = tk.Toplevel(self._root)
            win.overrideredirect(True)
            win.attributes("-topmost", True)
            try:
                win.attributes("-alpha", 0.94)
            except Exception:
                pass
            win.configure(bg=GLASS["backdrop"])

            t_canvas = tk.Canvas(win, bg=GLASS["backdrop"], highlightthickness=0, bd=0)
            t_canvas.pack(fill="both", expand=True)

            body_row = tk.Frame(t_canvas, bg=GLASS["backdrop"])
            t_win_id = t_canvas.create_window(14, 10, window=body_row, anchor="nw")

            txt = tk.Text(
                body_row,
                bg=GLASS["backdrop"],
                fg=GLASS["text_primary"],
                bd=0,
                highlightthickness=0,
                wrap="word",
                font=("Segoe UI", 9),
                width=66,
                height=2,
                cursor="arrow",
            )
            txt.pack(side="left", fill="both", expand=True)

            actions_col = tk.Frame(body_row, bg=GLASS["backdrop"])
            actions_col.pack(side="right", anchor="ne", padx=(8, 0))

            def _copy_toast() -> None:
                text_to_copy = self._toast_full_message
                if not text_to_copy:
                    return
                res = set_clipboard_text(text_to_copy, dry_run=False)
                if not res.get("ok") and self._root is not None:
                    try:
                        self._root.clipboard_clear()
                        self._root.clipboard_append(text_to_copy)
                    except Exception:
                        pass
                if self._toast_copy_btn is not None:
                    self._toast_copy_btn.configure_pill(text="✓", variant="mint")
                    if self._root is not None:
                        self._root.after(
                            1400,
                            lambda: self._toast_copy_btn and self._toast_copy_btn.configure_pill(text="📋", variant="ghost"),
                        )

            self._toast_copy_btn = GlassPillButton(
                actions_col,
                tk,
                text="📋",
                command=_copy_toast,
                variant="ghost",
                height=24,
                pad_x=7,
                min_width=26,
                font=("Segoe UI", 8),
                parent_bg=GLASS["backdrop"],
            )
            self._toast_copy_btn.pack(side="left", padx=(0, 4))

            GlassPillButton(
                actions_col,
                tk,
                text="✕",
                command=win.withdraw,
                variant="danger_ghost",
                height=24,
                pad_x=7,
                min_width=24,
                font=("Segoe UI", 8, "bold"),
                parent_bg=GLASS["backdrop"],
            ).pack(side="left")

            def _on_enter(_e: Any) -> None:
                self._toast_hovered = True

            def _on_leave(_e: Any) -> None:
                self._toast_hovered = False

            win.bind("<Enter>", _on_enter)
            win.bind("<Leave>", _on_leave)
            self._register_own_hwnd(win)
            self._toast_win = win
            self._toast_canvas = t_canvas
            self._toast_text_widget = txt
            win._body_win_id = t_win_id  # type: ignore[attr-defined]

        est_lines = 0
        for paragraph in (message or "").splitlines() or [""]:
            est_lines += max(1, (len(paragraph) + 63) // 64)
        display_lines = max(1, min(10, est_lines))

        txt = self._toast_text_widget
        txt.configure(state="normal", height=display_lines)
        txt.delete("1.0", "end")
        txt.insert("1.0", message)
        txt.configure(state="disabled")

        tw = 610
        th = max(50, min(240, display_lines * 19 + 24))
        hx = self._root.winfo_x()
        hy = self._root.winfo_y()
        hw = self._root.winfo_width()
        tx = max(12, hx + (hw - tw) // 2)
        ty = max(16, hy - th - 12)

        self._toast_win.deiconify()
        self._toast_win.geometry(f"{tw}x{th}+{tx}+{ty}")
        self._toast_canvas.configure(width=tw, height=th)
        self._toast_canvas.itemconfigure(self._toast_win._body_win_id, width=tw - 28, height=th - 20)  # type: ignore[attr-defined]
        draw_liquid_glass_panel(
            self._toast_canvas,
            tw,
            th,
            radius=16,
            fill=GLASS["backdrop"],
            sheen=GLASS["sheen_soft"],
            border=GLASS["rim_outer"],
            specular=GLASS["rim_specular"],
            accent_bar=border_color,
        )
        apply_win32_round_region(self._toast_win, tw, th, radius=16)
        self._toast_win.lift()

        if auto_hide_ms > 0:
            self._schedule_toast_hide(auto_hide_ms)

    def _open_onboarding_card(self) -> None:
        if self._root is None:
            return
        try:
            import tkinter as tk
            from tkinter import ttk
        except Exception:
            return

        if self._onboarding_win is not None and self._onboarding_win.winfo_exists():
            self._onboarding_win.deiconify()
            self._onboarding_win.lift()
            return

        win = tk.Toplevel(self._root)
        win.title(SETTINGS_WINDOW_TITLE)
        win.attributes("-topmost", True)
        win.configure(bg=GLASS["backdrop"])
        win.resizable(False, False)
        self._onboarding_win = win

        try:
            if self._app_icon is None:
                self._app_icon = make_glass_app_icon(tk)
            win.iconphoto(False, self._app_icon)
        except Exception:
            pass

        win_w, win_h = 584, 514
        mon = get_primary_monitor()
        _, _, phys_w, phys_h = mon.physical_bounds
        hx = self._root.winfo_x()
        hy = self._root.winfo_y()
        hw = self._root.winfo_width()
        wx = max(16, min(phys_w - win_w - 16, hx + (hw - win_w) // 2))
        wy = max(24, min(phys_h - win_h - 60, hy - win_h - 48))
        win.geometry(f"{win_w}x{win_h}+{wx}+{wy}")

        apply_win32_glass_chrome(win, dark_titlebar=True, rounded_corners=True, alpha=0.96)
        self._register_own_hwnd(win)

        try:
            style = ttk.Style(win)
            if "clam" in style.theme_names():
                style.theme_use("clam")
            style.configure(
                "Glass.TCombobox",
                fieldbackground=GLASS["well_bg"],
                background=GLASS["surface"],
                foreground=GLASS["text_primary"],
                arrowcolor=GLASS["accent_cyan"],
                bordercolor=GLASS["well_border"],
                lightcolor=GLASS["well_border"],
                darkcolor=GLASS["well_bg"],
                padding=5,
            )
            style.map(
                "Glass.TCombobox",
                fieldbackground=[("readonly", GLASS["well_bg"]), ("focus", GLASS["well_bg"])],
                foreground=[("readonly", GLASS["text_primary"])],
                bordercolor=[("focus", GLASS["accent_cyan"])],
                selectbackground=[("readonly", GLASS["well_bg"])],
                selectforeground=[("readonly", GLASS["text_primary"])],
            )
        except Exception:
            pass

        # Luminous Liquid Glass top accent bar inside window
        top_glow = tk.Canvas(win, height=3, bg=GLASS["backdrop"], highlightthickness=0, bd=0)
        top_glow.pack(fill="x")
        top_glow.create_line(24, 1, win_w - 24, 1, fill=GLASS["rim_specular"], width=1)

        # Header
        tk.Label(
            win,
            text="⚡ Настройка ru-open-skydive",
            fg=GLASS["accent_cyan"],
            bg=GLASS["backdrop"],
            font=("Segoe UI", 12, "bold"),
        ).pack(anchor="w", padx=20, pady=(12, 2))

        tk.Label(
            win,
            text="Выберите облако Modelseed (работает в РФ без VPN) или свои локальные модели Ollama.",
            fg=GLASS["text_muted"],
            bg=GLASS["backdrop"],
            font=("Segoe UI", 9),
        ).pack(anchor="w", padx=20, pady=(0, 12))

        active_provider = tk.StringVar(value="ollama" if self.config.preset == "ollama" else "modelseed")
        feedback_lbl_ref: list[Any] = []

        def _set_feedback(msg: str, color: str = "#7dd3fc") -> None:
            if feedback_lbl_ref and feedback_lbl_ref[0].winfo_exists():
                feedback_lbl_ref[0].configure(text=msg, fg=color)

        # Apple Liquid Glass Segmented Tab Control
        segmented_holder = tk.Frame(win, bg=GLASS["backdrop"])
        segmented_holder.pack(fill="x", padx=20, pady=(0, 12))

        # Elevated frosted glass card container with delicate hairline divider
        card_outer = tk.Frame(
            win,
            bg=GLASS["surface"],
            highlightbackground=GLASS["divider"],
            highlightthickness=1,
        )
        card_outer.pack(fill="x", padx=20, pady=(0, 10))
        body = tk.Frame(card_outer, bg=GLASS["surface"])
        body.pack(fill="both", expand=True, padx=14, pady=12)

        # ==================== PANE 1: MODELSEED CLOUD ====================
        cloud_pane = tk.Frame(body, bg=GLASS["surface"])

        tk.Label(
            cloud_pane,
            text="API-ключ Modelseed (200+ бесплатных кредитов без карты):",
            fg=GLASS["text_secondary"],
            bg=GLASS["surface"],
            font=("Segoe UI", 8, "bold"),
        ).pack(anchor="w", pady=(0, 5))

        key_row = tk.Frame(cloud_pane, bg=GLASS["surface"])
        key_row.pack(fill="x", pady=(0, 10))

        initial_key = self.config.openai_api_key if self.config.openai_api_key != "ollama" else ""
        key_var = tk.StringVar(value=initial_key)

        def _read_clipboard_safe() -> str:
            clip = get_clipboard_text()
            if clip:
                return clip
            try:
                return str(win.clipboard_get())
            except Exception:
                return ""

        def _paste_key_btn() -> None:
            clip = _read_clipboard_safe().strip()
            if not clip:
                _set_feedback("Буфер обмена пуст — скопируйте ключ на console.modelseed.dev.", GLASS["accent_amber"])
                return
            key_var.set(clip)
            _set_feedback("Ключ вставлен — нажмите «Сохранить и проверить».", GLASS["accent_cyan"])

        def _verify_cloud_async(raw_key_override: str | None = None) -> None:
            rk = (raw_key_override if raw_key_override is not None else key_var.get()).strip()
            if not rk:
                _set_feedback("Вставьте ключ (sk-...) или нажмите «Получить ключ».", GLASS["accent_amber"])
                return
            _set_feedback("⏳ Проверяю ключ на ruapi.modelseed.dev...", GLASS["accent_cyan"])
            chosen_f = sanitize_modelseed_model(parse_model_option(cloud_fast_var.get()), default=DEFAULT_FAST_MODEL)
            chosen_v = sanitize_modelseed_model(parse_model_option(cloud_vision_var.get()), default=DEFAULT_VISION_MODEL)
            probe_cfg = AgentConfig.from_env(
                preset="modelseed",
                env={
                    "MODELSEED_API_KEY": rk,
                    "MODELSEED_REGION": "ru",
                    "FAST_MODEL": chosen_f,
                    "VISION_MODEL": chosen_v,
                },
            )

            def _worker() -> None:
                ok, msg = verify_api_key(probe_cfg, timeout=8.0)

                def _update() -> None:
                    if win.winfo_exists():
                        _set_feedback(
                            ("✓ " if ok else "✕ ") + msg,
                            GLASS["accent_mint"] if ok else GLASS["accent_coral"],
                        )

                self._ui_queue.put(("call", _update))

            threading.Thread(target=_worker, daemon=True).start()

        GlassPillButton(
            key_row,
            tk,
            text="⚡ Тест",
            command=_verify_cloud_async,
            variant="frost_accent",
            height=34,
            pad_x=11,
            font=("Segoe UI", 8, "bold"),
            parent_bg=GLASS["surface"],
        ).pack(side="right", padx=(5, 0))

        GlassPillButton(
            key_row,
            tk,
            text="📋 Вставить",
            command=_paste_key_btn,
            variant="frost",
            height=34,
            pad_x=10,
            font=("Segoe UI", 8, "bold"),
            parent_bg=GLASS["surface"],
        ).pack(side="right", padx=(6, 0))

        key_glass = GlassEntry(
            key_row,
            tk,
            textvariable=key_var,
            height=34,
            font=("Consolas", 10),
            parent_bg=GLASS["surface"],
        )
        key_glass.pack(side="left", fill="x", expand=True)
        bind_ru_safe_entry_shortcuts(key_glass.entry, tk)

        cur_fast = sanitize_modelseed_model(self.config.fast_model, default=DEFAULT_FAST_MODEL)
        cur_vision = sanitize_modelseed_model(self.config.vision_model, default=DEFAULT_VISION_MODEL)
        fast_ids = list(MODELSEED_FAST_MODELS)
        if cur_fast not in fast_ids:
            fast_ids.insert(0, cur_fast)
        vision_ids = list(MODELSEED_VISION_MODELS)
        if cur_vision not in vision_ids:
            vision_ids.insert(0, cur_vision)

        tk.Label(
            cloud_pane,
            text="Быстрая модель (команды без экрана):",
            fg=GLASS["text_secondary"],
            bg=GLASS["surface"],
            font=("Segoe UI", 8, "bold"),
        ).pack(anchor="w", pady=(0, 3))

        cloud_fast_var = tk.StringVar(value=format_model_option(cur_fast))
        ttk.Combobox(
            cloud_pane,
            textvariable=cloud_fast_var,
            values=[format_model_option(m) for m in fast_ids],
            state="readonly",
            style="Glass.TCombobox",
            font=("Segoe UI", 9),
        ).pack(fill="x", pady=(0, 9))

        tk.Label(
            cloud_pane,
            text="Vision-модель (экран · клики и «Объясни экран»):",
            fg=GLASS["text_secondary"],
            bg=GLASS["surface"],
            font=("Segoe UI", 8, "bold"),
        ).pack(anchor="w", pady=(0, 3))

        cloud_vision_var = tk.StringVar(value=format_model_option(cur_vision))
        ttk.Combobox(
            cloud_pane,
            textvariable=cloud_vision_var,
            values=[format_model_option(m) for m in vision_ids],
            state="readonly",
            style="Glass.TCombobox",
            font=("Segoe UI", 9),
        ).pack(fill="x", pady=(0, 12))

        cloud_btns = tk.Frame(cloud_pane, bg=GLASS["surface"])
        cloud_btns.pack(fill="x")

        def _save_cloud() -> None:
            raw_key = key_var.get().strip()
            if not raw_key:
                _set_feedback(
                    "Вставьте API-ключ Modelseed (sk-...) или нажмите «Получить ключ».",
                    GLASS["accent_amber"],
                )
                return
            self.config = apply_modelseed_preset_env(
                raw_key,
                env_path=self.env_path,
                region="ru",
                fast_model=cloud_fast_var.get(),
                vision_model=cloud_vision_var.get(),
            )
            _apply_shared_toggles()
            self._set_status(self._ready_status_text(), GLASS["accent_mint"])
            _set_feedback("⏳ Сохранено, проверяю подключение...", GLASS["accent_cyan"])

            saved_cfg = self.config

            def _check_worker() -> None:
                ok, msg = verify_api_key(saved_cfg, timeout=8.0)

                def _done() -> None:
                    if ok:
                        self._show_toast(f"✓ {msg}", GLASS["accent_mint"], auto_hide_ms=7000)
                        if win.winfo_exists():
                            win.destroy()
                    else:
                        if win.winfo_exists():
                            _set_feedback(f"Сохранено, но ключ не прошёл проверку: {msg}", GLASS["accent_coral"])
                        else:
                            self._show_toast(msg, GLASS["accent_coral"], auto_hide_ms=0)

                self._ui_queue.put(("call", _done))

            threading.Thread(target=_check_worker, daemon=True).start()

        def _reset_cloud_defaults() -> None:
            cloud_fast_var.set(format_model_option(DEFAULT_FAST_MODEL))
            cloud_vision_var.set(format_model_option(DEFAULT_VISION_MODEL))
            _set_feedback(
                f"Восстановлены модели по умолчанию: {DEFAULT_FAST_MODEL} + {DEFAULT_VISION_MODEL}",
                "#7dd3fc",
            )

        GlassPillButton(
            cloud_btns,
            tk,
            text="💾 Сохранить и проверить",
            command=_save_cloud,
            variant="mint",
            height=34,
            pad_x=14,
            font=("Segoe UI", 9, "bold"),
            parent_bg=GLASS["surface"],
        ).pack(side="left", padx=(0, 8))

        GlassPillButton(
            cloud_btns,
            tk,
            text="🔑 Получить ключ (200+ кр.)",
            command=lambda: webbrowser.open(HUD_SIGNUP_URL),
            variant="blue",
            height=34,
            pad_x=12,
            font=("Segoe UI", 9, "bold"),
            parent_bg=GLASS["surface"],
        ).pack(side="left", padx=(0, 6))

        GlassPillButton(
            cloud_btns,
            tk,
            text="↺ Сброс",
            command=_reset_cloud_defaults,
            variant="ghost",
            height=34,
            pad_x=10,
            font=("Segoe UI", 8, "bold"),
            parent_bg=GLASS["surface"],
        ).pack(side="right")

        # ==================== PANE 2: LOCAL OLLAMA (AUTO-DISCOVERY) ====================
        ollama_pane = tk.Frame(body, bg=GLASS["surface"])

        tk.Label(
            ollama_pane,
            text="Адрес локального Ollama (автосканирование ваших моделей на ПК):",
            fg=GLASS["text_secondary"],
            bg=GLASS["surface"],
            font=("Segoe UI", 8, "bold"),
        ).pack(anchor="w", pady=(0, 5))

        ollama_url_row = tk.Frame(ollama_pane, bg=GLASS["surface"])
        ollama_url_row.pack(fill="x", pady=(0, 10))

        cur_ollama_url = (
            os.environ.get("OLLAMA_BASE_URL", "").strip()
            or (self.config.anthropic_base_url if self.config.preset == "ollama" else DEFAULT_OLLAMA_BASE_URL)
            or DEFAULT_OLLAMA_BASE_URL
        )
        ollama_url_var = tk.StringVar(value=cur_ollama_url)

        cur_local_fast = self.config.fast_model if self.config.preset == "ollama" else "qwen2.5:7b"
        cur_local_vision = self.config.vision_model if self.config.preset == "ollama" else "qwen2.5vl:7b"
        ollama_fast_var = tk.StringVar(value=cur_local_fast)
        ollama_vision_var = tk.StringVar(value=cur_local_vision)

        def _scan_ollama_async() -> None:
            target_url = ollama_url_var.get().strip() or DEFAULT_OLLAMA_BASE_URL
            _set_feedback(f"⏳ Сканирую локальные модели Ollama ({target_url})...", GLASS["accent_cyan"])

            def _worker() -> None:
                reachable, models, status_ru = discover_ollama_models(target_url, timeout=1.8)

                def _update() -> None:
                    if not win.winfo_exists():
                        return
                    if models:
                        ollama_fast_combo.configure(values=models)
                        ollama_vision_combo.configure(values=models)
                        rec_fast, rec_vision = pick_default_ollama_models(models)
                        if ollama_fast_var.get().strip() not in models:
                            ollama_fast_var.set(rec_fast)
                        if ollama_vision_var.get().strip() not in models:
                            ollama_vision_var.set(rec_vision)
                        _set_feedback(f"✓ {status_ru}", GLASS["accent_mint"])
                    else:
                        _set_feedback(status_ru, GLASS["accent_amber"])

                self._ui_queue.put(("call", _update))

            threading.Thread(target=_worker, daemon=True).start()

        GlassPillButton(
            ollama_url_row,
            tk,
            text="🔄 Сканировать",
            command=_scan_ollama_async,
            variant="frost_accent",
            height=34,
            pad_x=11,
            font=("Segoe UI", 8, "bold"),
            parent_bg=GLASS["surface"],
        ).pack(side="right", padx=(6, 0))

        ollama_url_glass = GlassEntry(
            ollama_url_row,
            tk,
            textvariable=ollama_url_var,
            height=34,
            font=("Consolas", 10),
            parent_bg=GLASS["surface"],
        )
        ollama_url_glass.pack(side="left", fill="x", expand=True)
        bind_ru_safe_entry_shortcuts(ollama_url_glass.entry, tk)

        tk.Label(
            ollama_pane,
            text="Локальная Fast-модель (найденные в Ollama модели):",
            fg=GLASS["text_secondary"],
            bg=GLASS["surface"],
            font=("Segoe UI", 8, "bold"),
        ).pack(anchor="w", pady=(0, 3))

        ollama_fast_combo = ttk.Combobox(
            ollama_pane,
            textvariable=ollama_fast_var,
            values=[cur_local_fast, "qwen2.5:7b"],
            state="normal",
            style="Glass.TCombobox",
            font=("Consolas", 9),
        )
        ollama_fast_combo.pack(fill="x", pady=(0, 9))

        tk.Label(
            ollama_pane,
            text="Локальная Vision-модель (для скриншотов, например qwen2.5vl / llava):",
            fg=GLASS["text_secondary"],
            bg=GLASS["surface"],
            font=("Segoe UI", 8, "bold"),
        ).pack(anchor="w", pady=(0, 3))

        ollama_vision_combo = ttk.Combobox(
            ollama_pane,
            textvariable=ollama_vision_var,
            values=[cur_local_vision, "qwen2.5vl:7b", "llava:latest"],
            state="normal",
            style="Glass.TCombobox",
            font=("Consolas", 9),
        )
        ollama_vision_combo.pack(fill="x", pady=(0, 12))

        ollama_btns = tk.Frame(ollama_pane, bg=GLASS["surface"])
        ollama_btns.pack(fill="x")

        def _save_ollama() -> None:
            self.config = apply_ollama_preset_env(
                base_url=ollama_url_var.get().strip() or DEFAULT_OLLAMA_BASE_URL,
                fast_model=ollama_fast_var.get().strip(),
                vision_model=ollama_vision_var.get().strip(),
                env_path=self.env_path,
            )
            _apply_shared_toggles()
            self._set_status(self._ready_status_text(), GLASS["accent_mint"])
            self._show_toast(
                f"✓ Включён локальный Ollama: {self.config.fast_model} + {self.config.vision_model}",
                GLASS["accent_mint"],
                auto_hide_ms=7000,
            )
            win.destroy()

        GlassPillButton(
            ollama_btns,
            tk,
            text="💾 Включить локальный Ollama",
            command=_save_ollama,
            variant="mint",
            height=34,
            pad_x=14,
            font=("Segoe UI", 9, "bold"),
            parent_bg=GLASS["surface"],
        ).pack(side="left")

        # ==================== SHARED PREFERENCES + STATUS ====================
        prefs_frame = tk.Frame(win, bg=GLASS["backdrop"])
        prefs_frame.pack(fill="x", padx=20, pady=(2, 4))

        speak_var = tk.BooleanVar(value=self.speak)
        cua_bin = find_cua_driver_binary(self.config.cua_driver_path)
        cua_var = tk.BooleanVar(value=(self.config.backend == "cua"))

        def _apply_shared_toggles() -> None:
            self.speak = bool(speak_var.get())
            new_backend = "cua" if cua_var.get() else "win32"
            self.config = dataclasses.replace(
                self.config,
                backend=new_backend,
                tts_backend="edge-tts" if self.speak else "none",
            )
            save_env_values(
                {
                    "AGENT_BACKEND": new_backend,
                    "TTS_BACKEND": "edge-tts" if self.speak else "none",
                },
                env_path=self.env_path,
            )

        tk.Checkbutton(
            prefs_frame,
            text="Озвучивать ответы голосом (edge-tts)",
            variable=speak_var,
            bg=GLASS["backdrop"],
            fg=GLASS["text_secondary"],
            selectcolor=GLASS["well_bg"],
            activebackground=GLASS["backdrop"],
            activeforeground=GLASS["text_primary"],
            font=("Segoe UI", 8),
        ).pack(anchor="w")

        cua_label = (
            "Фоновый режим без захвата мыши (Cua Driver установлен)"
            if cua_bin
            else "Фоновый режим без захвата мыши (Cua Driver не найден — автооткат Win32)"
        )
        tk.Checkbutton(
            prefs_frame,
            text=cua_label,
            variable=cua_var,
            bg=GLASS["backdrop"],
            fg=GLASS["text_muted"],
            selectcolor=GLASS["well_bg"],
            activebackground=GLASS["backdrop"],
            activeforeground=GLASS["text_primary"],
            font=("Segoe UI", 8),
        ).pack(anchor="w")

        feedback_lbl = tk.Label(
            win,
            text="",
            fg="#7dd3fc",
            bg=GLASS["backdrop"],
            wraplength=540,
            justify="left",
            font=("Segoe UI", 8),
        )
        feedback_lbl.pack(anchor="w", padx=20, pady=(4, 4))
        feedback_lbl_ref.append(feedback_lbl)

        footer = tk.Frame(win, bg=GLASS["backdrop"])
        footer.pack(fill="x", padx=20, pady=(2, 12))
        tk.Label(
            footer,
            text="Протокол Vision (anthropic/openai) подбирается автоматически",
            fg=GLASS["text_placeholder"],
            bg=GLASS["backdrop"],
            font=("Segoe UI", 8),
        ).pack(side="left")

        GlassPillButton(
            footer,
            tk,
            text="Закрыть",
            command=win.destroy,
            variant="ghost",
            height=28,
            pad_x=12,
            font=("Segoe UI", 8, "bold"),
            parent_bg=GLASS["backdrop"],
        ).pack(side="right")

        def _try_autofill_clipboard_key(_event: Any = None) -> None:
            if active_provider.get() != "modelseed":
                return
            if key_var.get().strip():
                return
            detected = extract_clipboard_modelseed_key(_read_clipboard_safe())
            if detected:
                key_var.set(detected)
                _set_feedback(
                    "✓ Ключ Modelseed найден в буфере обмена — нажмите «Сохранить и проверить»!",
                    GLASS["accent_mint"],
                )

        def _switch_tab(tab: str) -> None:
            active_provider.set(tab)
            if tab == "modelseed":
                ollama_pane.pack_forget()
                cloud_pane.pack(fill="both", expand=True)
                _set_feedback("", "#7dd3fc")
                _try_autofill_clipboard_key()
            else:
                cloud_pane.pack_forget()
                ollama_pane.pack(fill="both", expand=True)
                _scan_ollama_async()

        GlassSegmentedControl(
            segmented_holder,
            tk,
            options=[
                ("modelseed", "☁ Modelseed (облако · без VPN)"),
                ("ollama", "🦙 Локальный Ollama (на ПК)"),
            ],
            initial=active_provider.get(),
            on_change=_switch_tab,
            height=38,
            parent_bg=GLASS["backdrop"],
        ).pack(fill="x")

        win.bind("<FocusIn>", _try_autofill_clipboard_key)
        _switch_tab(active_provider.get())

    def _poll_ui_queue(self) -> None:
        if self._root is None:
            return
        while True:
            try:
                kind, payload = self._ui_queue.get_nowait()
            except queue.Empty:
                break
            if kind == "call":
                try:
                    payload()
                except Exception:
                    pass
            elif kind == "status":
                text, color = payload
                self._set_status(text, color)
            elif kind == "toast":
                if len(payload) == 3:
                    text, color, hide_ms = payload
                    self._show_toast(text, color, auto_hide_ms=hide_ms)
                else:
                    text, color = payload
                    self._show_toast(text, color)
            elif kind == "open_onboarding":
                self._open_onboarding_card()
            elif kind == "voice_done":
                if self._voice_btn is not None:
                    self._voice_btn.configure_pill(text="🎙 Голос", variant="blue")
            elif kind == "hide_for_capture":
                evt: threading.Event = payload
                try:
                    self._root.attributes("-alpha", 0.0)
                    if self._toast_win is not None and self._toast_win.winfo_exists():
                        self._toast_win.attributes("-alpha", 0.0)
                    self._root.update_idletasks()
                except Exception:
                    pass
                evt.set()
            elif kind == "restore_after_capture":
                try:
                    self._root.attributes("-alpha", 0.95)
                    if self._toast_win is not None and self._toast_win.winfo_exists():
                        self._toast_win.attributes("-alpha", 0.95)
                except Exception:
                    pass
            elif kind == "idle":
                self._busy = False
                self._recording_voice = False
                self._sync_action_button(False)
                if self._voice_btn is not None:
                    self._voice_btn.configure_pill(text="🎙 Голос", variant="blue")
                self._set_status(self._ready_status_text(), GLASS["text_muted"])
        try:
            self._root.after(60, self._poll_ui_queue)
        except Exception:
            pass

    def _poll_privacy_status(self) -> None:
        if self._root is None:
            return
        try:
            hwnd, win_title = _get_foreground_hwnd_and_title()
            if win_title and not self._is_own_window(hwnd, win_title):
                self._last_external_hwnd = hwnd
                self._last_external_title = win_title
                allowed, _reason = self.guard.can_capture(win_title)
                if self._privacy_lbl is not None:
                    if allowed:
                        self._privacy_lbl.configure(text="● Защита", fg=GLASS["accent_mint"])
                    else:
                        self._privacy_lbl.configure(text="● Банк защищён", fg=GLASS["accent_coral"])
            self._root.after(500, self._poll_privacy_status)
        except Exception:
            pass

    def _start_global_hotkeys_best_effort(self) -> None:
        try:
            from pynput import keyboard
        except ImportError:
            return
        tokens = [
            f"<{p.strip().lower()}>" if len(p.strip()) > 1 else p.strip().lower()
            for p in self.config.hotkey.split("+")
            if p.strip()
        ]
        hotkey_spec = "+".join(tokens)

        def _on_ptt() -> None:
            if self._root is not None:
                self._root.after(0, self._trigger_voice)

        def _on_esc() -> None:
            if self._busy and self._root is not None:
                self._root.after(0, self._trigger_stop)

        try:
            listener = keyboard.GlobalHotKeys({hotkey_spec: _on_ptt, "<esc>": _on_esc})
            listener.start()
            self._hotkey_listener = listener
        except Exception:
            self._hotkey_listener = None

    def _stop_hotkeys(self) -> None:
        if self._hotkey_listener is not None:
            try:
                self._hotkey_listener.stop()
            except Exception:
                pass
            self._hotkey_listener = None

    def _on_close(self) -> None:
        self.abort_event.set()
        self._voice_stop_event.set()
        self._cancel_toast_timer()
        self._stop_hotkeys()
        if self._root is not None:
            self._root.destroy()


def launch_skydive_hud(config: AgentConfig, *, speak: bool = False) -> int:
    """Launch the Apple Liquid Glass floating Windows HUD."""
    hud = SkydiveHUD(config, speak=speak)
    return hud.run()
