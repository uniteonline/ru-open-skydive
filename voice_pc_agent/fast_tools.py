"""Stage 1 deterministic fast-path desktop tools (zero screenshot latency/cost).

Handles ~80% of daily Russian voice commands immediately: opening Russian/Windows apps,
searching Yandex/Google/Ozon/Wildberries/YouTube/GitHub, typing Cyrillic text, sending
RU-layout-safe hotkeys, media & window controls, and setting the clipboard — all gated
by `PrivacyGuard.needs_confirmation()`.
"""

from __future__ import annotations

import re
import subprocess
import sys
import webbrowser
from dataclasses import dataclass, field
from typing import Any, Callable
from urllib.parse import quote_plus, urlparse

from voice_pc_agent.cyrillic_input import (
    focus_window_by_title,
    send_hotkey_combo,
    set_clipboard_text,
    type_russian_text,
)
from voice_pc_agent.privacy import PrivacyGuard

# Platform-aware command templates mapped by canonical app key
_APP_COMMANDS: dict[str, dict[str, list[str]]] = {
    "chrome": {
        "win32": ["cmd", "/c", "start", "", "chrome"],
        "darwin": ["open", "-a", "Google Chrome"],
        "linux": ["google-chrome"],
    },
    "browser": {
        "win32": ["cmd", "/c", "start", "", "https://ya.ru"],
        "darwin": ["open", "https://ya.ru"],
        "linux": ["xdg-open", "https://ya.ru"],
    },
    "yandex_browser": {
        "win32": ["cmd", "/c", "start", "", "browser"],
        "darwin": ["open", "-a", "Yandex"],
        "linux": ["yandex-browser"],
    },
    "telegram": {
        "win32": ["cmd", "/c", "start", "", "tg://"],
        "darwin": ["open", "-a", "Telegram"],
        "linux": ["telegram-desktop"],
    },
    "1c": {
        "win32": ["cmd", "/c", "start", "", "1cestart"],
        "darwin": ["open", "-a", "1cv8"],
        "linux": ["1cestart"],
    },
    "excel": {
        "win32": ["cmd", "/c", "start", "", "excel"],
        "darwin": ["open", "-a", "Microsoft Excel"],
        "linux": ["libreoffice", "--calc"],
    },
    "word": {
        "win32": ["cmd", "/c", "start", "", "winword"],
        "darwin": ["open", "-a", "Microsoft Word"],
        "linux": ["libreoffice", "--writer"],
    },
    "vscode": {
        "win32": ["cmd", "/c", "start", "", "code"],
        "darwin": ["open", "-a", "Visual Studio Code"],
        "linux": ["code"],
    },
    "notepad": {
        "win32": ["notepad.exe"],
        "darwin": ["open", "-a", "TextEdit"],
        "linux": ["gedit"],
    },
    "calculator": {
        "win32": ["calc.exe"],
        "darwin": ["open", "-a", "Calculator"],
        "linux": ["gnome-calculator"],
    },
    "explorer": {
        "win32": ["explorer.exe"],
        "darwin": ["open", "."],
        "linux": ["xdg-open", "."],
    },
    "terminal": {
        "win32": ["cmd", "/c", "start", "", "wt"],
        "darwin": ["open", "-a", "Terminal"],
        "linux": ["x-terminal-emulator"],
    },
    "discord": {
        "win32": ["cmd", "/c", "start", "", "discord://"],
        "darwin": ["open", "-a", "Discord"],
        "linux": ["discord"],
    },
    "settings": {
        "win32": ["cmd", "/c", "start", "", "ms-settings:"],
        "darwin": ["open", "-a", "System Settings"],
        "linux": ["gnome-control-center"],
    },
    "task_manager": {
        "win32": ["taskmgr.exe"],
        "darwin": ["open", "-a", "Activity Monitor"],
        "linux": ["gnome-system-monitor"],
    },
    "paint": {
        "win32": ["mspaint.exe"],
        "darwin": ["open", "-a", "Preview"],
        "linux": ["gimp"],
    },
}

