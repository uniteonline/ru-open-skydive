"""Two-stage tiered LLM router: DeepSeek fast planner + Vision Computer-Use loop.

Architecture:
  - Stage 1 (`plan_fast_or_vision`): OpenAI-compatible `POST /v1/chat/completions`
    (default `deepseek-v4-1-flash`) with `response_format={"type": "json_object"}`.
    Handles ~80% of commands in <1s without capturing any screenshot.
  - Stage 2 (`run_vision_loop`): Iterative screen-reading computer-use loop supporting:
      * Anthropic `/v1/messages` (`x-api-key`, `anthropic-version: 2023-06-01`,
        Prompt Caching `cache_control: {"type": "ephemeral"}`, default `claude-sonnet-5-6`)
      * OpenAI `/v1/chat/completions` (`Authorization: Bearer`, `image_url` data URI,
        e.g. `gpt-6.2-sol` / `gemini-4-carbon`)
    Every single step enforces `PrivacyGuard.can_capture()` BEFORE taking a screenshot
    and `PrivacyGuard.needs_confirmation()` BEFORE executing risky actions.
"""

from __future__ import annotations

import base64
import json
import time
import urllib.error
import urllib.request
from dataclasses import dataclass, field
from typing import Any, Callable

from voice_pc_agent.config import AgentConfig
from voice_pc_agent.cyrillic_input import (
    mouse_click,
    mouse_scroll,
    send_hotkey_combo,
    type_russian_text,
)
from voice_pc_agent.dpi import MonitorGeometry, get_primary_monitor, normalized_to_pixel
from voice_pc_agent.fast_tools import FastToolExecutor, ToolResult
from voice_pc_agent.privacy import PrivacyGuard, get_foreground_window_title

ANTHROPIC_API_VERSION = "2023-06-01"

STAGE1_SYSTEM_PROMPT = """Ты быстрый маршрутизатор голосового ассистента для Windows/ПК (ru-open-skydive).
Отвечай СТРОГО одним валидным JSON-объектом без markdown-обёртки и лишнего текста.

Если команду можно выполнить детерминированно без анализа экрана, верни:
{
  "mode": "fast",
  "tool": "<один из: open_app | open_url | web_search | type_text | press_hotkey | media_control | window_control | clipboard_set>",
  "args": { ... },
  "reply_ru": "<короткое подтверждение по-русски>"
}

Аргументы быстрых инструментов:
- open_app: {"app": "хром|телеграм|1с|эксель|ворд|вскод|блокнот|калькулятор|проводник|терминал|яндекс браузер|дискорд"}
- open_url: {"url": "https://..."}
- web_search: {"engine": "yandex|google|ozon|wildberries|youtube|github", "query": "..."}
- type_text: {"text": "...", "method": "sendinput"}
- press_hotkey: {"combo": "ctrl+c|ctrl+v|alt+tab|win+d|..."}
- media_control: {"command": "play_pause|next|prev|mute|volume_up|volume_down"}
- window_control: {"action": "minimize_all|switch|maximize|minimize|snap_left|snap_right|close"}
- clipboard_set: {"text": "..."}

Если нужно посмотреть на экран, кликнуть элемент интерфейса, прочитать текст на экране или выполнить многошаговый сценарий в GUI, верни:
{
  "mode": "vision",
  "goal": "<чёткая цель для экранного агента>",
  "reply_ru": "<короткое сообщение по-русски>"
}
"""

VISION_SYSTEM_PROMPT = """Ты экранный Computer-Use агент для Windows (ru-open-skydive).
Тебе передаётся скриншот активного монитора и цель пользователя.
Координаты `x` и `y` задаются в нормализованной сетке 0..1000 (0,0 = левый верхний угол монитора, 1000,1000 = правый нижний угол).
Отвечай СТРОГО одним JSON-объектом вида:
{
  "action": "click" | "double_click" | "type_ru" | "scroll" | "hotkey" | "wait" | "done",
  "x": 500,
  "y": 500,
  "text": "",
  "combo": "",
  "delta": -360,
  "seconds": 1.0,
  "reason": "<кратко объясни шаг по-русски>",
  "risky": false
}

Правила безопасности:
1. Ставь "risky": true для любых финансовых переводов, оплаты, удаления файлов, форматирования и отправки необратимых форм.
2. Для ввода русского текста всегда используй "action": "type_ru" с полем "text".
3. Для горячих клавиш используй физические латинские имена в "combo" (например "ctrl+c", "ctrl+v", "enter").
4. Как только цель достигнута, немедленно верни {"action": "done", "reason": "<итог по-русски>", "risky": false}.
"""


