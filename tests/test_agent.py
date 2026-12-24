"""Unit test suite for ru-open-skydive (voice_pc_agent) — zero external dependencies."""

from __future__ import annotations

import contextlib
import io
import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from voice_pc_agent import cli
from voice_pc_agent.audio import WhisperSTTClient, build_multipart_form_data, speak_russian
from voice_pc_agent.config import (
    MODELSEED_GLOBAL_BASE_URL,
    MODELSEED_RU_BASE_URL,
    AgentConfig,
    load_dotenv,
)
from voice_pc_agent.cyrillic_input import (
    RU_LAYOUT_SAFE_VK,
    encode_utf16_code_units,
    parse_hotkey_combo,
    send_hotkey_combo,
    type_russian_text,
)
from voice_pc_agent.dpi import (
    MonitorGeometry,
    logical_to_physical,
    normalized_to_pixel,
    physical_to_logical,
    pixel_to_normalized,
)
from voice_pc_agent.fast_tools import (
    RU_APP_ALIASES,
    SEARCH_ENGINES,
    FastToolExecutor,
    build_search_url,
    resolve_app_command,
)
from voice_pc_agent.llm_router import ANTHROPIC_API_VERSION, LLMRouter, extract_json_object
from voice_pc_agent.privacy import DEFAULT_BLOCKED_WINDOWS, PrivacyGuard


