"""Two-stage tiered LLM router: DeepSeek fast planner + Skydive-speed Vision Computer-Use loop.

Architecture (v0.3.0):
  - Stage 1 (`plan_fast_or_vision`): OpenAI-compatible `POST /v1/chat/completions`
    (default `deepseek-v4-1-flash`) with `response_format={"type": "json_object"}` and
    rolling 6-turn `SessionMemory`. Routes commands into 4 modes:
      * `fast`: deterministic 0-screenshot tools (<0.4s)
      * `vision`: autonomous multi-step GUI loop with multi-action micro-batching
      * `guide`: Skydive "Show Me / Annotate Only" mode (highlights target without clicking)
      * `ask_screen`: single-shot screen reading / error diagnosis / page summary
  - Stage 2 (`run_vision_loop`): High-speed screen computer-use loop supporting:
      * Anthropic `/v1/messages` (Prompt Caching `cache_control: {"type": "ephemeral"}`)
      * OpenAI `/v1/chat/completions` (`image_url` data URI)
      * Compressed JPEG screen capture (<=1280px, ~75-85% smaller than raw PNG)
      * Frame hash stagnation detection (nudges model if screen did not change)
      * Win32 foreground UI control coordinate hints
      * Physical mouse takeover detection (`MouseTakeoverDetector`, >80px user movement -> pause)
      * Multi-action micro-batching (up to 4 atomic actions per API call)
      * Strict `PrivacyGuard.can_capture()` BEFORE every screenshot and
        `PrivacyGuard.needs_confirmation()` BEFORE every risky action.
"""

from __future__ import annotations

import base64
import hashlib
import io
import json
import math
import time
import urllib.error
import urllib.request
from dataclasses import dataclass, field
from typing import Any, Callable

from voice_pc_agent.config import AgentConfig
from voice_pc_agent.cua_backend import (
    CuaBackgroundBackend,
    CuaDriverMCPClient,
    find_cua_driver_binary,
)
from voice_pc_agent.cyrillic_input import (
    collect_foreground_ui_elements,
    focus_window_by_title,
    get_cursor_pos,
    mouse_click,
    mouse_drag,
    mouse_scroll,
    send_hotkey_combo,
    type_russian_text,
)
from voice_pc_agent.dpi import MonitorGeometry, get_primary_monitor, normalized_to_pixel
from voice_pc_agent.fast_tools import FastToolExecutor, ToolResult
from voice_pc_agent.privacy import PrivacyGuard, get_foreground_window_title

ANTHROPIC_API_VERSION = "2023-06-01"
MAX_BATCH_ACTIONS = 4

STAGE1_SYSTEM_PROMPT = """Ты быстрый маршрутизатор голосового ассистента для Windows/ПК (ru-open-skydive v0.3).
Отвечай СТРОГО одним валидным JSON-объектом без markdown-обёртки и лишнего текста.

1) Если команду можно выполнить детерминированно без анализа экрана, верни:
{
  "mode": "fast",
  "tool": "<один из: open_app | open_url | web_search | type_text | press_hotkey | media_control | window_control | clipboard_set | focus_window>",
  "args": { ... },
  "reply_ru": "<короткое подтверждение по-русски>"
}

Аргументы быстрых инструментов:
- open_app: {"app": "хром|телеграм|1с|эксель|ворд|вскод|блокнот|калькулятор|проводник|терминал|яндекс браузер|дискорд|настройки|диспетчер задач"}
- open_url: {"url": "https://..."}
- web_search: {"engine": "yandex|google|ozon|wildberries|youtube|github", "query": "..."}
- type_text: {"text": "...", "method": "sendinput"}
- press_hotkey: {"combo": "ctrl+c|ctrl+v|alt+tab|win+d|..."}
- media_control: {"command": "play_pause|next|prev|mute|volume_up|volume_down"}
- window_control: {"action": "minimize_all|switch|maximize|minimize|snap_left|snap_right|close"}
- clipboard_set: {"text": "..."}
- focus_window: {"title": "<подстрока заголовка открытого окна, например 1С или Excel>"}

2) Если пользователь просит ТОЛЬКО ПОКАЗАТЬ / ПОДСВЕТИТЬ элемент на экране без клика ("покажи где...", "подсвети кнопку..."), верни:
{
  "mode": "guide",
  "goal": "<какой элемент нужно найти и подсветить на экране>",
  "reply_ru": "<короткое сообщение по-русски>"
}

3) Если пользователь просит ПРОЧИТАТЬ, ОБЪЯСНИТЬ, ПЕРЕВЕСТИ или РЕЗЮМИРОВАТЬ то, что сейчас на экране ("объясни ошибку", "что написано на экране", "резюмируй таблицу"), верни:
{
  "mode": "ask_screen",
  "question": "<вопрос пользователя по текущему экрану>",
  "reply_ru": "<короткое сообщение по-русски>"
}

4) Если нужно кликнуть элементы GUI или выполнить многошаговый сценарий на экране, верни:
{
  "mode": "vision",
  "goal": "<чёткая цель для экранного агента>",
  "reply_ru": "<короткое сообщение по-русски>"
}
"""

VISION_SYSTEM_PROMPT = """Ты быстрый экранный Computer-Use агент для Windows (ru-open-skydive v0.3).
Тебе передаётся скриншот активного монитора, список найденных элементов интерфейса (если есть) и цель пользователя.
Координаты `x`, `y`, `x2`, `y2` задаются в нормализованной сетке 0..1000 (0,0 = левый верхний угол монитора, 1000,1000 = правый нижний угол).

Отвечай СТРОГО одним JSON-объектом. Ты можешь вернуть ЛИБО одиночное действие, ЛИБО быструю серию из 2–4 детерминированных действий в поле `"actions"` (например: клик в поле поиска -> ввод русского текста -> Enter):
{
  "actions": [
    {"action": "click", "x": 420, "y": 110, "reason": "Клик в строку поиска", "risky": false},
    {"action": "type_ru", "text": "SSD 2 ТБ", "reason": "Ввод запроса", "risky": false},
    {"action": "hotkey", "combo": "enter", "reason": "Запуск поиска", "risky": false}
  ],
  "reason": "<общий смысл шага по-русски>"
}

Поддерживаемые типы action:
- "click" (x, y)
- "double_click" (x, y)
- "right_click" (x, y)
- "drag" (x, y, x2, y2)
- "type_ru" (text)
- "hotkey" (combo — физические латинские имена, например "ctrl+c", "ctrl+v", "enter")
- "scroll" (delta — отрицательное вниз, положительное вверх)
- "focus_window" (title)
- "highlight" (x, y, reason — только визуально подсветить элемент на экране без клика)
- "wait" (seconds)
- "done" (reason — цель достигнута)

Правила безопасности:
1. Ставь "risky": true для любых финансовых переводов, оплаты, удаления файлов, отправки сообщений/писем и подтверждения необратимых форм.
2. Не объединяй рискованное действие с другими шагами — возвращай его отдельно.
3. Как только цель достигнута, немедленно верни {"action": "done", "reason": "<итог по-русски>", "risky": false}.
"""