# Russian & English spoken app aliases -> canonical app key
RU_APP_ALIASES: dict[str, str] = {
    "хром": "chrome",
    "гугл хром": "chrome",
    "chrome": "chrome",
    "браузер": "browser",
    "browser": "browser",
    "яндекс браузер": "yandex_browser",
    "яндекс.браузер": "yandex_browser",
    "яндекс": "yandex_browser",
    "yandex browser": "yandex_browser",
    "телеграм": "telegram",
    "телеграмм": "telegram",
    "телега": "telegram",
    "тг": "telegram",
    "telegram": "telegram",
    "1с": "1c",
    "1c": "1c",
    "один эс": "1c",
    "эксель": "excel",
    "excel": "excel",
    "таблицы": "excel",
    "ворд": "word",
    "word": "word",
    "вскод": "vscode",
    "вс код": "vscode",
    "vs code": "vscode",
    "vscode": "vscode",
    "код": "vscode",
    "блокнот": "notepad",
    "notepad": "notepad",
    "калькулятор": "calculator",
    "calc": "calculator",
    "calculator": "calculator",
    "проводник": "explorer",
    "файлы": "explorer",
    "explorer": "explorer",
    "терминал": "terminal",
    "консоль": "terminal",
    "командная строка": "terminal",
    "powershell": "terminal",
    "terminal": "terminal",
    "дискорд": "discord",
    "discord": "discord",
    "настройки": "settings",
    "параметры": "settings",
    "settings": "settings",
    "диспетчер задач": "task_manager",
    "task manager": "task_manager",
    "пейнт": "paint",
    "paint": "paint",
}

SEARCH_ENGINES: dict[str, str] = {
    "yandex": "https://yandex.ru/search/?text={query}",
    "google": "https://www.google.com/search?q={query}",
    "ozon": "https://www.ozon.ru/search/?text={query}",
    "wildberries": "https://www.wildberries.ru/catalog/0/search.aspx?search={query}",
    "youtube": "https://www.youtube.com/results?search_query={query}",
    "github": "https://github.com/search?q={query}",
}

_SEARCH_ENGINE_ALIASES: dict[str, str] = {
    "яндекс": "yandex",
    "яндексе": "yandex",
    "ya": "yandex",
    "yandex": "yandex",
    "гугл": "google",
    "гугле": "google",
    "google": "google",
    "озон": "ozon",
    "озоне": "ozon",
    "ozon": "ozon",
    "вб": "wildberries",
    "вайлдберриз": "wildberries",
    "wildberries": "wildberries",
    "wb": "wildberries",
    "ютуб": "youtube",
    "ютубе": "youtube",
    "youtube": "youtube",
    "гитхаб": "github",
    "гитхабе": "github",
    "github": "github",
}

_MEDIA_HOTKEYS: dict[str, str] = {
    "play_pause": "media_play_pause",
    "play": "media_play_pause",
    "pause": "media_play_pause",
    "пауза": "media_play_pause",
    "продолжи": "media_play_pause",
    "next": "media_next",
    "следующий": "media_next",
    "дальше": "media_next",
    "prev": "media_prev",
    "previous": "media_prev",
    "предыдущий": "media_prev",
    "назад": "media_prev",
    "mute": "volume_mute",
    "без звука": "volume_mute",
    "выключи звук": "volume_mute",
    "volume_up": "volume_up",
    "громче": "volume_up",
    "volume_down": "volume_down",
    "тише": "volume_down",
}

_WINDOW_HOTKEYS: dict[str, str] = {
    "minimize_all": "win+d",
    "show_desktop": "win+d",
    "сверни всё": "win+d",
    "сверни все": "win+d",
    "рабочий стол": "win+d",
    "switch": "alt+tab",
    "переключи": "alt+tab",
    "следующее окно": "alt+tab",
    "maximize": "win+up",
    "разверни": "win+up",
    "minimize": "win+down",
    "сверни": "win+down",
    "snap_left": "win+left",
    "влево": "win+left",
    "snap_right": "win+right",
    "вправо": "win+right",
    "close": "alt+f4",
    "закрой окно": "alt+f4",
}

