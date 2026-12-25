"""Skydive-style floating capsule HUD for Windows (`--hud`, v0.3.0).

Built purely on Python's stdlib `tkinter` + Win32 `ctypes` (zero extra GUI packages):
  - Translucent dark topmost capsule bar anchored bottom-center (draggable)
  - Live PrivacyGuard status indicator (green safe / red banking shield)
  - Adaptive VAD voice button (`Голос`), instant Russian text bar, and red `Стоп` button
  - Mode switcher (`Авто` | `🎯 Только показать` Guide Mode | `🔍 Объясни экран`)
  - 4 one-click instant workflow presets for immediate "Aha!" experience
  - Built-in visual onboarding card when no API key is configured (no black CMD editing!)
  - Integrated click-through `ScreenAnnotator` and native topmost risk confirmation dialogs.
"""

from __future__ import annotations

import dataclasses
import json
import os
import queue
import sys
import threading
import webbrowser
from pathlib import Path
from typing import Any

from voice_pc_agent.audio import WhisperSTTClient, record_microphone_vad_wav, speak_russian
from voice_pc_agent.config import (
    DEFAULT_FAST_MODEL,
    DEFAULT_VISION_MODEL,
    MODELSEED_FAST_MODELS,
    MODELSEED_VISION_MODELS,
    AgentConfig,
    infer_vision_protocol,
    load_dotenv,
    sanitize_modelseed_model,
)
from voice_pc_agent.cua_backend import find_cua_driver_binary
from voice_pc_agent.cyrillic_input import show_native_confirm_dialog
from voice_pc_agent.dpi import enable_windows_dpi_awareness, get_primary_monitor
from voice_pc_agent.fast_tools import FastToolExecutor, try_local_fast_plan
from voice_pc_agent.llm_router import LLMRouter, SessionMemory
from voice_pc_agent.overlay import ScreenAnnotator
from voice_pc_agent.privacy import PrivacyGuard, get_foreground_window_title

HUD_WINDOW_TITLE = "ru-open-skydive HUD"
HUD_SIGNUP_URL = (
    "https://console.modelseed.dev/sign-up"
    "?model=ru-open-skydive&tool=ru-open-skydive"
    "&utm_source=hud&utm_medium=onboarding&utm_campaign=ru-open-skydive"
)