GUIDE_SYSTEM_PROMPT = """Ты визуальный гид по экрану Windows (режим Guide — ТОЛЬКО подсветить, НЕ кликать).
Найди на скриншоте элемент, который ищет пользователь, и верни СТРОГО JSON-объект в нормализованной сетке 0..1000:
{
  "found": true,
  "x": 500,
  "y": 500,
  "width": 120,
  "height": 48,
  "label_ru": "<короткая подпись рядом с рамкой, до 40 символов>",
  "explanation_ru": "<понятное объяснение по-русски в 1–2 предложения>"
}
Если нужный элемент сейчас не виден на экране, верни {"found": false, "label_ru": "", "explanation_ru": "<что нужно открыть или прокрутить по-русски>"}.
"""

ASK_SCREEN_SYSTEM_PROMPT = """Ты русскоязычный ассистент анализа экрана Windows (ru-open-skydive).
Внимательно изучи скриншот и кратко, по делу ответь на вопрос пользователя по-русски (без воды, с конкретными шагами исправления если на экране ошибка).
Отвечай СТРОГО JSON-объектом:
{
  "answer_ru": "<чёткий и полезный ответ по-русски>"
}
"""


HttpPostFn = Callable[[str, dict[str, Any], dict[str, str], float], dict[str, Any]]
StepEventCallback = Callable[[dict[str, Any]], None]


def _default_http_post(
    url: str,
    payload: dict[str, Any],
    headers: dict[str, str],
    timeout: float,
) -> dict[str, Any]:
    """Stdlib `urllib.request` JSON POST helper."""
    body = json.dumps(payload, ensure_ascii=False).encode("utf-8")
    req = urllib.request.Request(url=url, data=body, headers=headers, method="POST")
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            raw = resp.read().decode("utf-8", errors="replace")
            return json.loads(raw)
    except urllib.error.HTTPError as exc:
        err_body = exc.read().decode("utf-8", errors="replace") if exc.fp else ""
        raise RuntimeError(f"HTTP {exc.code} от {url}: {err_body[:400]}") from exc
    except urllib.error.URLError as exc:
        raise RuntimeError(f"Сетевая ошибка при обращении к {url}: {exc.reason}") from exc


def extract_json_object(raw_text: str) -> dict[str, Any]:
    """Extract and parse a JSON object from raw model output (tolerates ```json fences)."""
    cleaned = (raw_text or "").strip()
    if cleaned.startswith("```"):
        lines = cleaned.splitlines()
        if len(lines) >= 2 and lines[0].startswith("```"):
            lines = lines[1:]
        if lines and lines[-1].strip().startswith("```"):
            lines = lines[:-1]
        cleaned = "\n".join(lines).strip()

    try:
        parsed = json.loads(cleaned)
        if isinstance(parsed, dict):
            return parsed
    except json.JSONDecodeError:
        pass

    start = cleaned.find("{")
    end = cleaned.rfind("}")
    if start != -1 and end > start:
        parsed = json.loads(cleaned[start : end + 1])
        if isinstance(parsed, dict):
            return parsed

    raise ValueError(f"Модель вернула некорректный JSON: {raw_text[:200]!r}")


def detect_image_media_type(image_b64: str) -> str:
    """Detect PNG vs JPEG media type from base64 image header (defaults to `image/png`)."""
    prefix = (image_b64 or "").lstrip()[:12]
    if prefix.startswith("/9j/"):
        return "image/jpeg"
    if prefix.startswith("UklGR"):
        return "image/webp"
    return "image/png"


def compute_frame_digest(image_b64: str) -> str:
    """Fast deterministic hash of a base64 screen capture for stagnation detection."""
    return hashlib.sha256((image_b64 or "").encode("ascii", errors="ignore")).hexdigest()[:16]


def capture_screen_png_base64(monitor_index: int = 1) -> tuple[str, MonitorGeometry]:
    """Capture the active screen as base64-encoded PNG using lazy-imported `mss`."""
    try:
        import mss
        import mss.tools
    except ImportError as exc:
        raise RuntimeError(
            "Для захвата экрана в режиме Vision установите `mss`: "
            "pip install mss Pillow (или pip install -e '.[desktop]')."
        ) from exc

    primary_info = get_primary_monitor()
    with mss.mss() as sct:
        monitors = sct.monitors
        idx = monitor_index if 0 < monitor_index < len(monitors) else 1
        mon = monitors[idx]
        shot = sct.grab(mon)
        png_bytes = mss.tools.to_png(shot.rgb, shot.size)
        geometry = MonitorGeometry(
            left=int(mon["left"]),
            top=int(mon["top"]),
            width=int(mon["width"]),
            height=int(mon["height"]),
            scale_factor=primary_info.scale_factor,
        )
    return base64.b64encode(png_bytes).decode("ascii"), geometry


def capture_screen_optimized_base64(
    monitor_index: int = 1,
    *,
    max_dim: int = 1280,
    jpeg_quality: int = 78,
) -> tuple[str, MonitorGeometry]:
    """Capture the screen and compress to <=`max_dim` JPEG when Pillow is installed (75-85% smaller).

    Falls back cleanly to `capture_screen_png_base64()` if Pillow is unavailable.
    Normalized `0..1000` coordinates remain invariant because aspect ratio is preserved.
    """
    try:
        import mss
        from PIL import Image
    except ImportError:
        return capture_screen_png_base64(monitor_index=monitor_index)

    primary_info = get_primary_monitor()
    with mss.mss() as sct:
        monitors = sct.monitors
        idx = monitor_index if 0 < monitor_index < len(monitors) else 1
        mon = monitors[idx]
        shot = sct.grab(mon)
        img = Image.frombytes("RGB", shot.size, shot.rgb)
        if max_dim > 0 and max(img.width, img.height) > max_dim:
            img.thumbnail((max_dim, max_dim), Image.Resampling.LANCZOS)
        buf = io.BytesIO()
        img.save(buf, format="JPEG", quality=max(40, min(95, int(jpeg_quality))), optimize=True)
        geometry = MonitorGeometry(
            left=int(mon["left"]),
            top=int(mon["top"]),
            width=int(mon["width"]),
            height=int(mon["height"]),
            scale_factor=primary_info.scale_factor,
        )
    return base64.b64encode(buf.getvalue()).decode("ascii"), geometry


@dataclass
class MemoryTurn:
    """One conversational command/outcome turn stored in `SessionMemory`."""

    command: str
    mode: str
    reply_ru: str
    active_window: str = ""
    ok: bool = True