HttpPostFn = Callable[[str, dict[str, Any], dict[str, str], float], dict[str, Any]]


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


def capture_screen_png_base64(monitor_index: int = 1) -> tuple[str, MonitorGeometry]:
    """Capture the active screen as base64-encoded PNG using lazy-imported `mss`.

    Raises a clear Russian/English installation hint if `mss` is not installed.
    """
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


@dataclass
class VisionStepRecord:
    """Audit record for one step in the Stage 2 vision loop."""

    step: int
    active_window: str
    action: dict[str, Any]
    execution: dict[str, Any] = field(default_factory=dict)


@dataclass
class VisionRunResult:
    """Structured outcome of `LLMRouter.run_vision_loop()`."""

    ok: bool
    status: str  # done | blocked_privacy | blocked_confirmation | aborted_by_user | max_steps_reached | error
    reply_ru: str
    steps: list[VisionStepRecord] = field(default_factory=list)


class LLMRouter:
    """Tiered DeepSeek Stage 1 + Anthropic/OpenAI Vision Stage 2 router."""

    def __init__(
        self,
        config: AgentConfig,
        *,
        privacy_guard: PrivacyGuard | None = None,
        fast_executor: FastToolExecutor | None = None,
        http_post: HttpPostFn | None = None,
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

    def plan_fast_or_vision(self, user_command: str, active_window: str = "") -> dict[str, Any]:
        """Stage 1: Route a Russian command via `POST /v1/chat/completions` (`deepseek-v4-1-flash`)."""
        url = self.config.chat_completions_url()
        headers = {
            "Content-Type": "application/json",
        }
        if self.config.openai_api_key:
            headers["Authorization"] = f"Bearer {self.config.openai_api_key}"

        user_payload = f"Команда пользователя: {user_command}"
        if active_window:
            user_payload += f"\nАктивное окно: {active_window}"

        payload = {
            "model": self.config.fast_model,
            "temperature": 0.0,
            "response_format": {"type": "json_object"},
            "messages": [
                {"role": "system", "content": STAGE1_SYSTEM_PROMPT},
                {"role": "user", "content": user_payload},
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
        if mode == "vision":
            return {
                "mode": "vision",
                "goal": str(plan.get("goal") or user_command).strip(),
                "reply_ru": str(plan.get("reply_ru") or "Переключаюсь на визуальный режим."),
            }
        raise ValueError(f"Stage 1 вернул неизвестный mode={mode!r}: {plan}")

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
    ) -> VisionRunResult:
        """Stage 2: Iterative Skydive-style screen computer-use agent with strict privacy checks."""
        steps_limit = max_steps if max_steps is not None else self.config.max_vision_steps
        get_window = active_window_fn or get_foreground_window_title
        do_capture = capture_fn or capture_screen_png_base64
        execute_step = action_executor or self._default_vision_action_executor

        history: list[VisionStepRecord] = []

        for step_num in range(1, steps_limit + 1):
            if abort_check is not None and abort_check():
                return VisionRunResult(
                    ok=False,
                    status="aborted_by_user",
                    reply_ru="Выполнение прервано пользователем (Esc).",
                    steps=history,
                )

            # CRITICAL: Check active window privacy BEFORE taking any screenshot!
            active_window = get_window()
            allowed, privacy_reason = self.privacy_guard.can_capture(active_window)
            if not allowed:
                return VisionRunResult(
                    ok=False,
                    status="blocked_privacy",
                    reply_ru=privacy_reason,
                    steps=history,
                )

            image_b64, monitor = do_capture()
            action = self._call_vision_step(
                goal=goal,
                image_b64=image_b64,
                active_window=active_window,
                step_num=step_num,
                max_steps=steps_limit,
                history=history,
            )

            action_type = str(action.get("action", "")).strip().lower()
            action["action"] = action_type

            if action_type == "done":
                reason = str(action.get("reason") or "Задача выполнена.")
                history.append(VisionStepRecord(step=step_num, active_window=active_window, action=action))
                return VisionRunResult(
                    ok=True,
                    status="done",
                    reply_ru=reason,
                    steps=history,
                )

            if action_type in {"click", "double_click"}:
                nx = float(action.get("x", 0.0))
                ny = float(action.get("y", 0.0))
                px, py = normalized_to_pixel(nx, ny, monitor)
                action["pixel_x"] = px
                action["pixel_y"] = py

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
                    return VisionRunResult(
                        ok=False,
                        status="blocked_confirmation",
                        reply_ru=confirm_reason,
                        steps=history,
                    )

            exec_result = execute_step(action, monitor)
            history.append(
                VisionStepRecord(
                    step=step_num,
                    active_window=active_window,
                    action=action,
                    execution=exec_result,
                )
            )

        return VisionRunResult(
            ok=False,
            status="max_steps_reached",
            reply_ru=f"Достигнут лимит шагов Vision-агента ({steps_limit}). Останавливаюсь для безопасности.",
            steps=history,
        )

    def handle_command(
        self,
        user_command: str,
        *,
        active_window: str | None = None,
        confirm_callback: Callable[[dict[str, Any], str], bool] | None = None,
        abort_check: Callable[[], bool] | None = None,
        capture_fn: Callable[[], tuple[str, MonitorGeometry]] | None = None,
        active_window_fn: Callable[[], str] | None = None,
    ) -> dict[str, Any]:
        """End-to-end execution: Stage 1 planning -> Fast tool OR Stage 2 Vision loop."""
        win_title = active_window if active_window is not None else get_foreground_window_title()
        plan = self.plan_fast_or_vision(user_command, active_window=win_title)

        if plan["mode"] == "fast":
            executor = FastToolExecutor(
                dry_run=self.config.dry_run,
                privacy_guard=self.privacy_guard,
                confirm_callback=confirm_callback or self.fast_executor.confirm_callback,
            )
            tool_res: ToolResult = executor.execute(plan["tool"], plan.get("args"))
            return {
                "mode": "fast",
                "plan": plan,
                "result": tool_res,
                "ok": tool_res.ok,
                "reply_ru": tool_res.message_ru if not tool_res.ok else (plan.get("reply_ru") or tool_res.message_ru),
            }

        vision_res = self.run_vision_loop(
            plan["goal"],
            capture_fn=capture_fn,
            active_window_fn=active_window_fn,
            confirm_callback=confirm_callback,
            abort_check=abort_check,
        )
        return {
            "mode": "vision",
            "plan": plan,
            "result": vision_res,
            "ok": vision_res.ok,
            "reply_ru": vision_res.reply_ru,
        }

    def _call_vision_step(
        self,
        *,
        goal: str,
        image_b64: str,
        active_window: str,
        step_num: int,
        max_steps: int,
        history: list[VisionStepRecord],
    ) -> dict[str, Any]:
        history_lines = [
            f"Шаг {item.step}: {item.action.get('action')} ({item.action.get('reason', '')})"
            for item in history[-5:]
        ]
        history_block = "\n".join(history_lines) if history_lines else "нет"
        step_prompt = (
            f"Цель пользователя: {goal}\n"
            f"Активное окно: {active_window or 'неизвестно'}\n"
            f"Текущий шаг: {step_num}/{max_steps}\n"
            f"Предыдущие шаги:\n{history_block}\n"
            "Верни следующий шаг строго в формате JSON."
        )

        if self.config.vision_protocol == "anthropic":
            url = self.config.anthropic_messages_url()
            headers = {
                "x-api-key": self.config.anthropic_api_key,
                "anthropic-version": ANTHROPIC_API_VERSION,
                "content-type": "application/json",
            }
            payload = {
                "model": self.config.vision_model,
                "max_tokens": 512,
                "system": [
                    {
                        "type": "text",
                        "text": VISION_SYSTEM_PROMPT,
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
                                    "media_type": "image/png",
                                    "data": image_b64,
                                },
                            },
                            {"type": "text", "text": step_prompt},
                        ],
                    }
                ],
            }
            response = self._http_post(url, payload, headers, self.config.timeout_seconds)
            raw_text = self._extract_anthropic_text(response)
            return extract_json_object(raw_text)

        # OpenAI-compatible vision protocol (e.g. gpt-6.2-sol, gemini-4-carbon)
        url = self.config.chat_completions_url()
        headers = {"Content-Type": "application/json"}
        if self.config.openai_api_key:
            headers["Authorization"] = f"Bearer {self.config.openai_api_key}"
        payload = {
            "model": self.config.vision_model,
            "temperature": 0.0,
            "response_format": {"type": "json_object"},
            "messages": [
                {"role": "system", "content": VISION_SYSTEM_PROMPT},
                {
                    "role": "user",
                    "content": [
                        {"type": "text", "text": step_prompt},
                        {
                            "type": "image_url",
                            "image_url": {"url": f"data:image/png;base64,{image_b64}"},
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