_SPACE_RE = re.compile(r"\s+")


def _norm_key(raw: str) -> str:
    return _SPACE_RE.sub(" ", raw.strip().casefold().replace("ё", "е"))


def resolve_app_command(app_name: str, platform: str | None = None) -> tuple[str, list[str]]:
    """Resolve a Russian or English app name into `(canonical_name, command_argv)`."""
    key = _norm_key(app_name)
    canonical = RU_APP_ALIASES.get(key)
    if canonical is None:
        # Substring fallback for polite phrasing like "приложение телеграм"
        for alias, target in sorted(RU_APP_ALIASES.items(), key=lambda item: len(item[0]), reverse=True):
            if alias in key:
                canonical = target
                break
    if canonical is None:
        raise ValueError(
            f"Неизвестное приложение «{app_name}». Доступные псевдонимы: "
            f"{', '.join(sorted(set(RU_APP_ALIASES.keys()))[:12])}..."
        )

    plat = platform or sys.platform
    if plat.startswith("linux"):
        plat_key = "linux"
    elif plat == "darwin":
        plat_key = "darwin"
    else:
        plat_key = "win32"

    return canonical, list(_APP_COMMANDS[canonical][plat_key])


def build_search_url(engine: str, query: str) -> str:
    """Build a URL-encoded search URL for Yandex, Google, Ozon, Wildberries, YouTube, or GitHub."""
    cleaned_query = (query or "").strip()
    if not cleaned_query:
        raise ValueError("Search query must not be empty.")
    engine_key = _SEARCH_ENGINE_ALIASES.get(_norm_key(engine or "yandex"))
    if engine_key is None or engine_key not in SEARCH_ENGINES:
        supported = ", ".join(sorted(SEARCH_ENGINES.keys()))
        raise ValueError(f"Unsupported search engine {engine!r}. Supported: {supported}")
    return SEARCH_ENGINES[engine_key].format(query=quote_plus(cleaned_query))


def _validate_http_url(url: str) -> str:
    candidate = (url or "").strip()
    if not candidate:
        raise ValueError("URL must not be empty.")
    if "://" not in candidate:
        candidate = f"https://{candidate}"
    parsed = urlparse(candidate)
    if parsed.scheme not in {"http", "https"} or not parsed.netloc:
        raise ValueError(f"Only http/https URLs are permitted, got: {url!r}")
    return candidate


@dataclass
class ToolResult:
    """Structured outcome of a Stage 1 fast-path tool invocation."""

    ok: bool
    tool: str
    message_ru: str
    details: dict[str, Any] = field(default_factory=dict)
    blocked: bool = False
    requires_confirmation: bool = False