QUICK_WORKFLOWS: tuple[dict[str, str], ...] = (
    {
        "label": "🔍 Объясни экран",
        "mode": "ask_screen",
        "command": "Объясни, что сейчас открыто на экране, и если есть ошибка — как её исправить.",
    },
    {
        "label": "🎯 Покажи настройки",
        "mode": "guide",
        "command": "Покажи, где на экране кнопка настроек или главное меню",
    },
    {
        "label": "🛒 Найди на Ozon",
        "mode": "auto",
        "command": "Открой Ozon и найди SSD 2 ТБ",
    },
    {
        "label": "🖥 Свернуть всё",
        "mode": "auto",
        "command": "Сверни все окна",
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
    resolved_fast = sanitize_modelseed_model(fast_model, default=DEFAULT_FAST_MODEL)
    resolved_vision = sanitize_modelseed_model(vision_model, default=DEFAULT_VISION_MODEL)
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


class SkydiveHUD:
    """Floating bottom-center Skydive-style desktop capsule UI with voice VAD, Guide & PrivacyGuard."""

    def __init__(self, config: AgentConfig, *, env_path: str | Path = ".env", speak: bool = False) -> None:
        self.config = config
        self.env_path = Path(env_path)
        self.speak = speak
        self.guard = PrivacyGuard(
            extra_blocked_windows=config.extra_blocked_windows,
            extra_risky_keywords=config.extra_risky_keywords,
        )
        self.memory = SessionMemory(max_turns=config.session_memory_turns)
        self.abort_event = threading.Event()
        self._busy = False
        self._ui_queue: queue.Queue[tuple[str, Any]] = queue.Queue()
        self._selected_mode = "auto"  # auto | guide | ask_screen
        self._drag_origin = (0, 0)
        self._onboarding_win: Any = None
        self._toast_win: Any = None
        self._toast_label: Any = None
        self._annotator: ScreenAnnotator | None = None
        self._root: Any = None
        self._entry: Any = None
        self._privacy_lbl: Any = None
        self._status_lbl: Any = None
        self._mode_btn: Any = None
        self._backend_btn: Any = None
        self._voice_btn: Any = None
        self._stop_btn: Any = None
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
            root.attributes("-alpha", 0.96)
        except Exception:
            pass
        root.configure(bg="#0b1120")

        mon = get_primary_monitor()
        _, _, phys_w, phys_h = mon.physical_bounds
        hud_w = min(700, max(540, int(phys_w * 0.42)))
        hud_h = 126
        pos_x = max(12, (phys_w - hud_w) // 2)
        pos_y = max(40, phys_h - hud_h - 62)
        root.geometry(f"{hud_w}x{hud_h}+{pos_x}+{pos_y}")

        self._build_ui(tk, root)
        self._annotator = ScreenAnnotator(root, enabled=self.config.enable_overlay)
        self._start_global_hotkeys_best_effort()
        self._poll_ui_queue()
        self._poll_privacy_status()

        # Automatically offer visual setup card on first launch when API key is missing
        if not self.config.openai_api_key and self.config.preset != "ollama":
            root.after(350, self._open_onboarding_card)

        try:
            root.mainloop()
        finally:
            self._stop_hotkeys()
        return 0

    def _build_ui(self, tk: Any, root: Any) -> None:
        outer = tk.Frame(root, bg="#0b1120", highlightbackground="#22d3ee", highlightthickness=1)
        outer.pack(fill="both", expand=True)

        # Row 1: Drag header + live PrivacyGuard badge + model + mode toggle + settings/close
        top = tk.Frame(outer, bg="#0f172a", height=28)
        top.pack(fill="x", padx=2, pady=(2, 0))
        top.bind("<ButtonPress-1>", self._on_drag_start)
        top.bind("<B1-Motion>", self._on_drag_move)

        brand = tk.Label(
            top,
            text="  ⚡ ru-open-skydive v0.4",
            fg="#38bdf8",
            bg="#0f172a",
            font=("Segoe UI", 9, "bold"),
            cursor="fleur",
        )
        brand.pack(side="left")
        brand.bind("<ButtonPress-1>", self._on_drag_start)
        brand.bind("<B1-Motion>", self._on_drag_move)

        self._privacy_lbl = tk.Label(
            top,
            text="🛡 Экран разрешён",
            fg="#4ade80",
            bg="#0f172a",
            font=("Segoe UI", 8, "bold"),
        )
        self._privacy_lbl.pack(side="left", padx=(10, 6))

        self._status_lbl = tk.Label(
            top,
            text=f"{self.config.fast_model} · {self.config.hotkey.upper()}",
            fg="#94a3b8",
            bg="#0f172a",
            font=("Segoe UI", 8),
        )
        self._status_lbl.pack(side="left", padx=4)

        close_btn = tk.Button(
            top,
            text="✕",
            command=self._on_close,
            bg="#0f172a",
            fg="#94a3b8",
            activebackground="#ef4444",
            activeforeground="#ffffff",
            bd=0,
            font=("Segoe UI", 9, "bold"),
            padx=7,
            cursor="hand2",
        )
        close_btn.pack(side="right")

        cfg_btn = tk.Button(
            top,
            text="⚙ Ключ / Модели",
            command=self._open_onboarding_card,
            bg="#1e293b",
            fg="#e2e8f0",
            activebackground="#334155",
            activeforeground="#ffffff",
            bd=0,
            font=("Segoe UI", 8),
            padx=8,
            pady=1,
            cursor="hand2",
        )
        cfg_btn.pack(side="right", padx=3, pady=3)

        self._mode_btn = tk.Button(
            top,
            text="Режим: Авто",
            command=self._cycle_mode,
            bg="#1e293b",
            fg="#38bdf8",
            activebackground="#334155",
            activeforeground="#ffffff",
            bd=0,
            font=("Segoe UI", 8, "bold"),
            padx=8,
            pady=1,
            cursor="hand2",
        )
        self._mode_btn.pack(side="right", padx=3, pady=3)

        self._backend_btn = tk.Button(
            top,
            text="🖥 Фон (CUA)" if self.config.backend == "cua" else "⚡ Win32",
            command=self._toggle_backend,
            bg="#1e293b",
            fg="#a78bfa" if self.config.backend == "cua" else "#cbd5e1",
            activebackground="#334155",
            activeforeground="#ffffff",
            bd=0,
            font=("Segoe UI", 8, "bold"),
            padx=8,
            pady=1,
            cursor="hand2",
        )
        self._backend_btn.pack(side="right", padx=3, pady=3)

        # Row 2: Voice VAD button + Command Input + Run + Stop
        mid = tk.Frame(outer, bg="#0b1120")
        mid.pack(fill="x", padx=8, pady=(8, 4))

        self._voice_btn = tk.Button(
            mid,
            text="🎙 Голос",
            command=self._trigger_voice,
            bg="#0284c7",
            fg="#ffffff",
            activebackground="#0369a1",
            activeforeground="#ffffff",
            bd=0,
            font=("Segoe UI", 9, "bold"),
            padx=12,
            pady=6,
            cursor="hand2",
        )
        self._voice_btn.pack(side="left", padx=(0, 6))

        self._entry = tk.Entry(
            mid,
            bg="#111827",
            fg="#f8fafc",
            insertbackground="#38bdf8",
            relief="flat",
            highlightbackground="#334155",
            highlightcolor="#22d3ee",
            highlightthickness=1,
            font=("Segoe UI", 10),
        )
        self._entry.pack(side="left", fill="x", expand=True, ipady=5, padx=(0, 6))
        self._entry.bind("<Return>", lambda _e: self._trigger_text())
        self._entry.bind("<Escape>", lambda _e: self._trigger_stop())

        run_btn = tk.Button(
            mid,
            text="▶",
            command=self._trigger_text,
            bg="#10b981",
            fg="#052e16",
            activebackground="#059669",
            activeforeground="#ffffff",
            bd=0,
            font=("Segoe UI", 9, "bold"),
            padx=10,
            pady=6,
            cursor="hand2",
        )
        run_btn.pack(side="left", padx=(0, 5))

        self._stop_btn = tk.Button(
            mid,
            text="■ Стоп",
            command=self._trigger_stop,
            bg="#dc2626",
            fg="#ffffff",
            activebackground="#b91c1c",
            activeforeground="#ffffff",
            bd=0,
            font=("Segoe UI", 9, "bold"),
            padx=10,
            pady=6,
            cursor="hand2",
        )
        self._stop_btn.pack(side="left")

        # Row 3: 4 one-click Skydive quick-action chips
        chips = tk.Frame(outer, bg="#0b1120")
        chips.pack(fill="x", padx=8, pady=(2, 6))
        for wf in QUICK_WORKFLOWS:
            btn = tk.Button(
                chips,
                text=wf["label"],
                command=lambda w=wf: self._run_command_async(
                    w["command"],
                    force_mode=None if w["mode"] == "auto" else w["mode"],
                ),
                bg="#162033",
                fg="#cbd5e1",
                activebackground="#1e293b",
                activeforeground="#38bdf8",
                bd=0,
                font=("Segoe UI", 8),
                padx=8,
                pady=3,
                cursor="hand2",
            )
            btn.pack(side="left", padx=(0, 5))

    def _on_drag_start(self, event: Any) -> None:
        self._drag_origin = (event.x, event.y)

    def _on_drag_move(self, event: Any) -> None:
        if self._root is None:
            return
        nx = self._root.winfo_x() + (event.x - self._drag_origin[0])
        ny = self._root.winfo_y() + (event.y - self._drag_origin[1])
        self._root.geometry(f"+{nx}+{ny}")

    def _cycle_mode(self) -> None:
        order = ("auto", "guide", "ask_screen")
        labels = {
            "auto": "Режим: Авто",
            "guide": "🎯 Только показать",
            "ask_screen": "🔍 Объясни экран",
        }
        idx = (order.index(self._selected_mode) + 1) % len(order)
        self._selected_mode = order[idx]
        if self._mode_btn is not None:
            self._mode_btn.configure(text=labels[self._selected_mode])

    def _toggle_backend(self) -> None:
        if self.config.backend == "cua":
            self.config = dataclasses.replace(self.config, backend="win32")
            if self._backend_btn is not None:
                self._backend_btn.configure(text="⚡ Win32", fg="#cbd5e1")
            self._show_toast("Переключено на передний план (Win32 SendInput + подсветка кликов).", "#38bdf8")
            return
        cua_bin = find_cua_driver_binary(self.config.cua_driver_path)
        self.config = dataclasses.replace(self.config, backend="cua")
        if self._backend_btn is not None:
            self._backend_btn.configure(text="🖥 Фон (CUA)", fg="#a78bfa")
        if cua_bin:
            self._show_toast(
                "Включён фоновый режим Cua Driver — агент работает без захвата вашей мыши (с автооткатом на Win32).",
                "#a78bfa",
            )
        else:
            self._show_toast(
                "Cua Driver не найден в PATH — для фонового режима без захвата мыши установите uniteonline/cua-driver-ru (пока будет автооткат на Win32).",
                "#fbbf24",
            )

    def _trigger_text(self) -> None:
        if self._entry is None:
            return
        cmd = self._entry.get().strip()
        if not cmd:
            return
        self._entry.delete(0, "end")
        force = None if self._selected_mode == "auto" else self._selected_mode
        self._run_command_async(cmd, force_mode=force)

    def _trigger_voice(self) -> None:
        if self._busy:
            return
        self._busy = True
        self.abort_event.clear()
        self._set_status("🎙 Слушаю... (автостоп при тишине)", "#38bdf8")
        if self._voice_btn is not None:
            self._voice_btn.configure(text="🎙 Запись...", bg="#ea580c")

        def _worker() -> None:
            try:
                wav_bytes = record_microphone_vad_wav(
                    max_seconds=self.config.vad_max_seconds,
                    silence_seconds=self.config.vad_silence_seconds,
                    speech_threshold=self.config.vad_speech_threshold,
                    abort_check=self.abort_event.is_set,
                )
                if self.abort_event.is_set():
                    self._ui_queue.put(("toast", ("Запись отменена.", "#94a3b8")))
                    return
                self._ui_queue.put(("status", ("Распознаю речь...", "#fbbf24")))
                stt = WhisperSTTClient(
                    transcriptions_url=self.config.stt_transcriptions_url(),
                    api_key=self.config.stt_api_key,
                    model=self.config.stt_model,
                    language=self.config.stt_language,
                    backend=self.config.stt_backend,
                    timeout=self.config.timeout_seconds,
                )
                transcript = stt.transcribe_bytes(wav_bytes, filename="hud_vad.wav")
                if not transcript:
                    self._ui_queue.put(("toast", ("Речь не распознана — попробуйте сказать чуть громче.", "#f59e0b")))
                    return
                self._ui_queue.put(("toast", (f"🎙 «{transcript}»", "#38bdf8")))
                force = None if self._selected_mode == "auto" else self._selected_mode
                self._execute_command_sync(transcript, force_mode=force)
            except Exception as exc:
                self._ui_queue.put(("toast", (f"Ошибка голоса: {exc}", "#f87171")))
            finally:
                self._ui_queue.put(("idle", None))

        threading.Thread(target=_worker, daemon=True).start()

    def _trigger_stop(self) -> None:
        self.abort_event.set()
        if self._annotator is not None:
            self._annotator.clear()
        self._set_status("⛔ Остановлено пользователем", "#f87171")
        self._show_toast("Выполнение остановлено (Стоп / Esc).", "#f87171")

    def _run_command_async(self, command: str, *, force_mode: str | None = None) -> None:
        if self._busy:
            self._show_toast("Агент уже выполняет команду — нажмите «Стоп», чтобы прервать.", "#f59e0b")
            return
        self._busy = True
        self.abort_event.clear()
        self._set_status("⚙ Выполняю команду...", "#38bdf8")

        def _worker() -> None:
            try:
                self._execute_command_sync(command, force_mode=force_mode)
            except Exception as exc:
                self._ui_queue.put(("toast", (f"Ошибка: {exc}", "#f87171")))
            finally:
                self._ui_queue.put(("idle", None))

        threading.Thread(target=_worker, daemon=True).start()

    def _execute_command_sync(self, command: str, *, force_mode: str | None = None) -> None:
        # Offline preview without API key
        if not self.config.openai_api_key and self.config.preset != "ollama":
            local_plan = try_local_fast_plan(command)
            if local_plan is not None:
                executor = FastToolExecutor(dry_run=self.config.dry_run, privacy_guard=self.guard)
                res = executor.execute(local_plan["tool"], local_plan["args"])
                self._ui_queue.put(("toast", (f"[без ключа / Stage 1] {res.message_ru}", "#4ade80" if res.ok else "#f87171")))
                return
            self._ui_queue.put(
                (
                    "toast",
                    (
                        "Для экранного Vision, Guide и «Объясни экран» добавьте бесплатный API-ключ Modelseed (кнопка ⚙ Ключ) или переключитесь на Ollama.",
                        "#f59e0b",
                    ),
                )
            )
            self._ui_queue.put(("open_onboarding", None))
            return

        router = LLMRouter(self.config, privacy_guard=self.guard, memory=self.memory)

        def _on_step(evt: dict[str, Any]) -> None:
            if self._annotator is not None:
                self._annotator.handle_router_event(evt)
            etype = str(evt.get("type", ""))
            if etype == "action":
                act = evt.get("action") or {}
                reason = str(act.get("reason") or act.get("action") or "")
                step_no = evt.get("step", 1)
                self._ui_queue.put(("status", (f"Шаг {step_no}: {reason[:46]}", "#38bdf8")))
            elif etype == "guide":
                self._ui_queue.put(("status", (f"🎯 Показано: {str(evt.get('label_ru', ''))[:40]}", "#fbbf24")))
            elif etype == "blocked_privacy":
                self._ui_queue.put(("toast", (str(evt.get("reason") or "Заблокировано PrivacyGuard"), "#f87171")))
            elif etype == "paused_user_takeover":
                self._ui_queue.put(("toast", (str(evt.get("message") or "Управление передано пользователю."), "#fbbf24")))

        def _confirm(action: dict[str, Any], reason: str) -> bool:
            detail = json.dumps(action, ensure_ascii=False)
            res = show_native_confirm_dialog(
                "ru-open-skydive — Подтверждение безопасности",
                f"{reason}\n\nДетали действия:\n{detail}\n\nРазрешить выполнение?",
            )
            return bool(res)

        outcome = router.handle_command(
            command,
            confirm_callback=None if self.config.dry_run else _confirm,
            abort_check=self.abort_event.is_set,
            on_step_event=_on_step,
            force_mode=force_mode,
        )
        color = "#4ade80" if outcome["ok"] else "#f87171"
        self._ui_queue.put(("toast", (str(outcome["reply_ru"]), color)))
        if self.speak and outcome.get("reply_ru"):
            try:
                speak_russian(
                    str(outcome["reply_ru"]),
                    backend=self.config.tts_backend,
                    voice=self.config.tts_voice,
                    dry_run=self.config.dry_run,
                )
            except Exception:
                pass

    def _set_status(self, text: str, color: str = "#94a3b8") -> None:
        if self._status_lbl is not None:
            self._status_lbl.configure(text=text[:60], fg=color)

    def _show_toast(self, message: str, border_color: str = "#38bdf8") -> None:
        if self._root is None:
            return
        try:
            import tkinter as tk
        except Exception:
            return

        if self._toast_win is None or not self._toast_win.winfo_exists():
            win = tk.Toplevel(self._root)
            win.overrideredirect(True)
            win.attributes("-topmost", True)
            win.configure(bg="#0f172a")
            frame = tk.Frame(win, bg="#0f172a", highlightbackground=border_color, highlightthickness=1)
            frame.pack(fill="both", expand=True)
            lbl = tk.Label(
                frame,
                text="",
                fg="#f1f5f9",
                bg="#0f172a",
                justify="left",
                wraplength=620,
                font=("Segoe UI", 9),
                padx=12,
                pady=8,
            )
            lbl.pack(side="left", fill="both", expand=True)
            dismiss = tk.Button(
                frame,
                text="✕",
                command=win.withdraw,
                bg="#0f172a",
                fg="#94a3b8",
                bd=0,
                padx=6,
                cursor="hand2",
            )
            dismiss.pack(side="right", anchor="ne", pady=4)
            self._toast_win = win
            self._toast_label = lbl
        else:
            for child in self._toast_win.winfo_children():
                try:
                    child.configure(highlightbackground=border_color)
                except Exception:
                    pass

        self._toast_label.configure(text=message)
        self._toast_win.deiconify()
        self._toast_win.update_idletasks()
        tw = max(360, min(680, self._toast_win.winfo_reqwidth()))
        th = max(44, min(260, self._toast_win.winfo_reqheight()))
        hx = self._root.winfo_x()
        hy = self._root.winfo_y()
        hw = self._root.winfo_width()
        tx = max(12, hx + (hw - tw) // 2)
        ty = max(20, hy - th - 10)
        self._toast_win.geometry(f"{tw}x{th}+{tx}+{ty}")
        self._toast_win.lift()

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
        win.title("Настройка ru-open-skydive")
        win.attributes("-topmost", True)
        win.configure(bg="#0f172a")
        win.resizable(False, False)
        self._onboarding_win = win

        hx = self._root.winfo_x()
        hy = max(24, self._root.winfo_y() - 405)
        win.geometry(f"540x390+{hx + 50}+{hy}")

        try:
            style = ttk.Style(win)
            if "clam" in style.theme_names():
                style.theme_use("clam")
            style.configure(
                "Skydive.TCombobox",
                fieldbackground="#1e293b",
                background="#334155",
                foreground="#f8fafc",
                arrowcolor="#38bdf8",
                bordercolor="#334155",
                lightcolor="#334155",
                darkcolor="#1e293b",
            )
            style.map(
                "Skydive.TCombobox",
                fieldbackground=[("readonly", "#1e293b")],
                foreground=[("readonly", "#f8fafc")],
                selectbackground=[("readonly", "#1e293b")],
                selectforeground=[("readonly", "#f8fafc")],
            )
        except Exception:
            pass

        tk.Label(
            win,
            text="⚡ Настройка Modelseed и моделей · ru-open-skydive v0.4",
            fg="#38bdf8",
            bg="#0f172a",
            font=("Segoe UI", 11, "bold"),
        ).pack(anchor="w", padx=16, pady=(14, 4))

        tk.Label(
            win,
            text=(
                "Вставьте API-ключ Modelseed (200+ бесплатных кредитов без карты и VPN) — "
                "по умолчанию выбрана оптимальная связка deepseek-v4-1-flash + claude-sonnet-5-6, "
                "при желании модели можно сменить ниже."
            ),
            fg="#cbd5e1",
            bg="#0f172a",
            wraplength=508,
            justify="left",
            font=("Segoe UI", 9),
        ).pack(anchor="w", padx=16, pady=(0, 8))

        tk.Label(
            win,
            text="API-ключ Modelseed (sk-...):",
            fg="#94a3b8",
            bg="#0f172a",
            font=("Segoe UI", 8, "bold"),
        ).pack(anchor="w", padx=16, pady=(0, 3))

        key_var = tk.StringVar(value=self.config.openai_api_key if self.config.openai_api_key != "ollama" else "")
        key_entry = tk.Entry(
            win,
            textvariable=key_var,
            bg="#1e293b",
            fg="#f8fafc",
            insertbackground="#38bdf8",
            relief="flat",
            font=("Consolas", 10),
        )
        key_entry.pack(fill="x", padx=16, ipady=6, pady=(0, 10))

        cur_fast = sanitize_modelseed_model(self.config.fast_model, default=DEFAULT_FAST_MODEL)
        cur_vision = sanitize_modelseed_model(self.config.vision_model, default=DEFAULT_VISION_MODEL)
        fast_options = list(MODELSEED_FAST_MODELS)
        if cur_fast not in fast_options:
            fast_options.insert(0, cur_fast)
        vision_options = list(MODELSEED_VISION_MODELS)
        if cur_vision not in vision_options:
            vision_options.insert(0, cur_vision)

        models_frame = tk.Frame(win, bg="#0f172a")
        models_frame.pack(fill="x", padx=16, pady=(0, 6))
        models_frame.columnconfigure(0, weight=1)
        models_frame.columnconfigure(1, weight=1)

        tk.Label(
            models_frame,
            text="Быстрая модель (Fast · команды):",
            fg="#94a3b8",
            bg="#0f172a",
            font=("Segoe UI", 8, "bold"),
        ).grid(row=0, column=0, sticky="w", padx=(0, 8), pady=(0, 3))

        tk.Label(
            models_frame,
            text="Vision-модель (экран · клики):",
            fg="#94a3b8",
            bg="#0f172a",
            font=("Segoe UI", 8, "bold"),
        ).grid(row=0, column=1, sticky="w", padx=(8, 0), pady=(0, 3))

        fast_var = tk.StringVar(value=cur_fast)
        fast_combo = ttk.Combobox(
            models_frame,
            textvariable=fast_var,
            values=fast_options,
            state="readonly",
            style="Skydive.TCombobox",
            font=("Consolas", 9),
        )
        fast_combo.grid(row=1, column=0, sticky="ew", padx=(0, 8), ipady=3)

        vision_var = tk.StringVar(value=cur_vision)
        vision_combo = ttk.Combobox(
            models_frame,
            textvariable=vision_var,
            values=vision_options,
            state="readonly",
            style="Skydive.TCombobox",
            font=("Consolas", 9),
        )
        vision_combo.grid(row=1, column=1, sticky="ew", padx=(8, 0), ipady=3)

        def _format_protocol_hint(v_model: str) -> str:
            proto = infer_vision_protocol(v_model)
            endpoint_hint = "/v1/messages · Prompt Caching" if proto == "anthropic" else "/v1/chat/completions"
            return f"Протокол Vision подбирается автоматически: {proto} ({endpoint_hint})"

        proto_lbl = tk.Label(
            win,
            text=_format_protocol_hint(cur_vision),
            fg="#7dd3fc",
            bg="#0f172a",
            font=("Segoe UI", 8),
        )
        proto_lbl.pack(anchor="w", padx=16, pady=(2, 10))

        def _on_vision_change(_event: Any = None) -> None:
            proto_lbl.configure(text=_format_protocol_hint(vision_var.get()))

        vision_combo.bind("<<ComboboxSelected>>", _on_vision_change)

        btn_row = tk.Frame(win, bg="#0f172a")
        btn_row.pack(fill="x", padx=16, pady=(0, 8))

        def _save_modelseed() -> None:
            raw_key = key_var.get().strip()
            if not raw_key:
                self._show_toast("Вставьте ключ (начинается с sk-...) или нажмите «Получить бесплатный ключ».", "#f59e0b")
                return
            self.config = apply_modelseed_preset_env(
                raw_key,
                env_path=self.env_path,
                region="ru",
                fast_model=fast_var.get(),
                vision_model=vision_var.get(),
            )
            self._set_status(f"Modelseed OK · {self.config.fast_model}", "#4ade80")
            self._show_toast(
                f"Сохранено: {self.config.fast_model} + {self.config.vision_model} "
                f"({self.config.vision_protocol}) — все режимы активированы!",
                "#4ade80",
            )
            win.destroy()

        def _reset_defaults() -> None:
            fast_var.set(DEFAULT_FAST_MODEL)
            vision_var.set(DEFAULT_VISION_MODEL)
            _on_vision_change()

        def _use_ollama() -> None:
            save_env_values(
                {
                    "AGENT_PRESET": "ollama",
                    "OLLAMA_BASE_URL": "http://localhost:11434",
                    "FAST_MODEL": "qwen2.5:7b",
                    "VISION_PROTOCOL": "openai",
                },
                env_path=self.env_path,
            )
            load_dotenv(self.env_path, override=True)
            self.config = AgentConfig.from_env(preset="ollama")
            self._set_status("Ollama локально · qwen2.5:7b", "#4ade80")
            self._show_toast("Включён локальный режим Ollama (http://localhost:11434).", "#4ade80")
            win.destroy()

        tk.Button(
            btn_row,
            text="💾 Сохранить",
            command=_save_modelseed,
            bg="#10b981",
            fg="#052e16",
            bd=0,
            font=("Segoe UI", 9, "bold"),
            padx=12,
            pady=6,
            cursor="hand2",
        ).pack(side="left", padx=(0, 8))

        tk.Button(
            btn_row,
            text="🔑 Получить ключ (200+ кр.)",
            command=lambda: webbrowser.open(HUD_SIGNUP_URL),
            bg="#0284c7",
            fg="#ffffff",
            bd=0,
            font=("Segoe UI", 9, "bold"),
            padx=12,
            pady=6,
            cursor="hand2",
        ).pack(side="left", padx=(0, 8))

        tk.Button(
            btn_row,
            text="↺ По умолчанию",
            command=_reset_defaults,
            bg="#1e293b",
            fg="#cbd5e1",
            bd=0,
            font=("Segoe UI", 8),
            padx=8,
            pady=6,
            cursor="hand2",
        ).pack(side="right")

        bottom_row = tk.Frame(win, bg="#0f172a")
        bottom_row.pack(fill="x", padx=16, pady=(6, 0))

        tk.Button(
            bottom_row,
            text="🦙 Переключить на локальный Ollama",
            command=_use_ollama,
            bg="#1e293b",
            fg="#e2e8f0",
            bd=0,
            font=("Segoe UI", 9),
            padx=10,
            pady=5,
            cursor="hand2",
        ).pack(side="left")

        tk.Button(
            bottom_row,
            text="Закрыть",
            command=win.destroy,
            bg="#0f172a",
            fg="#94a3b8",
            bd=0,
            font=("Segoe UI", 9),
            padx=10,
            pady=5,
            cursor="hand2",
        ).pack(side="right")

    def _poll_ui_queue(self) -> None:
        if self._root is None:
            return
        while True:
            try:
                kind, payload = self._ui_queue.get_nowait()
            except queue.Empty:
                break
            if kind == "status":
                text, color = payload
                self._set_status(text, color)
            elif kind == "toast":
                text, color = payload
                self._show_toast(text, color)
            elif kind == "open_onboarding":
                self._open_onboarding_card()
            elif kind == "idle":
                self._busy = False
                if self._voice_btn is not None:
                    self._voice_btn.configure(text="🎙 Голос", bg="#0284c7")
                self._set_status(f"Готов · {self.config.fast_model}", "#94a3b8")
        try:
            self._root.after(60, self._poll_ui_queue)
        except Exception:
            pass

    def _poll_privacy_status(self) -> None:
        if self._root is None:
            return
        try:
            win_title = get_foreground_window_title()
            if win_title and HUD_WINDOW_TITLE.lower() not in win_title.lower():
                allowed, _reason = self.guard.can_capture(win_title)
                if self._privacy_lbl is not None:
                    if allowed:
                        self._privacy_lbl.configure(text="🛡 Экран разрешён", fg="#4ade80")
                    else:
                        short = win_title[:24]
                        self._privacy_lbl.configure(text=f"⛔ Банк/защита: {short}", fg="#f87171")
            self._root.after(700, self._poll_privacy_status)
        except Exception:
            pass

    def _start_global_hotkeys_best_effort(self) -> None:
        try:
            from pynput import keyboard
        except ImportError:
            return
        tokens = [f"<{p.strip().lower()}>" if len(p.strip()) > 1 else p.strip().lower() for p in self.config.hotkey.split("+") if p.strip()]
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
        self._stop_hotkeys()
        if self._root is not None:
            self._root.destroy()


def launch_skydive_hud(config: AgentConfig, *, speak: bool = False) -> int:
    """Launch the floating Skydive-style Windows HUD."""
    hud = SkydiveHUD(config, speak=speak)
    return hud.run()