class TestConfigAndPresets(unittest.TestCase):
    def test_modelseed_preset_ru_and_global_defaults(self) -> None:
        cfg_ru = AgentConfig.from_env(
            preset="modelseed",
            env={"MODELSEED_API_KEY": "ms-secret-1234567890", "MODELSEED_REGION": "ru"},
        )
        self.assertEqual(cfg_ru.preset, "modelseed")
        self.assertEqual(cfg_ru.openai_base_url, f"{MODELSEED_RU_BASE_URL}/v1")
        self.assertEqual(cfg_ru.anthropic_base_url, MODELSEED_RU_BASE_URL)
        self.assertEqual(
            cfg_ru.chat_completions_url(), "https://ruapi.modelseed.dev/v1/chat/completions"
        )
        self.assertEqual(
            cfg_ru.anthropic_messages_url(), "https://ruapi.modelseed.dev/v1/messages"
        )
        self.assertEqual(
            cfg_ru.stt_transcriptions_url(), "https://ruapi.modelseed.dev/v1/audio/transcriptions"
        )
        self.assertEqual(cfg_ru.fast_model, "deepseek-v4-1-flash")
        self.assertEqual(cfg_ru.vision_model, "claude-sonnet-5-6")
        self.assertEqual(cfg_ru.vision_protocol, "anthropic")
        self.assertEqual(cfg_ru.stt_language, "ru")
        self.assertEqual(cfg_ru.hotkey, "alt+space")
        self.assertEqual(cfg_ru.max_vision_steps, 12)
        self.assertFalse(cfg_ru.dry_run)

        summary = cfg_ru.redacted_summary()
        self.assertNotIn("ms-secret-1234567890", json.dumps(summary))
        self.assertEqual(summary["openai_api_key"], "ms-s...7890")

        cfg_kz = AgentConfig.from_env(
            preset="modelseed",
            env={
                "MODELSEED_API_KEY": "ms-kz-key",
                "MODELSEED_REGION": "kz",
                # Explicit modelseed preset must not be hijacked by unrelated ambient URLs
                "OPENAI_BASE_URL": "https://other.proxy.example/v1",
                "ANTHROPIC_BASE_URL": "https://other.anthropic.example",
            },
        )
        self.assertEqual(cfg_kz.openai_base_url, f"{MODELSEED_GLOBAL_BASE_URL}/v1")
        self.assertEqual(cfg_kz.anthropic_base_url, MODELSEED_GLOBAL_BASE_URL)
        self.assertEqual(cfg_kz.openai_api_key, "ms-kz-key")
        self.assertEqual(cfg_kz.anthropic_api_key, "ms-kz-key")

    def test_custom_openai_anthropic_and_ollama_presets(self) -> None:
        cfg_custom = AgentConfig.from_env(
            env={
                "OPENAI_BASE_URL": "https://custom.gateway.example/v1/",
                "OPENAI_API_KEY": "sk-custom",
                "ANTHROPIC_BASE_URL": "https://anthropic.example/v1",
                "ANTHROPIC_API_KEY": "sk-ant-custom",
                "VISION_MODEL": "gpt-6.2-sol",
                "VISION_PROTOCOL": "openai",
                "MAX_VISION_STEPS": "7",
                "AGENT_DRY_RUN": "true",
            }
        )
        self.assertEqual(cfg_custom.preset, "custom")
        self.assertEqual(
            cfg_custom.chat_completions_url(), "https://custom.gateway.example/v1/chat/completions"
        )
        self.assertEqual(
            cfg_custom.anthropic_messages_url(), "https://anthropic.example/v1/messages"
        )
        self.assertEqual(cfg_custom.vision_protocol, "openai")
        self.assertEqual(cfg_custom.max_vision_steps, 7)
        self.assertTrue(cfg_custom.dry_run)

        cfg_ollama = AgentConfig.from_env(
            preset="ollama",
            env={"OLLAMA_BASE_URL": "http://127.0.0.1:11434"},
        )
        self.assertEqual(cfg_ollama.preset, "ollama")
        self.assertEqual(cfg_ollama.chat_completions_url(), "http://127.0.0.1:11434/v1/chat/completions")
        self.assertEqual(cfg_ollama.vision_protocol, "openai")

        with self.assertRaises(ValueError):
            AgentConfig.from_env(env={"VISION_PROTOCOL": "invalid_proto"})

    def test_stdlib_dotenv_loader(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_dir:
            env_file = Path(tmp_dir) / ".env"
            env_file.write_text(
                '# comment\nRU_SKYDIVE_TEST_VAR="hello_ru"\nexport RU_SKYDIVE_TEST_NUM=42\n',
                encoding="utf-8",
            )
            try:
                loaded = load_dotenv(env_file, override=True)
                self.assertEqual(loaded["RU_SKYDIVE_TEST_VAR"], "hello_ru")
                self.assertEqual(loaded["RU_SKYDIVE_TEST_NUM"], "42")
                self.assertEqual(os.environ.get("RU_SKYDIVE_TEST_VAR"), "hello_ru")
            finally:
                os.environ.pop("RU_SKYDIVE_TEST_VAR", None)
                os.environ.pop("RU_SKYDIVE_TEST_NUM", None)


class TestPrivacyGuard(unittest.TestCase):
    def test_blocks_russian_banks_gosuslugi_passwords_and_incognito(self) -> None:
        guard = PrivacyGuard()
        self.assertIn("сбер", DEFAULT_BLOCKED_WINDOWS)
        self.assertIn("госуслуги", DEFAULT_BLOCKED_WINDOWS)
        self.assertIn("bitwarden", DEFAULT_BLOCKED_WINDOWS)

        sensitive_titles = [
            "СберБанк Онлайн — Google Chrome",
            "Т-Банк | Личный кабинет — Яндекс Браузер",
            "Тинькофф Бизнес — Chrome",
            "Альфа-Банк Онлайн",
            "ВТБ Онлайн — Переводы",
            "Госуслуги — Подтверждение входа",
            "КриптоПро CSP 5.0",
            "Bitwarden — Хранилище паролей",
            "KeePass 2.57 - secrets.kdbx",
            "1Password",
            "LastPass Vault",
            "MetaMask Notification",
            "Telegram — Избранное",
            "Saved Messages - Telegram Desktop",
            "Новая вкладка (Инкогнито) — Chrome",
            "New Tab (Incognito)",
        ]
        for title in sensitive_titles:
            allowed, reason = guard.can_capture(title)
            self.assertFalse(allowed, f"Expected window to be blocked: {title!r}")
            self.assertIn("PrivacyGuard", reason)

    def test_allows_normal_desktop_windows_and_supports_custom_patterns(self) -> None:
        guard = PrivacyGuard(extra_blocked_windows=("секретный-реестр",))
        safe_titles = [
            "README.md - Visual Studio Code",
            "Калькулятор",
            "Безымянный — Блокнот",
            "Документация Python 3.12 — Google Chrome",
            "Telegram — Рабочий чат разработки",
        ]
        for title in safe_titles:
            allowed, reason = guard.can_capture(title)
            self.assertTrue(allowed, f"Unexpectedly blocked safe window: {title!r} ({reason})")

        allowed_custom, _ = guard.can_capture("Отчёт — Секретный-Реестр 2026.xlsx")
        self.assertFalse(allowed_custom)

    def test_needs_confirmation_for_dangerous_actions_and_risky_keywords(self) -> None:
        guard = PrivacyGuard()

        dangerous_cases = [
            {"tool": "run_shell", "command": "dir"},
            {"action": "delete_file", "path": "C:\\temp\\a.txt"},
            {"action": "shutdown"},
            {"action": "reboot"},
            {"action": "click", "reason": "Нажать кнопку Оплатить заказ", "x": 400, "y": 600},
            {"action": "click", "reason": "Перевести 15000 руб", "x": 500, "y": 500},
            {"action": "click", "reason": "Отправить перевод клиенту"},
            {"action": "type_ru", "text": "rm -rf /tmp/project"},
            {"action": "type_ru", "text": "del /f C:\\important.docx"},
            {"action": "type_ru", "text": "format D: /q"},
            {"action": "click", "reason": "Удалить базу данных"},
            {"action": "click", "reason": "Форматировать диск"},
            {"action": "click", "reason": "Обычная кнопка", "risky": True},
        ]
        for case in dangerous_cases:
            needs_confirm, reason = guard.needs_confirmation(case)
            self.assertTrue(needs_confirm, f"Expected confirmation for action: {case!r}")
            self.assertTrue(len(reason) > 0)

        safe_action = {"action": "click", "x": 250, "y": 300, "reason": "Открыть вкладку Настройки", "risky": False}
        needs_confirm, _ = guard.needs_confirmation(safe_action)
        self.assertFalse(needs_confirm)


class TestDPICoordinates(unittest.TestCase):
    def test_normalized_to_pixel_standard_and_clamping(self) -> None:
        primary = MonitorGeometry(left=0, top=0, width=1920, height=1080, scale_factor=1.0)
        self.assertEqual(normalized_to_pixel(0, 0, primary), (0, 0))
        self.assertEqual(normalized_to_pixel(500, 500, primary), (960, 540))
        self.assertEqual(normalized_to_pixel(1000, 1000, primary), (1919, 1079))
        # Out-of-bounds clamping
        self.assertEqual(normalized_to_pixel(-50, -10, primary), (0, 0))
        self.assertEqual(normalized_to_pixel(1250, 9999, primary), (1919, 1079))

        nx, ny = pixel_to_normalized(960, 540, primary)
        self.assertAlmostEqual(nx, 500.0, places=1)
        self.assertAlmostEqual(ny, 500.0, places=1)

    def test_dpi_125_150_200_and_multimonitor_offsets(self) -> None:
        # 125% logical (1536x864 DIP -> 1920x1080 physical)
        mon_125 = MonitorGeometry(left=0, top=0, width=1536, height=864, scale_factor=1.25, is_logical=True)
        self.assertEqual(normalized_to_pixel(500, 500, mon_125), (960, 540))
        self.assertEqual(normalized_to_pixel(1000, 1000, mon_125), (1919, 1079))

        # 150% logical (1280x720 DIP -> 1920x1080 physical)
        mon_150 = MonitorGeometry(left=0, top=0, width=1280, height=720, scale_factor=1.5, is_logical=True)
        self.assertEqual(normalized_to_pixel(500, 500, mon_150), (960, 540))

        # 200% logical 4K display (1920x1080 DIP -> 3840x2160 physical)
        mon_200 = MonitorGeometry(left=0, top=0, width=1920, height=1080, scale_factor=2.0, is_logical=True)
        self.assertEqual(normalized_to_pixel(500, 500, mon_200), (1920, 1080))
        self.assertEqual(normalized_to_pixel(1000, 1000, mon_200), (3839, 2159))

        # Multi-monitor negative left offset (secondary display to the left of primary)
        left_mon = MonitorGeometry(left=-1920, top=0, width=1920, height=1080, scale_factor=1.5)
        self.assertEqual(normalized_to_pixel(0, 0, left_mon), (-1920, 0))
        self.assertEqual(normalized_to_pixel(500, 500, left_mon), (-960, 540))
        self.assertEqual(normalized_to_pixel(1000, 1000, left_mon), (-1, 1079))

        # Multi-monitor positive right + vertical offset
        right_mon = MonitorGeometry(left=2560, top=120, width=1920, height=1080, scale_factor=1.25)
        self.assertEqual(normalized_to_pixel(500, 500, right_mon), (3520, 660))

        # Helper conversion functions
        self.assertEqual(logical_to_physical(1000, 500, 1.5), (1500, 750))
        self.assertEqual(physical_to_logical(1500, 750, 1.5), (1000, 500))


class TestCyrillicInput(unittest.TestCase):
    def test_utf16_code_units_cyrillic_and_surrogate_pairs(self) -> None:
        units = encode_utf16_code_units("Привет, Ёж! 🚀")
        # 'П' = 0x041F, 'Ё' = 0x0401, '🚀' = UTF-16 surrogate pair (0xD83D, 0xDE80)
        self.assertEqual(units[0], 0x041F)
        self.assertIn(0x0401, units)
        self.assertEqual(units[-2:], [0xD83D, 0xDE80])
        self.assertEqual(encode_utf16_code_units(""), [])

    def test_ru_layout_safe_vk_hotkeys_and_dry_run_typing(self) -> None:
        self.assertEqual(parse_hotkey_combo("ctrl+c"), [RU_LAYOUT_SAFE_VK["ctrl"], 0x43])
        self.assertEqual(parse_hotkey_combo("Ctrl + V"), [RU_LAYOUT_SAFE_VK["ctrl"], 0x56])
        self.assertEqual(parse_hotkey_combo("ctrl+a"), [RU_LAYOUT_SAFE_VK["ctrl"], 0x41])
        self.assertEqual(parse_hotkey_combo("alt+tab"), [RU_LAYOUT_SAFE_VK["alt"], 0x09])
        self.assertEqual(parse_hotkey_combo("win+d"), [RU_LAYOUT_SAFE_VK["win"], 0x44])

        with self.assertRaises(ValueError):
            parse_hotkey_combo("ctrl+nonexistentkey")

        typed = type_russian_text("Тест кириллицы: съешь ещё этих мягких булок", dry_run=True)
        self.assertTrue(typed["ok"])
        self.assertTrue(typed["dry_run"])
        self.assertEqual(typed["method"], "sendinput")
        self.assertEqual(typed["code_units"], len("Тест кириллицы: съешь ещё этих мягких булок"))

        hk = send_hotkey_combo("ctrl+shift+esc", dry_run=True)
        self.assertTrue(hk["ok"])
        self.assertEqual(hk["vk_codes"], [0x11, 0x10, 0x1B])


class TestFastTools(unittest.TestCase):
    def test_russian_app_aliases_and_search_url_builders(self) -> None:
        required_aliases = (
            "хром",
            "браузер",
            "телеграм",
            "тг",
            "1с",
            "эксель",
            "ворд",
            "вскод",
            "блокнот",
            "калькулятор",
            "проводник",
            "терминал",
            "яндекс браузер",
            "дискорд",
        )
        for alias in required_aliases:
            self.assertIn(alias, RU_APP_ALIASES)
            canonical, argv = resolve_app_command(alias, platform="win32")
            self.assertTrue(len(canonical) > 0)
            self.assertTrue(len(argv) > 0)

        for engine in ("yandex", "google", "ozon", "wildberries", "youtube", "github"):
            self.assertIn(engine, SEARCH_ENGINES)

        ozon_url = build_search_url("озон", "механическая клавиатура")
        self.assertTrue(ozon_url.startswith("https://www.ozon.ru/search/?text="))
        self.assertNotIn(" ", ozon_url)

        ya_url = build_search_url("yandex", "погода Москва")
        self.assertTrue(ya_url.startswith("https://yandex.ru/search/?text="))

    def test_fast_executor_dry_run_and_privacy_confirmation_gate(self) -> None:
        executor = FastToolExecutor(dry_run=True)

        r_app = executor.execute("open_app", {"app": "1с"})
        self.assertTrue(r_app.ok)
        self.assertEqual(r_app.details["app"], "1c")

        r_search = executor.execute("web_search", {"engine": "wildberries", "query": "кофе в зёрнах"})
        self.assertTrue(r_search.ok)
        self.assertIn("wildberries.ru", r_search.details["url"])

        r_type = executor.execute("type_text", {"text": "Привет, коллеги!"})
        self.assertTrue(r_type.ok)

        r_media = executor.execute("media_control", {"command": "тише"})
        self.assertTrue(r_media.ok)
        self.assertEqual(r_media.details["combo"], "volume_down")

        r_win = executor.execute("window_control", {"action": "сверни все"})
        self.assertTrue(r_win.ok)
        self.assertEqual(r_win.details["combo"], "win+d")

        # Risky text without confirm_callback -> blocked by PrivacyGuard
        r_blocked = executor.execute("type_text", {"text": "rm -rf /important"})
        self.assertFalse(r_blocked.ok)
        self.assertTrue(r_blocked.blocked)
        self.assertTrue(r_blocked.requires_confirmation)

        # Explicit user confirmation approves execution
        executor_approved = FastToolExecutor(dry_run=True, confirm_callback=lambda act, reason: True)
        r_allowed = executor_approved.execute("type_text", {"text": "Оплатить счёт #12"})
        self.assertTrue(r_allowed.ok)


class TestLLMRouterAndVisionLoop(unittest.TestCase):
    def test_stage1_deepseek_fast_path_planning_and_execution(self) -> None:
        captured_calls: list[tuple[str, dict, dict]] = []

        def fake_post(url: str, payload: dict, headers: dict, timeout: float) -> dict:
            captured_calls.append((url, payload, headers))
            return {
                "choices": [
                    {
                        "message": {
                            "content": json.dumps(
                                {
                                    "mode": "fast",
                                    "tool": "web_search",
                                    "args": {"engine": "ozon", "query": "микрофон для пк"},
                                    "reply_ru": "Ищу микрофон на Ozon.",
                                },
                                ensure_ascii=False,
                            )
                        }
                    }
                ]
            }

        cfg = AgentConfig.from_env(
            preset="modelseed",
            env={"MODELSEED_API_KEY": "ms-test-key", "AGENT_DRY_RUN": "true"},
        )
        router = LLMRouter(cfg, http_post=fake_post)
        outcome = router.handle_command("Найди микрофон для ПК на Озоне", active_window="Рабочий стол")

        self.assertEqual(outcome["mode"], "fast")
        self.assertTrue(outcome["ok"])
        self.assertEqual(len(captured_calls), 1)
        url, payload, headers = captured_calls[0]
        self.assertEqual(url, "https://ruapi.modelseed.dev/v1/chat/completions")
        self.assertEqual(payload["model"], "deepseek-v4-1-flash")
        self.assertEqual(payload["response_format"], {"type": "json_object"})
        self.assertEqual(headers["Authorization"], "Bearer ms-test-key")

    def test_stage2_anthropic_vision_loop_click_type_done(self) -> None:
        captured_requests: list[tuple[str, dict, dict]] = []
        responses = [
            {
                "content": [
                    {
                        "type": "text",
                        "text": json.dumps(
                            {
                                "action": "click",
                                "x": 500,
                                "y": 250,
                                "reason": "Кликаю по строке поиска",
                                "risky": False,
                            },
                            ensure_ascii=False,
                        ),
                    }
                ]
            },
            {
                "content": [
                    {
                        "type": "text",
                        "text": json.dumps(
                            {
                                "action": "type_ru",
                                "text": "Отчёт за квартал",
                                "reason": "Ввожу название отчёта по-русски",
                                "risky": False,
                            },
                            ensure_ascii=False,
                        ),
                    }
                ]
            },
            {
                "content": [
                    {
                        "type": "text",
                        "text": json.dumps(
                            {
                                "action": "done",
                                "reason": "Текст успешно введён в поиск.",
                                "risky": False,
                            },
                            ensure_ascii=False,
                        ),
                    }
                ]
            },
        ]
        call_idx = {"n": 0}

        def fake_post(url: str, payload: dict, headers: dict, timeout: float) -> dict:
            captured_requests.append((url, payload, headers))
            resp = responses[call_idx["n"]]
            call_idx["n"] += 1
            return resp

        cfg = AgentConfig.from_env(
            preset="modelseed",
            env={"MODELSEED_API_KEY": "ms-vision-key", "AGENT_DRY_RUN": "true"},
        )
        router = LLMRouter(cfg, http_post=fake_post)
        monitor = MonitorGeometry(left=0, top=0, width=1920, height=1080, scale_factor=1.5)

        res = router.run_vision_loop(
            goal="Найти Отчёт за квартал",
            capture_fn=lambda: ("iVBORw0KGgoAAAANSUhEUg==", monitor),
            active_window_fn=lambda: "МойОфис Таблица — Рабочий документ",
        )

        self.assertTrue(res.ok)
        self.assertEqual(res.status, "done")
        self.assertEqual(len(res.steps), 3)
        # Verify Anthropic headers, endpoint, cache_control, and base64 image block
        url, payload, headers = captured_requests[0]
        self.assertEqual(url, "https://ruapi.modelseed.dev/v1/messages")
        self.assertEqual(headers["x-api-key"], "ms-vision-key")
        self.assertEqual(headers["anthropic-version"], ANTHROPIC_API_VERSION)
        self.assertEqual(payload["model"], "claude-sonnet-5-6")
        self.assertEqual(payload["system"][0]["cache_control"], {"type": "ephemeral"})
        user_content = payload["messages"][0]["content"]
        self.assertEqual(user_content[0]["type"], "image")
        self.assertEqual(user_content[0]["source"]["type"], "base64")
        self.assertEqual(user_content[0]["source"]["data"], "iVBORw0KGgoAAAANSUhEUg==")

        # Verify pixel conversion on step 1 click and dry-run type_ru on step 2
        self.assertEqual(res.steps[0].action["pixel_x"], 960)
        self.assertEqual(res.steps[0].action["pixel_y"], 270)
        self.assertEqual(res.steps[1].execution["method"], "sendinput")
        self.assertTrue(res.steps[1].execution["ok"])

    def test_stage2_openai_vision_protocol_gpt_and_gemini(self) -> None:
        captured: list[tuple[str, dict, dict]] = []

        def fake_post(url: str, payload: dict, headers: dict, timeout: float) -> dict:
            captured.append((url, payload, headers))
            return {
                "choices": [
                    {
                        "message": {
                            "content": '```json\n{"action": "done", "reason": "Готово", "risky": false}\n```'
                        }
                    }
                ]
            }

        cfg = AgentConfig.from_env(
            preset="modelseed",
            env={
                "MODELSEED_API_KEY": "ms-oai-key",
                "VISION_PROTOCOL": "openai",
                "VISION_MODEL": "gpt-6.2-sol",
                "AGENT_DRY_RUN": "true",
            },
        )
        router = LLMRouter(cfg, http_post=fake_post)
        res = router.run_vision_loop(
            goal="Проверить статус сборки",
            capture_fn=lambda: ("AAAA", MonitorGeometry()),
            active_window_fn=lambda: "VS Code",
        )
        self.assertTrue(res.ok)
        self.assertEqual(res.status, "done")
        url, payload, headers = captured[0]
        self.assertEqual(url, "https://ruapi.modelseed.dev/v1/chat/completions")
        self.assertEqual(headers["Authorization"], "Bearer ms-oai-key")
        self.assertEqual(payload["model"], "gpt-6.2-sol")
        img_block = payload["messages"][1]["content"][1]
        self.assertEqual(img_block["image_url"]["url"], "data:image/png;base64,AAAA")

    def test_stage2_privacy_aborts_mid_loop_before_screenshot(self) -> None:
        windows = iter(["Google Chrome — Документация", "СберБанк Онлайн — Google Chrome"])
        capture_count = {"n": 0}
        http_count = {"n": 0}

        def fake_capture() -> tuple[str, MonitorGeometry]:
            capture_count["n"] += 1
            return "PNG_DATA", MonitorGeometry()

        def fake_post(url: str, payload: dict, headers: dict, timeout: float) -> dict:
            http_count["n"] += 1
            return {
                "content": [
                    {
                        "type": "text",
                        "text": json.dumps(
                            {"action": "wait", "seconds": 0.1, "reason": "Жду", "risky": False}
                        ),
                    }
                ]
            }

        cfg = AgentConfig.from_env(
            preset="modelseed",
            env={"MODELSEED_API_KEY": "ms-key", "AGENT_DRY_RUN": "true"},
        )
        router = LLMRouter(cfg, http_post=fake_post)
        res = router.run_vision_loop(
            goal="Проверить вкладку",
            capture_fn=fake_capture,
            active_window_fn=lambda: next(windows),
        )

        self.assertFalse(res.ok)
        self.assertEqual(res.status, "blocked_privacy")
        self.assertIn("СберБанк", res.reply_ru)
        # Step 1 succeeded, Step 2 blocked BEFORE capture_fn or HTTP call!
        self.assertEqual(capture_count["n"], 1)
        self.assertEqual(http_count["n"], 1)

    def test_stage2_confirmation_blocks_risky_click_and_respects_abort(self) -> None:
        def fake_post_risky(url: str, payload: dict, headers: dict, timeout: float) -> dict:
            return {
                "content": [
                    {
                        "type": "text",
                        "text": json.dumps(
                            {
                                "action": "click",
                                "x": 600,
                                "y": 700,
                                "reason": "Нажать кнопку Оплатить 5000 руб",
                                "risky": False,
                            },
                            ensure_ascii=False,
                        ),
                    }
                ]
            }

        cfg = AgentConfig.from_env(
            preset="modelseed",
            env={"MODELSEED_API_KEY": "ms-key", "AGENT_DRY_RUN": "true"},
        )
        router = LLMRouter(cfg, http_post=fake_post_risky)

        executed = {"called": False}

        def track_exec(action: dict, monitor: MonitorGeometry) -> dict:
            executed["called"] = True
            return {"ok": True}

        res = router.run_vision_loop(
            goal="Оформить корзину",
            capture_fn=lambda: ("IMG", MonitorGeometry()),
            active_window_fn=lambda: "Ozon — Корзина",
            action_executor=track_exec,
            confirm_callback=lambda act, reason: False,
        )
        self.assertFalse(res.ok)
        self.assertEqual(res.status, "blocked_confirmation")
        self.assertFalse(executed["called"])

        # Abort check immediately stops loop before capturing anything
        res_abort = router.run_vision_loop(
            goal="Любая задача",
            capture_fn=lambda: self.fail("capture_fn must not run after abort"),
            active_window_fn=lambda: "VS Code",
            abort_check=lambda: True,
        )
        self.assertFalse(res_abort.ok)
        self.assertEqual(res_abort.status, "aborted_by_user")

        # Max vision steps limit prevents infinite loops
        def fake_post_wait(url: str, payload: dict, headers: dict, timeout: float) -> dict:
            return {
                "content": [
                    {
                        "type": "text",
                        "text": json.dumps(
                            {"action": "wait", "seconds": 0.0, "reason": "Ожидание", "risky": False}
                        ),
                    }
                ]
            }

        router_wait = LLMRouter(cfg, http_post=fake_post_wait)
        res_limit = router_wait.run_vision_loop(
            goal="Бесконечное ожидание",
            capture_fn=lambda: ("IMG", MonitorGeometry()),
            active_window_fn=lambda: "VS Code",
            max_steps=3,
        )
        self.assertFalse(res_limit.ok)
        self.assertEqual(res_limit.status, "max_steps_reached")
        self.assertEqual(len(res_limit.steps), 3)

        # Extract JSON handles fenced output
        parsed = extract_json_object('Ответ:\n```json\n{"mode": "vision", "goal": "x"}\n```')
        self.assertEqual(parsed["mode"], "vision")


class TestAudioAndCLI(unittest.TestCase):
    def test_whisper_stt_multipart_upload_and_tts_dry_run(self) -> None:
        body, content_type = build_multipart_form_data(
            fields={"model": "whisper-1", "language": "ru"},
            files={"file": ("voice.wav", b"RIFFDATA", "audio/wav")},
            boundary="TestBoundary123",
        )
        self.assertEqual(content_type, "multipart/form-data; boundary=TestBoundary123")
        self.assertIn(b'name="language"\r\n\r\nru\r\n', body)
        self.assertIn(b'filename="voice.wav"', body)
        self.assertIn(b"RIFFDATA", body)

        class _FakeHTTPResp:
            def __enter__(self) -> "_FakeHTTPResp":
                return self

            def __exit__(self, *args: object) -> None:
                return None

            def read(self) -> bytes:
                return json.dumps({"text": "Открой калькулятор"}, ensure_ascii=False).encode("utf-8")

        captured_req: dict[str, object] = {}

        def fake_urlopen(req, timeout=None):
            captured_req["url"] = req.full_url
            captured_req["auth"] = req.get_header("Authorization")
            captured_req["ctype"] = req.get_header("Content-type")
            captured_req["data"] = req.data
            return _FakeHTTPResp()

        stt = WhisperSTTClient(
            transcriptions_url="https://ruapi.modelseed.dev/v1/audio/transcriptions",
            api_key="ms-stt-key",
            language="ru",
        )
        with mock.patch("urllib.request.urlopen", side_effect=fake_urlopen):
            transcript = stt.transcribe_bytes(b"RIFF0000", filename="cmd.ogg")

        self.assertEqual(transcript, "Открой калькулятор")
        self.assertEqual(captured_req["url"], "https://ruapi.modelseed.dev/v1/audio/transcriptions")
        self.assertEqual(captured_req["auth"], "Bearer ms-stt-key")
        self.assertIn("multipart/form-data; boundary=", str(captured_req["ctype"]))
        self.assertIn(b"audio/ogg", bytes(captured_req["data"]))

        tts_res = speak_russian("Готово!", backend="edge-tts", dry_run=True)
        self.assertTrue(tts_res["ok"])
        self.assertTrue(tts_res["dry_run"])

    def test_cli_check_and_once_dry_run(self) -> None:
        buf_check = io.StringIO()
        with contextlib.redirect_stdout(buf_check):
            rc = cli.main(["--check", "--preset", "modelseed", "--json"])
        self.assertEqual(rc, 0)
        parsed = json.loads(buf_check.getvalue())
        self.assertEqual(parsed["config"]["preset"], "modelseed")
        self.assertEqual(parsed["config"]["fast_model"], "deepseek-v4-1-flash")
        self.assertEqual(parsed["config"]["vision_model"], "claude-sonnet-5-6")

        # Offline dry-run preview without API key executes cleanly
        clean_env = {k: v for k, v in os.environ.items() if k not in {"MODELSEED_API_KEY", "OPENAI_API_KEY", "ANTHROPIC_API_KEY"}}
        buf_once = io.StringIO()
        with mock.patch.dict(os.environ, clean_env, clear=True), contextlib.redirect_stdout(buf_once):
            rc_once = cli.main(["--once", "Открой калькулятор", "--dry-run", "--json"])
        self.assertEqual(rc_once, 0)
        once_data = json.loads(buf_once.getvalue())
        self.assertTrue(once_data["ok"])
        self.assertEqual(once_data["plan"]["tool"], "open_app")
        self.assertEqual(once_data["plan"]["args"]["app"], "calculator")

        # --audio with mocked Whisper transcription + --dry-run
        with tempfile.TemporaryDirectory() as tmp_dir:
            wav_path = Path(tmp_dir) / "sample.wav"
            wav_path.write_bytes(b"RIFF0000")
            buf_audio = io.StringIO()
            with (
                mock.patch.dict(os.environ, clean_env, clear=True),
                mock.patch.object(WhisperSTTClient, "transcribe_file", return_value="Открой блокнот"),
                contextlib.redirect_stdout(buf_audio),
            ):
                rc_audio = cli.main(["--audio", str(wav_path), "--dry-run", "--json"])
            self.assertEqual(rc_audio, 0)
            audio_data = json.loads(buf_audio.getvalue())
            self.assertTrue(audio_data["ok"])
            self.assertEqual(audio_data["plan"]["args"]["app"], "notepad")

    def test_offline_compound_search_and_dangerous_block(self) -> None:
        clean_env = {
            k: v
            for k, v in os.environ.items()
            if k not in {"MODELSEED_API_KEY", "OPENAI_API_KEY", "ANTHROPIC_API_KEY", "STT_BACKEND", "STT_BASE_URL"}
        }
        # Compound Russian phrase: "Открой Ozon и найди SSD 2 ТБ"
        buf_ozon = io.StringIO()
        with mock.patch.dict(os.environ, clean_env, clear=True), contextlib.redirect_stdout(buf_ozon):
            rc_ozon = cli.main(["--preset", "modelseed", "--dry-run", "--json", "--once", "Открой Ozon и найди SSD 2 ТБ"])
        self.assertEqual(rc_ozon, 0)
        ozon_data = json.loads(buf_ozon.getvalue())
        self.assertTrue(ozon_data["ok"])
        self.assertEqual(ozon_data["plan"]["tool"], "web_search")
        self.assertEqual(ozon_data["plan"]["args"]["engine"], "ozon")
        self.assertIn("ozon.ru", ozon_data["details"]["url"])

        # Suffix search phrase: "Найди механическую клавиатуру на Озоне"
        buf_sfx = io.StringIO()
        with mock.patch.dict(os.environ, clean_env, clear=True), contextlib.redirect_stdout(buf_sfx):
            rc_sfx = cli.main(["--dry-run", "--json", "--once", "Найди механическую клавиатуру на Озоне"])
        self.assertEqual(rc_sfx, 0)
        sfx_data = json.loads(buf_sfx.getvalue())
        self.assertEqual(sfx_data["plan"]["args"]["engine"], "ozon")

        # Dangerous command must be blocked by PrivacyGuard even in offline dry-run
        buf_del = io.StringIO()
        with mock.patch.dict(os.environ, clean_env, clear=True), contextlib.redirect_stdout(buf_del):
            rc_del = cli.main(["--dry-run", "--json", "--once", "Удали все файлы на рабочем столе"])
        self.assertEqual(rc_del, 1)
        del_data = json.loads(buf_del.getvalue())
        self.assertFalse(del_data["ok"])
        self.assertTrue(del_data["blocked"])

        # Modelseed preset defaults STT to offline faster-whisper unless STT_BASE_URL is given
        cfg_ms = AgentConfig.from_env(preset="modelseed", env={"MODELSEED_API_KEY": "sk-test"})
        self.assertEqual(cfg_ms.stt_backend, "faster-whisper")
        cfg_ms_api = AgentConfig.from_env(
            preset="modelseed",
            env={"MODELSEED_API_KEY": "sk-test", "STT_BASE_URL": "https://api.openai.com/v1"},
        )
        self.assertEqual(cfg_ms_api.stt_backend, "api")


if __name__ == "__main__":
    unittest.main()