class FastToolExecutor:
    """Executes deterministic desktop tools with PrivacyGuard confirmation checks."""

    SUPPORTED_TOOLS: frozenset[str] = frozenset(
        {
            "open_app",
            "open_url",
            "web_search",
            "type_text",
            "press_hotkey",
            "media_control",
            "window_control",
            "clipboard_set",
            "focus_window",
        }
    )

    def __init__(
        self,
        dry_run: bool = True,
        privacy_guard: PrivacyGuard | None = None,
        confirm_callback: Callable[[dict[str, Any], str], bool] | None = None,
    ) -> None:
        self.dry_run = dry_run
        self.privacy_guard = privacy_guard or PrivacyGuard()
        self.confirm_callback = confirm_callback

    def execute(self, tool: str, args: dict[str, Any] | None = None) -> ToolResult:
        """Validate safety rules and execute one fast-path desktop tool."""
        tool_name = (tool or "").strip().lower()
        params = dict(args or {})

        action_payload: dict[str, Any] = {"tool": tool_name, **params}
        needs_confirm, reason = self.privacy_guard.needs_confirmation(action_payload)
        if needs_confirm:
            approved = False
            if self.confirm_callback is not None:
                approved = bool(self.confirm_callback(action_payload, reason))
            if not approved:
                return ToolResult(
                    ok=False,
                    tool=tool_name,
                    message_ru=reason,
                    details={"args": params},
                    blocked=True,
                    requires_confirmation=True,
                )

        if tool_name not in self.SUPPORTED_TOOLS:
            return ToolResult(
                ok=False,
                tool=tool_name,
                message_ru=f"Неизвестный быстрый инструмент: «{tool_name}».",
                details={"args": params},
            )

        try:
            handler = getattr(self, f"_tool_{tool_name}")
            return handler(params)
        except Exception as exc:
            return ToolResult(
                ok=False,
                tool=tool_name,
                message_ru=f"Ошибка выполнения {tool_name}: {exc}",
                details={"args": params, "error": str(exc)},
            )

    def _tool_open_app(self, params: dict[str, Any]) -> ToolResult:
        app_name = str(params.get("app") or params.get("name") or "").strip()
        canonical, argv = resolve_app_command(app_name)
        if self.dry_run:
            return ToolResult(
                ok=True,
                tool="open_app",
                message_ru=f"[dry-run] Открыл бы приложение «{canonical}» ({' '.join(argv)}).",
                details={"app": canonical, "argv": argv, "dry_run": True},
            )
        subprocess.Popen(argv, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        return ToolResult(
            ok=True,
            tool="open_app",
            message_ru=f"Открываю приложение «{canonical}».",
            details={"app": canonical, "argv": argv, "dry_run": False},
        )

    def _tool_open_url(self, params: dict[str, Any]) -> ToolResult:
        url = _validate_http_url(str(params.get("url") or ""))
        if self.dry_run:
            return ToolResult(
                ok=True,
                tool="open_url",
                message_ru=f"[dry-run] Открыл бы ссылку {url}.",
                details={"url": url, "dry_run": True},
            )
        webbrowser.open(url)
        return ToolResult(
            ok=True,
            tool="open_url",
            message_ru=f"Открываю {url}.",
            details={"url": url, "dry_run": False},
        )

    def _tool_web_search(self, params: dict[str, Any]) -> ToolResult:
        query = str(params.get("query") or "").strip()
        engine = str(params.get("engine") or "yandex").strip()
        url = build_search_url(engine, query)
        if self.dry_run:
            return ToolResult(
                ok=True,
                tool="web_search",
                message_ru=f"[dry-run] Выполнил бы поиск «{query}» ({engine}): {url}",
                details={"engine": engine, "query": query, "url": url, "dry_run": True},
            )
        webbrowser.open(url)
        return ToolResult(
            ok=True,
            tool="web_search",
            message_ru=f"Ищу «{query}» в {engine}.",
            details={"engine": engine, "query": query, "url": url, "dry_run": False},
        )

    def _tool_type_text(self, params: dict[str, Any]) -> ToolResult:
        text = str(params.get("text") or "")
        method = str(params.get("method") or "sendinput")
        res = type_russian_text(text, method=method, dry_run=self.dry_run)
        prefix = "[dry-run] " if self.dry_run else ""
        return ToolResult(
            ok=bool(res.get("ok")),
            tool="type_text",
            message_ru=f"{prefix}Ввод текста ({len(text)} симв., метод {method}).",
            details=res,
        )

    def _tool_press_hotkey(self, params: dict[str, Any]) -> ToolResult:
        combo = str(params.get("combo") or params.get("keys") or "").strip()
        res = send_hotkey_combo(combo, dry_run=self.dry_run)
        prefix = "[dry-run] " if self.dry_run else ""
        return ToolResult(
            ok=bool(res.get("ok")),
            tool="press_hotkey",
            message_ru=f"{prefix}Нажатие комбинации {combo}.",
            details=res,
        )

    def _tool_media_control(self, params: dict[str, Any]) -> ToolResult:
        command = _norm_key(str(params.get("command") or params.get("action") or ""))
        hotkey = _MEDIA_HOTKEYS.get(command)
        if not hotkey:
            raise ValueError(
                f"Неизвестная медиа-команда «{command}». Доступно: play_pause, next, prev, mute, volume_up, volume_down."
            )
        res = send_hotkey_combo(hotkey, dry_run=self.dry_run)
        prefix = "[dry-run] " if self.dry_run else ""
        return ToolResult(
            ok=bool(res.get("ok")),
            tool="media_control",
            message_ru=f"{prefix}Медиа-команда «{command}» ({hotkey}).",
            details={"command": command, **res},
        )

    def _tool_window_control(self, params: dict[str, Any]) -> ToolResult:
        action = _norm_key(str(params.get("action") or params.get("command") or ""))
        hotkey = _WINDOW_HOTKEYS.get(action)
        if not hotkey:
            raise ValueError(
                f"Неизвестное действие с окном «{action}». Доступно: minimize_all, switch, maximize, minimize, snap_left, snap_right, close."
            )
        res = send_hotkey_combo(hotkey, dry_run=self.dry_run)
        prefix = "[dry-run] " if self.dry_run else ""
        return ToolResult(
            ok=bool(res.get("ok")),
            tool="window_control",
            message_ru=f"{prefix}Управление окном «{action}» ({hotkey}).",
            details={"action": action, **res},
        )

    def _tool_clipboard_set(self, params: dict[str, Any]) -> ToolResult:
        text = str(params.get("text") or "")
        res = set_clipboard_text(text, dry_run=self.dry_run)
        prefix = "[dry-run] " if self.dry_run else ""
        return ToolResult(
            ok=bool(res.get("ok")),
            tool="clipboard_set",
            message_ru=f"{prefix}Скопировал текст в буфер обмена ({len(text)} симв.).",
            details=res,
        )

    def _tool_focus_window(self, params: dict[str, Any]) -> ToolResult:
        title = str(params.get("title") or params.get("window") or params.get("app") or "").strip()
        res = focus_window_by_title(title, dry_run=self.dry_run)
        prefix = "[dry-run] " if self.dry_run else ""
        if res.get("ok"):
            matched = res.get("matched_title") or title
            return ToolResult(
                ok=True,
                tool="focus_window",
                message_ru=f"{prefix}Переключился на окно «{matched}».",
                details=res,
            )
        return ToolResult(
            ok=False,
            tool="focus_window",
            message_ru=str(res.get("error") or f"Не удалось найти окно «{title}»."),
            details=res,
        )


def try_local_fast_plan(command: str) -> dict[str, Any] | None:
    """Lightweight offline Russian command parser used ONLY for `--dry-run` preview without an API key."""
    raw = (command or "").strip()
    low = _norm_key(raw)
    if not low:
        return None

    # Dangerous commands (so offline `--dry-run` immediately demonstrates PrivacyGuard blocking!)
    if re.search(r"\b(?:удали|удалить|сотри|форматируй|форматировать|rm -rf|del /f)\b", low):
        return {
            "mode": "fast",
            "tool": "delete_file",
            "args": {"target": raw},
            "reply_ru": "Запрошено удаление файлов.",
        }
    if re.search(r"\b(?:выключи компьютер|выключи пк|перезагрузи компьютер|перезагрузи пк|shutdown|reboot)\b", low):
        return {
            "mode": "fast",
            "tool": "shutdown",
            "args": {"command": raw},
            "reply_ru": "Запрошено выключение или перезагрузка ПК.",
        }

    # Compound Russian search: "Открой Ozon и найди SSD 2 ТБ" / "Открой Яндекс и найди курс доллара"
    compound_search = re.match(
        r"^(?:открой|запусти|зайди\s+(?:в|на))\s+"
        r"(яндексе?|гугле?|озоне?|вайлдберриз|вб|ютубе?|гитхабе?|yandex|google|ozon|wildberries|youtube|github)"
        r"\s+и\s+(?:найди|поищи|посмотри|покажи)\s+(.+)$",
        low,
    )
    if compound_search:
        engine_raw = compound_search.group(1)
        query = compound_search.group(2).strip(" .!?")
        engine = _SEARCH_ENGINE_ALIASES.get(engine_raw, "yandex")
        return {
            "mode": "fast",
            "tool": "web_search",
            "args": {"engine": engine, "query": query},
            "reply_ru": f"Ищу «{query}» в {engine}.",
        }

    # Focus window by title: "переключись на 1С" / "покажи окно Excel"
    focus_match = re.match(
        r"^(?:переключись\s+на|перейди\s+(?:в|на)|покажи\s+окно|активируй\s+окно)\s+(.+)$",
        low,
    )
    if focus_match:
        target = focus_match.group(1).strip(" .!?")
        if target:
            return {
                "mode": "fast",
                "tool": "focus_window",
                "args": {"title": target},
                "reply_ru": f"Переключаюсь на окно «{target}».",
            }

    # Open app: "открой калькулятор" / "запусти телеграм"
    open_match = re.match(r"^(?:открой|запусти|включи|open|launch)\s+(.+)$", low)
    if open_match:
        target = open_match.group(1).strip(" .!?")
        if target.startswith(("http://", "https://")) or ("." in target and " " not in target):
            return {
                "mode": "fast",
                "tool": "open_url",
                "args": {"url": target},
                "reply_ru": f"Открываю ссылку {target}.",
            }
        try:
            canonical, _ = resolve_app_command(target)
            return {
                "mode": "fast",
                "tool": "open_app",
                "args": {"app": canonical},
                "reply_ru": f"Открываю «{canonical}».",
            }
        except ValueError:
            pass

    # Web search: "найди на озоне кофеварку" / "найди механическую клавиатуру на озоне" / "поищи ..."
    search_suffix = re.match(
        r"^(?:найди|поищи|загугли|погугли|search)\s+(.+?)\s+(?:в|на)\s+"
        r"(яндексе?|гугле?|озоне?|вайлдберриз|вб|ютубе?|гитхабе?|yandex|google|ozon|wildberries|youtube|github)[.!?]*$",
        low,
    )
    if search_suffix:
        query = search_suffix.group(1).strip(" .!?")
        engine = _SEARCH_ENGINE_ALIASES.get(search_suffix.group(2), "yandex")
        return {
            "mode": "fast",
            "tool": "web_search",
            "args": {"engine": engine, "query": query},
            "reply_ru": f"Ищу «{query}» в {engine}.",
        }

    search_match = re.match(
        r"^(?:найди|поищи|загугли|погугли|search)\s+(?:(?:в|на)\s+(яндексе?|гугле?|озоне?|вайлдберриз|вб|ютубе?|гитхабе?|yandex|google|ozon|wildberries|youtube|github)\s+)?(.+)$",
        low,
    )
    if search_match:
        engine_raw = search_match.group(1) or ("google" if low.startswith(("загугли", "погугли")) else "yandex")
        query = search_match.group(2).strip(" .!?")
        engine = _SEARCH_ENGINE_ALIASES.get(engine_raw, "yandex")
        return {
            "mode": "fast",
            "tool": "web_search",
            "args": {"engine": engine, "query": query},
            "reply_ru": f"Ищу «{query}» в {engine}.",
        }

    # Type text: "напечатай Привет, мир!"
    type_match = re.match(r"^(?:напечатай|введи|напиши)\s+(.+)$", raw, flags=re.IGNORECASE)
    if type_match:
        text = type_match.group(1).strip()
        return {
            "mode": "fast",
            "tool": "type_text",
            "args": {"text": text, "method": "sendinput"},
            "reply_ru": "Печатаю текст на русском.",
        }

    # Media / window quick commands
    for phrase, media_cmd in (("тише", "volume_down"), ("громче", "volume_up"), ("пауза", "play_pause"), ("без звука", "mute")):
        if phrase in low:
            return {
                "mode": "fast",
                "tool": "media_control",
                "args": {"command": media_cmd},
                "reply_ru": f"Выполняю медиа-команду: {phrase}.",
            }
    if "сверни все" in low or "рабочий стол" in low:
        return {
            "mode": "fast",
            "tool": "window_control",
            "args": {"action": "minimize_all"},
            "reply_ru": "Сворачиваю все окна.",
        }

    return None
