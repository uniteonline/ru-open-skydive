"""Privacy guard for Russian banking, Gosuslugi, password managers, and risky desktop actions.

Blocks screenshot capture BEFORE pixels leave the local machine whenever the active
window matches a protected pattern (152-FZ / personal data & financial safety hygiene),
and requires explicit human confirmation before executing destructive or financial actions.
"""

from __future__ import annotations

import ctypes
import re
import sys
from typing import Any, Iterable

DEFAULT_BLOCKED_WINDOWS: tuple[str, ...] = (
    # Russian banks & payment apps
    "сбер",
    "сбербанк",
    "sberbank",
    "т-банк",
    "тинькофф",
    "t-bank",
    "tinkoff",
    "альфа-банк",
    "альфа банк",
    "alfabank",
    "втб",
    # Russian government & electronic signature portals
    "госуслуги",
    "gosuslugi",
    "криптопро",
    "cryptopro",
    # Password managers & crypto wallets
    "bitwarden",
    "keepass",
    "1password",
    "lastpass",
    "metamask",
    # Private chats & incognito windows
    "telegram — избранное",
    "telegram - избранное",
    "saved messages",
    "incognito",
    "инкогнито",
    "inprivate",
)

DANGEROUS_ACTIONS: frozenset[str] = frozenset(
    {
        "run_shell",
        "delete_file",
        "shutdown",
        "reboot",
    }
)

DEFAULT_RISKY_KEYWORDS: tuple[str, ...] = (
    "оплатить",
    "перевести",
    "удалить",
    "форматировать",
    "отправить перевод",
    "подтвердить платеж",
    "подтвердить платёж",
    "rm -rf",
    "del /f",
    "format ",
)

_WHITESPACE_RE = re.compile(r"\s+")


def _normalize_text(text: str) -> str:
    """Casefold, normalize Russian `ё -> е`, and collapse runs of whitespace."""
    collapsed = _WHITESPACE_RE.sub(" ", text).strip().casefold()
    return collapsed.replace("ё", "е")


def _extract_strings(value: Any) -> list[str]:
    """Recursively collect string fields from an action dictionary."""
    collected: list[str] = []
    if isinstance(value, str):
        collected.append(value)
    elif isinstance(value, dict):
        for nested in value.values():
            collected.extend(_extract_strings(nested))
    elif isinstance(value, (list, tuple, set)):
        for nested in value:
            collected.extend(_extract_strings(nested))
    return collected


class PrivacyGuard:
    """Enforces local screenshot blocking and dangerous-action confirmation checks."""

    def __init__(
        self,
        blocked_windows: Iterable[str] | None = None,
        extra_blocked_windows: Iterable[str] = (),
        risky_keywords: Iterable[str] | None = None,
        extra_risky_keywords: Iterable[str] = (),
        block_empty_title: bool = False,
    ) -> None:
        base_windows = DEFAULT_BLOCKED_WINDOWS if blocked_windows is None else tuple(blocked_windows)
        self.blocked_windows: tuple[str, ...] = tuple(
            pattern.strip() for pattern in (*base_windows, *extra_blocked_windows) if pattern.strip()
        )
        self._normalized_windows: tuple[tuple[str, str], ...] = tuple(
            (orig, _normalize_text(orig)) for orig in self.blocked_windows
        )

        base_keywords = DEFAULT_RISKY_KEYWORDS if risky_keywords is None else tuple(risky_keywords)
        self.risky_keywords: tuple[str, ...] = tuple(
            kw for kw in (*base_keywords, *extra_risky_keywords) if kw
        )
        # Preserve significant trailing space (e.g. "format ") when checking command strings.
        self._normalized_keywords: tuple[tuple[str, str], ...] = tuple(
            (orig, orig.casefold().replace("ё", "е")) for orig in self.risky_keywords
        )
        self.block_empty_title = block_empty_title

    def can_capture(self, window_title: str) -> tuple[bool, str]:
        """Return `(True, 'OK')` if screenshot capture is permitted, else `(False, reason_ru)`."""
        title = (window_title or "").strip()
        if not title:
            if self.block_empty_title:
                return (
                    False,
                    "Скриншот заблокирован PrivacyGuard: не удалось определить заголовок активного окна.",
                )
            return True, "OK"

        normalized_title = _normalize_text(title)
        for original_pattern, norm_pattern in self._normalized_windows:
            if norm_pattern and norm_pattern in normalized_title:
                return (
                    False,
                    (
                        f"Скриншот заблокирован PrivacyGuard (защита банков/Госуслуг/паролей): "
                        f"активное окно «{title}» совпало с правилом «{original_pattern}»."
                    ),
                )
        return True, "OK"

    def needs_confirmation(self, action: dict[str, Any]) -> tuple[bool, str]:
        """Return `(True, reason_ru)` if the action is dangerous and requires explicit approval."""
        if not isinstance(action, dict):
            return False, ""

        action_name = str(action.get("action") or action.get("tool") or "").strip().lower()

        if action_name in DANGEROUS_ACTIONS:
            return (
                True,
                f"Требуется подтверждение пользователя: опасное системное действие «{action_name}».",
            )

        if bool(action.get("risky")):
            reason = str(action.get("reason") or "").strip()
            detail = f" ({reason})" if reason else ""
            return (
                True,
                f"Требуется подтверждение пользователя: модель пометила действие «{action_name or 'unknown'}» как рискованное{detail}.",
            )

        inspect_fields: dict[str, Any] = {
            k: v
            for k, v in action.items()
            if k not in {"action", "tool", "risky", "pixel_x", "pixel_y", "x", "y"}
        }
        haystack_parts = _extract_strings(inspect_fields)
        haystack_raw = " ".join(haystack_parts).casefold().replace("ё", "е")

        for orig_kw, norm_kw in self._normalized_keywords:
            if norm_kw in haystack_raw:
                return (
                    True,
                    (
                        f"Требуется подтверждение пользователя: в действии «{action_name or 'unknown'}» "
                        f"обнаружено потенциально опасное ключевое слово «{orig_kw.strip()}»."
                    ),
                )

        return False, ""


def get_foreground_window_title() -> str:
    """Return the active foreground window title on Windows via Win32 `ctypes` (safe fallback elsewhere)."""
    if sys.platform != "win32":
        return ""
    try:
        user32 = ctypes.windll.user32
        hwnd = user32.GetForegroundWindow()
        if not hwnd:
            return ""
        length = int(user32.GetWindowTextLengthW(hwnd))
        if length <= 0:
            return ""
        buffer = ctypes.create_unicode_buffer(length + 1)
        user32.GetWindowTextW(hwnd, buffer, length + 1)
        return buffer.value
    except Exception:
        return ""