class SessionMemory:
    """Rolling multi-turn context buffer enabling follow-up commands and mid-task corrections."""

    def __init__(self, max_turns: int = 6) -> None:
        self.max_turns = max(0, int(max_turns))
        self._turns: list[MemoryTurn] = []

    def add(
        self,
        command: str,
        mode: str,
        reply_ru: str,
        *,
        active_window: str = "",
        ok: bool = True,
    ) -> None:
        if self.max_turns <= 0:
            return
        self._turns.append(
            MemoryTurn(
                command=(command or "").strip()[:240],
                mode=(mode or "").strip(),
                reply_ru=(reply_ru or "").strip()[:240],
                active_window=(active_window or "").strip()[:120],
                ok=bool(ok),
            )
        )
        if len(self._turns) > self.max_turns:
            self._turns = self._turns[-self.max_turns :]

    @property
    def turns(self) -> tuple[MemoryTurn, ...]:
        return tuple(self._turns)

    def clear(self) -> None:
        self._turns.clear()

    def format_prompt_block(self) -> str:
        if not self._turns:
            return ""
        lines = []
        for idx, turn in enumerate(self._turns, start=1):
            win = f" [окно: {turn.active_window}]" if turn.active_window else ""
            status = "OK" if turn.ok else "ERR"
            lines.append(f"{idx}. Пользователь: «{turn.command}»{win} -> ({turn.mode}/{status}) {turn.reply_ru}")
        return "Недавний контекст сессии:\n" + "\n".join(lines)


class MouseTakeoverDetector:
    """Detects physical user mouse takeover during autonomous Vision execution (Skydive-style safety)."""

    def __init__(
        self,
        threshold_px: int = 80,
        cursor_pos_fn: Callable[[], tuple[int, int] | None] | None = None,
    ) -> None:
        self.threshold_px = max(0, int(threshold_px))
        self._cursor_pos_fn = cursor_pos_fn or get_cursor_pos
        self._expected_pos: tuple[int, int] | None = None

    def arm_current(self) -> None:
        """Record current cursor position as the baseline before starting actions."""
        if self.threshold_px <= 0:
            return
        self._expected_pos = self._cursor_pos_fn()

    def record_ai_cursor(self, x: int, y: int) -> None:
        """Update expected cursor coordinates after an AI-initiated click or drag."""
        self._expected_pos = (int(x), int(y))

    def check_user_moved(self) -> tuple[bool, float]:
        """Return `(True, distance_px)` if physical cursor drifted beyond `threshold_px`."""
        if self.threshold_px <= 0 or self._expected_pos is None:
            return False, 0.0
        cur = self._cursor_pos_fn()
        if cur is None:
            return False, 0.0
        dx = float(cur[0] - self._expected_pos[0])
        dy = float(cur[1] - self._expected_pos[1])
        dist = math.hypot(dx, dy)
        return dist >= float(self.threshold_px), round(dist, 1)


def normalize_vision_actions(raw_response: dict[str, Any], *, enable_batching: bool = True) -> list[dict[str, Any]]:
    """Normalize either a single-action JSON dict or a batched `{"actions": [...]}` response."""
    if not isinstance(raw_response, dict):
        return []
    raw_batch = raw_response.get("actions")
    if isinstance(raw_batch, list) and raw_batch:
        limit = MAX_BATCH_ACTIONS if enable_batching else 1
        top_reason = str(raw_response.get("reason") or "").strip()
        normalized: list[dict[str, Any]] = []
        for item in raw_batch[:limit]:
            if not isinstance(item, dict):
                continue
            act = dict(item)
            act["action"] = str(act.get("action", "")).strip().lower()
            if not act.get("reason") and top_reason:
                act["reason"] = top_reason
            if act["action"]:
                normalized.append(act)
        if normalized:
            return normalized
    single = dict(raw_response)
    single["action"] = str(single.get("action", "")).strip().lower()
    return [single] if single["action"] else []


@dataclass
class VisionStepRecord:
    """Audit record for one action executed inside the Stage 2 vision loop."""

    step: int
    active_window: str
    action: dict[str, Any]
    execution: dict[str, Any] = field(default_factory=dict)


@dataclass
class VisionRunResult:
    """Structured outcome of `LLMRouter.run_vision_loop()`."""

    ok: bool
    status: str  # done | blocked_privacy | blocked_confirmation | aborted_by_user | paused_user_takeover | max_steps_reached | error
    reply_ru: str
    steps: list[VisionStepRecord] = field(default_factory=list)


class LLMRouter:
    """Tiered DeepSeek Stage 1 + Skydive-speed Vision Stage 2 router with memory & guide/ask modes."""

    def __init__(
        self,
        config: AgentConfig,
        *,
        privacy_guard: PrivacyGuard | None = None,
        fast_executor: FastToolExecutor | None = None,
        http_post: HttpPostFn | None = None,
        memory: SessionMemory | None = None,
    ) -> None:
        self.config = config
        self.privacy_guard = privacy_guard or PrivacyGuard(
            extra_blocked_windows=config.extra_blocked_windows,
            extra_risky_keywords=config.extra_risky_keywords,
        )
        self.fast_executor = fast_executor or FastToolExecutor(
            dry_run=config.dry_run,
            privacy_guard=self.privacy_guard,
        )
        self._http_post = http_post or _default_http_post
        self.memory = memory if memory is not None else SessionMemory(max_turns=config.session_memory_turns)

    def _default_capture(self) -> tuple[str, MonitorGeometry]:
        return capture_screen_optimized_base64(
            max_dim=self.config.vision_max_image_dim,
            jpeg_quality=self.config.vision_jpeg_quality,
        )

    def plan_fast_or_vision(self, user_command: str, active_window: str = "") -> dict[str, Any]:
        """Stage 1: Route a Russian command via `POST /v1/chat/completions` (`deepseek-v4-1-flash`)."""
        url = self.config.chat_completions_url()
        headers = {
            "Content-Type": "application/json",
        }
        if self.config.openai_api_key:
            headers["Authorization"] = f"Bearer {self.config.openai_api_key}"

        parts = [f"Команда пользователя: {user_command}"]
        if active_window:
            parts.append(f"Активное окно: {active_window}")
        mem_block = self.memory.format_prompt_block()
        if mem_block:
            parts.append(mem_block)

        payload = {
            "model": self.config.fast_model,
            "temperature": 0.0,
            "response_format": {"type": "json_object"},
            "messages": [
                {"role": "system", "content": STAGE1_SYSTEM_PROMPT},
                {"role": "user", "content": "\n\n".join(parts)},
            ],
        }

        response = self._http_post(url, payload, headers, self.config.timeout_seconds)
        content = self._extract_openai_text(response)
        plan = extract_json_object(content)

        mode = str(plan.get("mode", "")).strip().lower()
        if mode == "fast":
            return {
                "mode": "fast",
                "tool": str(plan.get("tool", "")).strip().lower(),
                "args": plan.get("args") if isinstance(plan.get("args"), dict) else {},
                "reply_ru": str(plan.get("reply_ru") or "Выполняю команду."),
            }
        if mode == "guide":
            return {
                "mode": "guide",
                "goal": str(plan.get("goal") or user_command).strip(),
                "reply_ru": str(plan.get("reply_ru") or "Ищу нужный элемент на экране."),
            }
        if mode == "ask_screen":
            return {
                "mode": "ask_screen",
                "question": str(plan.get("question") or user_command).strip(),
                "reply_ru": str(plan.get("reply_ru") or "Анализирую текущий экран."),
            }
        if mode == "vision":
            return {
                "mode": "vision",
                "goal": str(plan.get("goal") or user_command).strip(),
                "reply_ru": str(plan.get("reply_ru") or "Переключаюсь на визуальный режим."),
            }
        raise ValueError(f"Stage 1 вернул неизвестный mode={mode!r}: {plan}")

    def ask_about_screen(
        self,
        question: str,
        *,
        capture_fn: Callable[[], tuple[str, MonitorGeometry]] | None = None,
        active_window_fn: Callable[[], str] | None = None,
        on_step_event: StepEventCallback | None = None,
    ) -> dict[str, Any]:
        """Single-shot read-only screen QA / error diagnosis (gated by PrivacyGuard)."""
        get_window = active_window_fn or get_foreground_window_title
        do_capture = capture_fn or self._default_capture

        active_window = get_window()
        allowed, privacy_reason = self.privacy_guard.can_capture(active_window)
        if not allowed:
            if on_step_event:
                on_step_event({"type": "blocked_privacy", "window": active_window, "reason": privacy_reason})
            return {
                "ok": False,
                "mode": "ask_screen",
                "status": "blocked_privacy",
                "active_window": active_window,
                "reply_ru": privacy_reason,
            }

        image_b64, _monitor = do_capture()
        prompt = (
            f"Вопрос пользователя: {question or 'Объясни, что сейчас на экране и есть ли ошибки.'}\n"
            f"Активное окно: {active_window or 'неизвестно'}\n"
            "Ответь по-русски строго JSON-объектом {\"answer_ru\": \"...\"}."
        )
        data = self._send_vision_request(
            system_prompt=ASK_SCREEN_SYSTEM_PROMPT,
            user_text=prompt,
            image_b64=image_b64,
            max_tokens=700,
        )
        answer = str(data.get("answer_ru") or data.get("answer") or data.get("reason") or "Экран проанализирован.").strip()
        if on_step_event:
            on_step_event({"type": "ask_screen_done", "answer_ru": answer, "window": active_window})
        return {
            "ok": True,
            "mode": "ask_screen",
            "status": "done",
            "active_window": active_window,
            "reply_ru": answer,
        }

    def guide_on_screen(
        self,
        goal: str,
        *,
        capture_fn: Callable[[], tuple[str, MonitorGeometry]] | None = None,
        active_window_fn: Callable[[], str] | None = None,
        on_step_event: StepEventCallback | None = None,
        ui_elements_fn: Callable[[MonitorGeometry], list[dict[str, Any]]] | None = None,
    ) -> dict[str, Any]:
        """Skydive Guide Mode: locate and visually highlight an on-screen target WITHOUT clicking."""
        get_window = active_window_fn or get_foreground_window_title
        do_capture = capture_fn or self._default_capture

        active_window = get_window()
        allowed, privacy_reason = self.privacy_guard.can_capture(active_window)
        if not allowed:
            if on_step_event:
                on_step_event({"type": "blocked_privacy", "window": active_window, "reason": privacy_reason})
            return {
                "ok": False,
                "mode": "guide",
                "status": "blocked_privacy",
                "active_window": active_window,
                "reply_ru": privacy_reason,
            }

        image_b64, monitor = do_capture()
        ui_block = self._format_ui_hints(monitor, ui_elements_fn)
        prompt = (
            f"Что нужно показать пользователю на экране (НЕ кликая): {goal}\n"
            f"Активное окно: {active_window or 'неизвестно'}\n"
            f"{ui_block}"
            "Верни строго JSON с координатами 0..1000 и пояснением."
        )
        data = self._send_vision_request(
            system_prompt=GUIDE_SYSTEM_PROMPT,
            user_text=prompt,
            image_b64=image_b64,
            max_tokens=400,
        )
        found = bool(data.get("found", False))
        explanation = str(data.get("explanation_ru") or data.get("reason") or "").strip()
        label_ru = str(data.get("label_ru") or goal[:36]).strip()

        if not found:
            reply = explanation or "Нужный элемент сейчас не виден на экране."
            return {
                "ok": False,
                "mode": "guide",
                "status": "not_found",
                "found": False,
                "active_window": active_window,
                "reply_ru": reply,
            }

        px, py = normalized_to_pixel(float(data.get("x", 500)), float(data.get("y", 500)), monitor)
        _, _, phys_w, phys_h = monitor.physical_bounds
        box_w = max(48, round((float(data.get("width", 120)) / 1000.0) * phys_w))
        box_h = max(32, round((float(data.get("height", 48)) / 1000.0) * phys_h))

        target = {
            "pixel_x": px,
            "pixel_y": py,
            "box_width": box_w,
            "box_height": box_h,
            "label_ru": label_ru,
            "explanation_ru": explanation,
        }
        if on_step_event:
            on_step_event({"type": "guide", **target})
        return {
            "ok": True,
            "mode": "guide",
            "status": "guided",
            "found": True,
            "active_window": active_window,
            "target": target,
            "reply_ru": explanation or f"Подсветил элемент «{label_ru}» на экране.",
        }

    def run_vision_loop(
        self,
        goal: str,
        *,
        capture_fn: Callable[[], tuple[str, MonitorGeometry]] | None = None,
        active_window_fn: Callable[[], str] | None = None,
        action_executor: Callable[[dict[str, Any], MonitorGeometry], dict[str, Any]] | None = None,
        confirm_callback: Callable[[dict[str, Any], str], bool] | None = None,
        abort_check: Callable[[], bool] | None = None,
        max_steps: int | None = None,
        cursor_pos_fn: Callable[[], tuple[int, int] | None] | None = None,
        on_step_event: StepEventCallback | None = None,
        ui_elements_fn: Callable[[MonitorGeometry], list[dict[str, Any]]] | None = None,
    ) -> VisionRunResult:
        """Stage 2: Iterative Skydive-style computer-use loop with batching, takeover & privacy guards."""
        steps_limit = max_steps if max_steps is not None else self.config.max_vision_steps
        get_window = active_window_fn or get_foreground_window_title
        do_capture = capture_fn or self._default_capture
        execute_step = action_executor or self._default_vision_action_executor

        takeover = MouseTakeoverDetector(
            threshold_px=0 if self.config.dry_run and cursor_pos_fn is None else self.config.mouse_takeover_px,
            cursor_pos_fn=cursor_pos_fn,
        )
        takeover.arm_current()

        history: list[VisionStepRecord] = []
        last_frame_hash: str | None = None
        stagnation_count = 0

        for step_num in range(1, steps_limit + 1):
            if abort_check is not None and abort_check():
                return VisionRunResult(
                    ok=False,
                    status="aborted_by_user",
                    reply_ru="Выполнение прервано пользователем (Esc).",
                    steps=history,
                )

            if step_num > 1:
                moved, dist_px = takeover.check_user_moved()
                if moved:
                    msg = (
                        f"Обнаружено ручное движение мыши ({int(dist_px)} px) — "
                        "агент приостановлен, управление возвращено вам."
                    )
                    if on_step_event:
                        on_step_event({"type": "paused_user_takeover", "distance_px": dist_px, "message": msg})
                    return VisionRunResult(
                        ok=False,
                        status="paused_user_takeover",
                        reply_ru=msg,
                        steps=history,
                    )

            # CRITICAL: Check active window privacy BEFORE taking any screenshot!
            active_window = get_window()
            allowed, privacy_reason = self.privacy_guard.can_capture(active_window)
            if not allowed:
                if on_step_event:
                    on_step_event({"type": "blocked_privacy", "window": active_window, "reason": privacy_reason})
                return VisionRunResult(
                    ok=False,
                    status="blocked_privacy",
                    reply_ru=privacy_reason,
                    steps=history,
                )

            image_b64, monitor = do_capture()
            frame_hash = compute_frame_digest(image_b64)
            screen_unchanged = last_frame_hash is not None and frame_hash == last_frame_hash
            stagnation_count = (stagnation_count + 1) if screen_unchanged else 0
            last_frame_hash = frame_hash

            ui_block = self._format_ui_hints(monitor, ui_elements_fn)
            raw_decision = self._call_vision_step(
                goal=goal,
                image_b64=image_b64,
                active_window=active_window,
                step_num=step_num,
                max_steps=steps_limit,
                history=history,
                stagnation_count=stagnation_count,
                ui_hints_block=ui_block,
            )

            actions = normalize_vision_actions(
                raw_decision,
                enable_batching=self.config.vision_enable_batching,
            )
            if not actions:
                return VisionRunResult(
                    ok=False,
                    status="error",
                    reply_ru="Vision-модель не вернула ни одного действия.",
                    steps=history,
                )

            for sub_idx, action in enumerate(actions):
                if abort_check is not None and abort_check():
                    return VisionRunResult(
                        ok=False,
                        status="aborted_by_user",
                        reply_ru="Выполнение прервано пользователем (Esc).",
                        steps=history,
                    )

                if sub_idx > 0:
                    moved, dist_px = takeover.check_user_moved()
                    if moved:
                        msg = (
                            f"Обнаружено ручное движение мыши ({int(dist_px)} px) — "
                            "серия шагов остановлена, управление у вас."
                        )
                        if on_step_event:
                            on_step_event({"type": "paused_user_takeover", "distance_px": dist_px, "message": msg})
                        return VisionRunResult(
                            ok=False,
                            status="paused_user_takeover",
                            reply_ru=msg,
                            steps=history,
                        )

                action_type = str(action.get("action", "")).strip().lower()
                action["action"] = action_type

                if action_type == "done":
                    reason = str(action.get("reason") or "Задача выполнена.")
                    history.append(VisionStepRecord(step=step_num, active_window=active_window, action=action))
                    if on_step_event:
                        on_step_event({"type": "done", "step": step_num, "reason": reason})
                    return VisionRunResult(
                        ok=True,
                        status="done",
                        reply_ru=reason,
                        steps=history,
                    )

                if action_type in {"click", "double_click", "right_click", "highlight"}:
                    nx = float(action.get("x", 0.0))
                    ny = float(action.get("y", 0.0))
                    px, py = normalized_to_pixel(nx, ny, monitor)
                    action["pixel_x"] = px
                    action["pixel_y"] = py
                elif action_type == "drag":
                    px1, py1 = normalized_to_pixel(float(action.get("x", 0.0)), float(action.get("y", 0.0)), monitor)
                    px2, py2 = normalized_to_pixel(float(action.get("x2", 0.0)), float(action.get("y2", 0.0)), monitor)
                    action["pixel_x"] = px1
                    action["pixel_y"] = py1
                    action["pixel_x2"] = px2
                    action["pixel_y2"] = py2

                needs_confirm, confirm_reason = self.privacy_guard.needs_confirmation(action)
                if needs_confirm:
                    approved = False
                    if confirm_callback is not None:
                        approved = bool(confirm_callback(action, confirm_reason))
                    if not approved:
                        history.append(
                            VisionStepRecord(
                                step=step_num,
                                active_window=active_window,
                                action=action,
                                execution={"ok": False, "blocked": True, "reason": confirm_reason},
                            )
                        )
                        if on_step_event:
                            on_step_event({"type": "blocked_confirmation", "reason": confirm_reason, "action": action})
                        return VisionRunResult(
                            ok=False,
                            status="blocked_confirmation",
                            reply_ru=confirm_reason,
                            steps=history,
                        )

                if on_step_event:
                    on_step_event(
                        {
                            "type": "action",
                            "step": step_num,
                            "sub_step": sub_idx + 1,
                            "batch_size": len(actions),
                            "action": dict(action),
                            "window": active_window,
                        }
                    )

                exec_result = execute_step(action, monitor)
                if action_type in {"click", "double_click", "right_click"} and "pixel_x" in action:
                    takeover.record_ai_cursor(int(action["pixel_x"]), int(action["pixel_y"]))
                elif action_type == "drag" and "pixel_x2" in action:
                    takeover.record_ai_cursor(int(action["pixel_x2"]), int(action["pixel_y2"]))

                history.append(
                    VisionStepRecord(
                        step=step_num,
                        active_window=active_window,
                        action=action,
                        execution=exec_result,
                    )
                )

                if sub_idx < len(actions) - 1 and not self.config.dry_run:
                    time.sleep(0.12)

        return VisionRunResult(
            ok=False,
            status="max_steps_reached",
            reply_ru=f"Достигнут лимит шагов Vision-агента ({steps_limit}). Останавливаюсь для безопасности.",
            steps=history,
        )

    def run_cua_background_loop(
        self,
        goal: str,
        *,
        cua_backend: CuaBackgroundBackend | None = None,
        target_app: str = "",
        confirm_callback: Callable[[dict[str, Any], str], bool] | None = None,
        abort_check: Callable[[], bool] | None = None,
        max_steps: int | None = None,
        on_step_event: StepEventCallback | None = None,
        fallback_to_win32: bool = True,
        capture_fn: Callable[[], tuple[str, MonitorGeometry]] | None = None,
        active_window_fn: Callable[[], str] | None = None,
    ) -> VisionRunResult:
        """Stage 2 (Background Mode): Drive target Windows app cursor-free via `cua-driver mcp`.

        Enforces `PrivacyGuard` before every observation/selection, uses UIA accessibility tree
        hints from `cua-driver`, and seamlessly falls back to foreground Win32 Vision if
        `cua-driver` is unavailable or returns `background_unavailable`.
        """
        steps_limit = max_steps if max_steps is not None else self.config.max_vision_steps
        owned_client: CuaDriverMCPClient | None = None

        if cua_backend is None:
            bin_path = find_cua_driver_binary(self.config.cua_driver_path)
            if not bin_path:
                if fallback_to_win32:
                    if on_step_event:
                        on_step_event({"type": "cua_fallback", "reason": "cua-driver не установлен — переключение на Win32."})
                    return self.run_vision_loop(
                        goal,
                        capture_fn=capture_fn,
                        active_window_fn=active_window_fn,
                        confirm_callback=confirm_callback,
                        abort_check=abort_check,
                        max_steps=steps_limit,
                        on_step_event=on_step_event,
                    )
                return VisionRunResult(
                    ok=False,
                    status="error",
                    reply_ru="cua-driver не найден. Установите его через uniteonline/cua-driver-ru или используйте --backend win32.",
                )
            owned_client = CuaDriverMCPClient(bin_path, timeout_seconds=self.config.timeout_seconds)
            cua_backend = CuaBackgroundBackend(owned_client, privacy_guard=self.privacy_guard)

        history: list[VisionStepRecord] = []
        try:
            target = (target_app or self.config.cua_target_app or "").strip()
            if target:
                ok_sel, sel_msg = cua_backend.select_target_app(target)
                if not ok_sel:
                    is_priv = "privacyguard" in sel_msg.lower() or "заблокирован" in sel_msg.lower()
                    if is_priv:
                        if on_step_event:
                            on_step_event({"type": "blocked_privacy", "window": target, "reason": sel_msg})
                        return VisionRunResult(ok=False, status="blocked_privacy", reply_ru=sel_msg, steps=history)
                    if fallback_to_win32:
                        if on_step_event:
                            on_step_event({"type": "cua_fallback", "reason": sel_msg})
                        return self.run_vision_loop(
                            goal,
                            capture_fn=capture_fn,
                            active_window_fn=active_window_fn,
                            confirm_callback=confirm_callback,
                            abort_check=abort_check,
                            max_steps=steps_limit,
                            on_step_event=on_step_event,
                        )
                    return VisionRunResult(ok=False, status="error", reply_ru=sel_msg, steps=history)

            last_frame_hash: str | None = None
            stagnation_count = 0

            for step_num in range(1, steps_limit + 1):
                if abort_check is not None and abort_check():
                    return VisionRunResult(
                        ok=False,
                        status="aborted_by_user",
                        reply_ru="Фоновое выполнение Cua Driver прервано пользователем (Esc).",
                        steps=history,
                    )

                obs = cua_backend.observe_safe(
                    max_width=self.config.vision_max_image_dim,
                    quality=self.config.vision_jpeg_quality,
                )
                if not obs.ok:
                    if "privacyguard" in obs.error.lower() or "заблокирован" in obs.error.lower():
                        if on_step_event:
                            on_step_event({"type": "blocked_privacy", "window": obs.window_title, "reason": obs.error})
                        return VisionRunResult(ok=False, status="blocked_privacy", reply_ru=obs.error, steps=history)
                    if obs.background_unavailable and fallback_to_win32:
                        if on_step_event:
                            on_step_event({"type": "cua_fallback", "reason": obs.error or "background_unavailable"})
                        return self.run_vision_loop(
                            goal,
                            capture_fn=capture_fn,
                            active_window_fn=active_window_fn,
                            confirm_callback=confirm_callback,
                            abort_check=abort_check,
                            max_steps=max(1, steps_limit - step_num + 1),
                            on_step_event=on_step_event,
                        )
                    return VisionRunResult(
                        ok=False,
                        status="error",
                        reply_ru=obs.error or "Ошибка наблюдения окна в Cua Driver.",
                        steps=history,
                    )

                frame_hash = compute_frame_digest(obs.image_b64) if obs.image_b64 else ""
                screen_unchanged = bool(frame_hash and last_frame_hash is not None and frame_hash == last_frame_hash)
                stagnation_count = (stagnation_count + 1) if screen_unchanged else 0
                last_frame_hash = frame_hash or last_frame_hash

                uia_block = (
                    f"Дерево UIA Cua Driver (фон, без захвата мыши):\n{obs.controls_text}\n"
                    if obs.controls_text
                    else ""
                )
                raw_decision = self._call_vision_step(
                    goal=goal,
                    image_b64=obs.image_b64 or "iVBORw0KGgo=",
                    active_window=obs.window_title or target or "background",
                    step_num=step_num,
                    max_steps=steps_limit,
                    history=history,
                    stagnation_count=stagnation_count,
                    ui_hints_block=uia_block,
                )
                actions = normalize_vision_actions(raw_decision, enable_batching=self.config.vision_enable_batching)
                if not actions:
                    return VisionRunResult(
                        ok=False,
                        status="error",
                        reply_ru="Vision-модель не вернула действий для фонового режима.",
                        steps=history,
                    )

                safe_batch: list[dict[str, Any]] = []
                for action in actions:
                    action_type = str(action.get("action", "")).strip().lower()
                    action["action"] = action_type
                    if action_type == "done":
                        if safe_batch and not self.config.dry_run:
                            cua_backend.execute_batch(obs.view_token, safe_batch)
                        reason = str(action.get("reason") or "Фоновая задача выполнена (Cua Driver).")
                        history.append(VisionStepRecord(step=step_num, active_window=obs.window_title, action=action))
                        if on_step_event:
                            on_step_event({"type": "done", "step": step_num, "reason": reason, "backend": "cua"})
                        return VisionRunResult(ok=True, status="done", reply_ru=reason, steps=history)

                    if action_type in {"click", "double_click", "right_click"} and not action.get("element_token"):
                        px, py = normalized_to_pixel(float(action.get("x", 0)), float(action.get("y", 0)), obs.monitor)
                        action["pixel_x"] = px
                        action["pixel_y"] = py
                    elif action_type == "drag":
                        px1, py1 = normalized_to_pixel(float(action.get("x", 0)), float(action.get("y", 0)), obs.monitor)
                        px2, py2 = normalized_to_pixel(float(action.get("x2", 0)), float(action.get("y2", 0)), obs.monitor)
                        action["pixel_x"], action["pixel_y"] = px1, py1
                        action["pixel_x2"], action["pixel_y2"] = px2, py2

                    needs_confirm, confirm_reason = self.privacy_guard.needs_confirmation(action)
                    if needs_confirm:
                        approved = bool(confirm_callback(action, confirm_reason)) if confirm_callback else False
                        if not approved:
                            history.append(
                                VisionStepRecord(
                                    step=step_num,
                                    active_window=obs.window_title,
                                    action=action,
                                    execution={"ok": False, "blocked": True, "reason": confirm_reason},
                                )
                            )
                            return VisionRunResult(
                                ok=False,
                                status="blocked_confirmation",
                                reply_ru=confirm_reason,
                                steps=history,
                            )
                    safe_batch.append(action)

                if on_step_event:
                    on_step_event(
                        {
                            "type": "action",
                            "step": step_num,
                            "backend": "cua",
                            "batch_size": len(safe_batch),
                            "action": dict(safe_batch[0]),
                            "window": obs.window_title,
                        }
                    )

                if self.config.dry_run:
                    batch_res = {"ok": True, "dry_run": True, "backend": "cua", "actions_sent": len(safe_batch), "fallback_to_win32": False}
                else:
                    batch_res = cua_backend.execute_batch(obs.view_token, safe_batch)

                if batch_res.get("fallback_to_win32") and fallback_to_win32:
                    if on_step_event:
                        on_step_event({"type": "cua_fallback", "reason": str(batch_res.get("reason") or "background_unavailable")})
                    return self.run_vision_loop(
                        goal,
                        capture_fn=capture_fn,
                        active_window_fn=active_window_fn,
                        confirm_callback=confirm_callback,
                        abort_check=abort_check,
                        max_steps=max(1, steps_limit - step_num + 1),
                        on_step_event=on_step_event,
                    )

                for act in safe_batch:
                    history.append(
                        VisionStepRecord(
                            step=step_num,
                            active_window=obs.window_title,
                            action=act,
                            execution=batch_res,
                        )
                    )

            return VisionRunResult(
                ok=False,
                status="max_steps_reached",
                reply_ru=f"Достигнут лимит шагов фонового агента Cua Driver ({steps_limit}).",
                steps=history,
            )
        finally:
            if owned_client is not None:
                owned_client.stop_session()
                owned_client.close()

    def handle_command(
        self,
        user_command: str,
        *,
        active_window: str | None = None,
        confirm_callback: Callable[[dict[str, Any], str], bool] | None = None,
        abort_check: Callable[[], bool] | None = None,
        capture_fn: Callable[[], tuple[str, MonitorGeometry]] | None = None,
        active_window_fn: Callable[[], str] | None = None,
        cursor_pos_fn: Callable[[], tuple[int, int] | None] | None = None,
        on_step_event: StepEventCallback | None = None,
        ui_elements_fn: Callable[[MonitorGeometry], list[dict[str, Any]]] | None = None,
        force_mode: str | None = None,
        cua_backend: CuaBackgroundBackend | None = None,
    ) -> dict[str, Any]:
        """End-to-end execution: Stage 1 planning -> Fast tool | Guide | Ask Screen | Vision loop."""
        win_title = active_window if active_window is not None else get_foreground_window_title()

        if force_mode == "guide":
            plan: dict[str, Any] = {"mode": "guide", "goal": user_command, "reply_ru": "Ищу элемент на экране."}
        elif force_mode == "ask_screen":
            plan = {"mode": "ask_screen", "question": user_command, "reply_ru": "Анализирую экран."}
        elif force_mode == "vision":
            plan = {"mode": "vision", "goal": user_command, "reply_ru": "Переключаюсь на экранный режим."}
        else:
            plan = self.plan_fast_or_vision(user_command, active_window=win_title)

        mode = plan["mode"]
        if mode == "fast":
            executor = FastToolExecutor(
                dry_run=self.config.dry_run,
                privacy_guard=self.privacy_guard,
                confirm_callback=confirm_callback or self.fast_executor.confirm_callback,
            )
            tool_res: ToolResult = executor.execute(plan["tool"], plan.get("args"))
            reply_ru = tool_res.message_ru if not tool_res.ok else (plan.get("reply_ru") or tool_res.message_ru)
            self.memory.add(user_command, "fast", reply_ru, active_window=win_title, ok=tool_res.ok)
            return {
                "mode": "fast",
                "plan": plan,
                "result": tool_res,
                "ok": tool_res.ok,
                "reply_ru": reply_ru,
            }

        if mode == "guide":
            guide_res = self.guide_on_screen(
                plan["goal"],
                capture_fn=capture_fn,
                active_window_fn=active_window_fn,
                on_step_event=on_step_event,
                ui_elements_fn=ui_elements_fn,
            )
            self.memory.add(user_command, "guide", guide_res["reply_ru"], active_window=win_title, ok=guide_res["ok"])
            return {
                "mode": "guide",
                "plan": plan,
                "result": guide_res,
                "ok": guide_res["ok"],
                "reply_ru": guide_res["reply_ru"],
            }

        if mode == "ask_screen":
            ask_res = self.ask_about_screen(
                plan["question"],
                capture_fn=capture_fn,
                active_window_fn=active_window_fn,
                on_step_event=on_step_event,
            )
            self.memory.add(user_command, "ask_screen", ask_res["reply_ru"], active_window=win_title, ok=ask_res["ok"])
            return {
                "mode": "ask_screen",
                "plan": plan,
                "result": ask_res,
                "ok": ask_res["ok"],
                "reply_ru": ask_res["reply_ru"],
            }

        use_cua = self.config.backend == "cua" or (
            self.config.backend == "auto"
            and (cua_backend is not None or bool(find_cua_driver_binary(self.config.cua_driver_path)))
        )
        if use_cua:
            vision_res = self.run_cua_background_loop(
                plan["goal"],
                cua_backend=cua_backend,
                target_app=self.config.cua_target_app,
                confirm_callback=confirm_callback,
                abort_check=abort_check,
                on_step_event=on_step_event,
                fallback_to_win32=True,
                capture_fn=capture_fn,
                active_window_fn=active_window_fn,
            )
        else:
            vision_res = self.run_vision_loop(
                plan["goal"],
                capture_fn=capture_fn,
                active_window_fn=active_window_fn,
                confirm_callback=confirm_callback,
                abort_check=abort_check,
                cursor_pos_fn=cursor_pos_fn,
                on_step_event=on_step_event,
                ui_elements_fn=ui_elements_fn,
            )
        self.memory.add(user_command, "vision", vision_res.reply_ru, active_window=win_title, ok=vision_res.ok)
        return {
            "mode": "vision_cua" if use_cua else "vision",
            "plan": plan,
            "result": vision_res,
            "ok": vision_res.ok,
            "reply_ru": vision_res.reply_ru,
        }

    def _format_ui_hints(
        self,
        monitor: MonitorGeometry,
        ui_elements_fn: Callable[[MonitorGeometry], list[dict[str, Any]]] | None,
    ) -> str:
        if not self.config.enable_ui_hints:
            return ""
        try:
            if ui_elements_fn is not None:
                elements = ui_elements_fn(monitor)
            else:
                left, top, width, height = monitor.physical_bounds
                elements = collect_foreground_ui_elements(left, top, width, height, max_elements=25)
        except Exception:
            return ""
        if not elements:
            return ""
        lines = [
            f"- [{el.get('class', 'ctrl')}] «{el.get('text', '')}» @ ({el.get('x', 0)}, {el.get('y', 0)})"
            for el in elements[:25]
        ]
        return "Обнаруженные элементы Win32 в активном окне (0..1000):\n" + "\n".join(lines) + "\n"

    def _call_vision_step(
        self,
        *,
        goal: str,
        image_b64: str,
        active_window: str,
        step_num: int,
        max_steps: int,
        history: list[VisionStepRecord],
        stagnation_count: int = 0,
        ui_hints_block: str = "",
    ) -> dict[str, Any]:
        history_lines = [
            f"Шаг {item.step}: {item.action.get('action')} ({item.action.get('reason', '')})"
            for item in history[-6:]
        ]
        history_block = "\n".join(history_lines) if history_lines else "нет"
        stagnation_note = ""
        if stagnation_count >= 1:
            stagnation_note = (
                f"\nВНИМАНИЕ: Экран НЕ изменился после прошлого шага ({stagnation_count} раз подряд). "
                "Попробуй другой элемент, двойной клик, прокрутку или горячую клавишу.\n"
            )
        mem_block = self.memory.format_prompt_block()
        mem_section = f"\n{mem_block}\n" if mem_block else ""
        step_prompt = (
            f"Цель пользователя: {goal}\n"
            f"Активное окно: {active_window or 'неизвестно'}\n"
            f"Текущий шаг: {step_num}/{max_steps}\n"
            f"Предыдущие шаги:\n{history_block}\n"
            f"{ui_hints_block}"
            f"{stagnation_note}"
            f"{mem_section}"
            "Верни следующий шаг (или быструю серию из 2–4 действий в `actions`) строго в формате JSON."
        )
        return self._send_vision_request(
            system_prompt=VISION_SYSTEM_PROMPT,
            user_text=step_prompt,
            image_b64=image_b64,
            max_tokens=512,
        )

    def _send_vision_request(
        self,
        *,
        system_prompt: str,
        user_text: str,
        image_b64: str,
        max_tokens: int = 512,
    ) -> dict[str, Any]:
        media_type = detect_image_media_type(image_b64)

        if self.config.vision_protocol == "anthropic":
            url = self.config.anthropic_messages_url()
            headers = {
                "x-api-key": self.config.anthropic_api_key,
                "anthropic-version": ANTHROPIC_API_VERSION,
                "content-type": "application/json",
            }
            payload = {
                "model": self.config.vision_model,
                "max_tokens": max_tokens,
                "system": [
                    {
                        "type": "text",
                        "text": system_prompt,
                        "cache_control": {"type": "ephemeral"},
                    }
                ],
                "messages": [
                    {
                        "role": "user",
                        "content": [
                            {
                                "type": "image",
                                "source": {
                                    "type": "base64",
                                    "media_type": media_type,
                                    "data": image_b64,
                                },
                            },
                            {"type": "text", "text": user_text},
                        ],
                    }
                ],
            }
            response = self._http_post(url, payload, headers, self.config.timeout_seconds)
            raw_text = self._extract_anthropic_text(response)
            return extract_json_object(raw_text)

        # OpenAI-compatible vision protocol (e.g. gpt-6.2-sol, gemini-4-carbon, Ollama Qwen2.5-VL)
        url = self.config.chat_completions_url()
        headers = {"Content-Type": "application/json"}
        if self.config.openai_api_key:
            headers["Authorization"] = f"Bearer {self.config.openai_api_key}"
        payload = {
            "model": self.config.vision_model,
            "temperature": 0.0,
            "response_format": {"type": "json_object"},
            "messages": [
                {"role": "system", "content": system_prompt},
                {
                    "role": "user",
                    "content": [
                        {"type": "text", "text": user_text},
                        {
                            "type": "image_url",
                            "image_url": {"url": f"data:{media_type};base64,{image_b64}"},
                        },
                    ],
                },
            ],
        }
        response = self._http_post(url, payload, headers, self.config.timeout_seconds)
        raw_text = self._extract_openai_text(response)
        return extract_json_object(raw_text)

    def _default_vision_action_executor(
        self,
        action: dict[str, Any],
        monitor: MonitorGeometry,
    ) -> dict[str, Any]:
        kind = action.get("action", "")
        if kind in {"click", "double_click"}:
            px = int(action["pixel_x"])
            py = int(action["pixel_y"])
            return mouse_click(px, py, double=(kind == "double_click"), dry_run=self.config.dry_run)
        if kind == "right_click":
            px = int(action["pixel_x"])
            py = int(action["pixel_y"])
            return mouse_click(px, py, double=False, button="right", dry_run=self.config.dry_run)
        if kind == "drag":
            return mouse_drag(
                int(action["pixel_x"]),
                int(action["pixel_y"]),
                int(action["pixel_x2"]),
                int(action["pixel_y2"]),
                dry_run=self.config.dry_run,
            )
        if kind == "type_ru":
            return type_russian_text(
                str(action.get("text") or ""),
                method="sendinput",
                dry_run=self.config.dry_run,
            )
        if kind == "hotkey":
            return send_hotkey_combo(str(action.get("combo") or ""), dry_run=self.config.dry_run)
        if kind == "scroll":
            delta = int(action.get("delta", -360))
            return mouse_scroll(delta, dry_run=self.config.dry_run)
        if kind == "focus_window":
            title = str(action.get("title") or action.get("window") or "")
            return focus_window_by_title(title, dry_run=self.config.dry_run)
        if kind == "highlight":
            return {
                "ok": True,
                "action": "highlight",
                "x": int(action.get("pixel_x", 0)),
                "y": int(action.get("pixel_y", 0)),
                "reason": str(action.get("reason") or ""),
                "dry_run": self.config.dry_run,
            }
        if kind == "wait":
            seconds = max(0.0, min(10.0, float(action.get("seconds", 1.0))))
            if not self.config.dry_run and seconds > 0:
                time.sleep(seconds)
            return {"ok": True, "action": "wait", "seconds": seconds, "dry_run": self.config.dry_run}
        return {"ok": False, "action": kind, "error": f"Неизвестное действие Vision: {kind!r}"}

    @staticmethod
    def _extract_openai_text(response: dict[str, Any]) -> str:
        choices = response.get("choices") or []
        if not choices:
            raise ValueError(f"Пустой ответ OpenAI-совместимого API: {response}")
        message = choices[0].get("message") or {}
        content = message.get("content", "")
        if isinstance(content, list):
            parts = [
                str(item.get("text", ""))
                for item in content
                if isinstance(item, dict) and item.get("type") == "text"
            ]
            return "\n".join(parts)
        return str(content)

    @staticmethod
    def _extract_anthropic_text(response: dict[str, Any]) -> str:
        blocks = response.get("content") or []
        if not blocks:
            raise ValueError(f"Пустой ответ Anthropic Messages API: {response}")
        texts = [
            str(block.get("text", ""))
            for block in blocks
            if isinstance(block, dict) and block.get("type") == "text"
        ]
        return "\n".join(texts)
