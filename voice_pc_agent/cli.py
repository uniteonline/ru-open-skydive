"""Command-line interface for ru-open-skydive (`python -m voice_pc_agent` / `ru-open-skydive`)."""

from __future__ import annotations

import argparse
import dataclasses
import importlib.util
import json
import os
import platform
import sys
import threading
from typing import Any

from voice_pc_agent.audio import (
    WhisperSTTClient,
    record_microphone_vad_wav,
    record_microphone_wav,
    speak_russian,
)
from voice_pc_agent.config import AgentConfig, load_dotenv
from voice_pc_agent.cua_backend import find_cua_driver_binary, get_cua_driver_version
from voice_pc_agent.cyrillic_input import show_native_confirm_dialog
from voice_pc_agent.dpi import enable_windows_dpi_awareness, get_primary_monitor
from voice_pc_agent.fast_tools import FastToolExecutor, try_local_fast_plan
from voice_pc_agent.hud import launch_skydive_hud
from voice_pc_agent.llm_router import LLMRouter, SessionMemory
from voice_pc_agent.overlay import DoubleEscMonitor
from voice_pc_agent.privacy import PrivacyGuard, get_foreground_window_title

OPTIONAL_PACKAGES: tuple[tuple[str, str], ...] = (
    ("mss", "Screen capture (Vision Stage 2)"),
    ("PIL", "Optional screenshot resizing (Pillow)"),
    ("pynput", "Global Push-to-Talk hotkey & Esc abort"),
    ("sounddevice", "Microphone recording"),
    ("faster_whisper", "Offline local Whisper STT"),
    ("edge_tts", "Russian neural TTS (ru-RU-DmitryNeural)"),
    ("pyttsx3", "Offline Windows SAPI TTS"),
)


def _configure_utf8_console() -> None:
    """Ensure Cyrillic output prints cleanly on Windows consoles (cp1251/cp866 safe)."""
    for stream in (sys.stdout, sys.stderr):
        reconfigure = getattr(stream, "reconfigure", None)
        if callable(reconfigure):
            try:
                reconfigure(encoding="utf-8", errors="replace")
            except Exception:
                pass


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="ru-open-skydive",
        description=(
            "ru-open-skydive (voice_pc_agent) — открытый русскоязычный голосовой + экранный "
            "агент для Windows/ПК (независимый MIT-проект Modelseed)."
        ),
    )
    parser.add_argument(
        "--preset",
        choices=("modelseed", "modelseed-global", "ollama", "custom"),
        default=None,
        help="Пресет API-провайдера (modelseed = ruapi.modelseed.dev без VPN в РФ).",
    )
    parser.add_argument(
        "--check",
        action="store_true",
        help="Проверить ОС, Python, активное окно, PrivacyGuard, DPI и настройки моделей.",
    )
    parser.add_argument(
        "--once",
        metavar="COMMAND",
        default=None,
        help="Выполнить одну текстовую/голосовую команду на русском языке.",
    )
    parser.add_argument(
        "--audio",
        metavar="PATH",
        default=None,
        help="Распознать аудиофайл (.wav/.ogg/.mp3) через Whisper STT и выполнить команду.",
    )
    parser.add_argument(
        "--hud",
        action="store_true",
        help="Запустить плавающую панель в стиле OpenAI Skydive (голос VAD, текст, подсветка кликов, защита банков).",
    )
    parser.add_argument(
        "--ask-screen",
        nargs="?",
        const="Объясни, что сейчас открыто на экране, и если есть ошибка — как её исправить.",
        default=None,
        metavar="QUESTION",
        help="Прочитать текущий экран и ответить на вопрос / разобрать ошибку на русском.",
    )
    parser.add_argument(
        "--guide",
        metavar="TARGET",
        default=None,
        help="Режим Guide («только показать»): подсветить элемент на экране без клика.",
    )
    parser.add_argument(
        "--listen",
        action="store_true",
        help="Запустить режим Push-to-Talk по горячей клавише (VAD автостоп, Esc — экстренная остановка).",
    )
    parser.add_argument(
        "--no-vad",
        action="store_true",
        help="Отключить автостоп по тишине (VAD) и записывать фиксированное время --record-seconds.",
    )
    parser.add_argument(
        "--no-overlay",
        action="store_true",
        help="Отключить визуальную подсветку кликов поверх экрана.",
    )
    parser.add_argument(
        "--backend",
        choices=("win32", "cua", "auto"),
        default=None,
        help="Движок экранных действий: win32 (по умолчанию), cua (фон без захвата мыши через cua-driver) или auto.",
    )
    parser.add_argument(
        "--cua-target",
        metavar="APP",
        default=None,
        help="Имя или заголовок фонового окна для --backend cua (например Excel, Chrome, Notepad).",
    )
    parser.add_argument(
        "--cua-driver-path",
        metavar="PATH",
        default=None,
        help="Явный путь к бинарнику cua-driver.exe (если не в PATH).",
    )
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="Безопасный режим без реальных кликов, ввода текста и запуска приложений.",
    )
    parser.add_argument(
        "--vision-protocol",
        choices=("anthropic", "openai"),
        default=None,
        help="Переопределить протокол Vision-модели (anthropic или openai).",
    )
    parser.add_argument("--fast-model", default=None, help="Переопределить модель Stage 1.")
    parser.add_argument("--vision-model", default=None, help="Переопределить модель Stage 2 Vision.")
    parser.add_argument(
        "--max-vision-steps",
        type=int,
        default=None,
        help="Максимум итераций экранного Vision-агента (по умолчанию 12).",
    )
    parser.add_argument("--hotkey", default=None, help="Горячая клавиша Push-to-Talk (по умолчанию alt+space).")
    parser.add_argument(
        "--record-seconds",
        type=float,
        default=5.0,
        help="Длительность записи микрофона в режиме --listen (секунд).",
    )
    parser.add_argument(
        "--speak",
        action="store_true",
        help="Озвучивать ответ агента на русском языке через настроенный TTS_BACKEND.",
    )
    parser.add_argument(
        "--json",
        action="store_true",
        dest="json_output",
        help="Выводить результат в формате JSON.",
    )
    return parser


def _build_effective_config(args: argparse.Namespace) -> AgentConfig:
    load_dotenv()
    effective_preset = args.preset
    if (
        effective_preset is None
        and getattr(args, "hud", False)
        and not os.environ.get("AGENT_PRESET", "").strip()
        and not os.environ.get("OPENAI_BASE_URL", "").strip()
        and not os.environ.get("ANTHROPIC_BASE_URL", "").strip()
        and not os.environ.get("OLLAMA_BASE_URL", "").strip()
    ):
        effective_preset = "modelseed"
    cfg = AgentConfig.from_env(preset=effective_preset)
    updates: dict[str, Any] = {}
    if args.dry_run:
        updates["dry_run"] = True
    if args.vision_protocol:
        updates["vision_protocol"] = args.vision_protocol
    if args.fast_model:
        updates["fast_model"] = args.fast_model
    if args.vision_model:
        updates["vision_model"] = args.vision_model
    if args.max_vision_steps is not None:
        updates["max_vision_steps"] = max(1, args.max_vision_steps)
    if args.hotkey:
        updates["hotkey"] = args.hotkey.strip().lower()
    if getattr(args, "no_vad", False):
        updates["vad_enabled"] = False
    if getattr(args, "no_overlay", False):
        updates["enable_overlay"] = False
    if getattr(args, "backend", None):
        updates["backend"] = args.backend
    if getattr(args, "cua_target", None):
        updates["cua_target_app"] = args.cua_target.strip()
    if getattr(args, "cua_driver_path", None):
        updates["cua_driver_path"] = args.cua_driver_path.strip()
    return dataclasses.replace(cfg, **updates) if updates else cfg


def _interactive_confirm(action: dict[str, Any], reason: str) -> bool:
    detail = json.dumps(action, ensure_ascii=False)
    # Prefer topmost native Win32 dialog so confirmations are never buried behind browsers/1C!
    native_res = show_native_confirm_dialog(
        "ru-open-skydive — Подтверждение безопасности",
        f"{reason}\n\nДетали действия:\n{detail}\n\nРазрешить выполнение?",
    )
    if native_res is not None:
        return native_res
    if not sys.stdin.isatty():
        return False
    print(f"\n[!] {reason}")
    print(f"    Детали действия: {detail}")
    answer = input("Подтвердить выполнение? [y/N]: ").strip().lower()
    return answer in {"y", "yes", "д", "да"}


def run_check(config: AgentConfig, *, json_output: bool = False) -> int:
    """Run local environment, PrivacyGuard, DPI, and endpoint diagnostics."""
    dpi_mode = enable_windows_dpi_awareness()
    monitor = get_primary_monitor()
    active_window = get_foreground_window_title()
    guard = PrivacyGuard(
        extra_blocked_windows=config.extra_blocked_windows,
        extra_risky_keywords=config.extra_risky_keywords,
    )
    can_capture, privacy_msg = guard.can_capture(active_window)

    optional_status = {
        pkg: (importlib.util.find_spec(pkg) is not None)
        for pkg, _ in OPTIONAL_PACKAGES
    }
    cua_bin = find_cua_driver_binary(config.cua_driver_path)
    cua_ver = get_cua_driver_version(cua_bin) if cua_bin else None

    report = {
        "os": f"{platform.system()} {platform.release()} ({sys.platform})",
        "python": platform.python_version(),
        "dpi_awareness": dpi_mode,
        "primary_monitor": {
            "left": monitor.left,
            "top": monitor.top,
            "width": monitor.width,
            "height": monitor.height,
            "scale_factor": monitor.scale_factor,
        },
        "active_window": active_window or "<unavailable/headless>",
        "privacy_can_capture": can_capture,
        "privacy_status": privacy_msg,
        "blocked_patterns_count": len(guard.blocked_windows),
        "cua_driver": {
            "installed": bool(cua_bin),
            "path": cua_bin or "",
            "version": cua_ver or "",
        },
        "config": config.redacted_summary(),
        "warnings": config.validate(),
        "optional_packages": optional_status,
    }

    if json_output:
        print(json.dumps(report, ensure_ascii=False, indent=2))
        return 0

    print("=== ru-open-skydive (voice_pc_agent) — Диагностика (--check) ===")
    print(f"ОС / Платформа : {report['os']}")
    print(f"Python         : {report['python']}")
    print(
        f"DPI Awareness  : {dpi_mode} "
        f"(монитор {monitor.width}x{monitor.height}, масштаб {int(monitor.scale_factor * 100)}%)"
    )
    print(f"Активное окно  : {report['active_window']}")
    print(
        f"PrivacyGuard   : {'РАЗРЕШЕНО' if can_capture else 'ЗАБЛОКИРОВАНО'} "
        f"({privacy_msg}; защищённых правил: {len(guard.blocked_windows)})"
    )
    cfg_sum = report["config"]
    print(f"Пресет         : {cfg_sum['preset']} (dry_run={cfg_sum['dry_run']})")
    print(f"Stage 1 (Fast) : {cfg_sum['fast_model']} -> {cfg_sum['openai_chat_url']}")
    vision_url = (
        cfg_sum["anthropic_messages_url"]
        if cfg_sum["vision_protocol"] == "anthropic"
        else cfg_sum["openai_chat_url"]
    )
    print(
        f"Stage 2 (Vision): {cfg_sum['vision_model']} [{cfg_sum['vision_protocol']}] -> {vision_url}"
    )
    print(f"STT / TTS      : {cfg_sum['stt_backend']} ({cfg_sum['stt_language']}) / {cfg_sum['tts_backend']} ({cfg_sum['tts_voice']})")
    print(f"Push-to-Talk   : {cfg_sum['hotkey']} | max_vision_steps={cfg_sum['max_vision_steps']} | backend={cfg_sum['backend']}")
    print(
        f"Cua Driver фон : {'OK (' + (cua_ver or cua_bin) + ')' if cua_bin else 'не установлен (опц. фоновый режим: github.com/uniteonline/cua-driver-ru)'}"
    )

    installed = [pkg for pkg, ok in optional_status.items() if ok]
    missing = [pkg for pkg, ok in optional_status.items() if not ok]
    print(f"Опц. пакеты OK : {', '.join(installed) if installed else 'нет (ядро работает на stdlib)'}")
    if missing:
        print(f"Опц. не установ: {', '.join(missing)} (установка: pip install -r requirements.txt)")

    if report["warnings"]:
        print("Предупреждения :")
        for warn in report["warnings"]:
            print(f"  - {warn}")
    if not config.openai_api_key:
        print(
            "Быстрый ключ   : Бесплатный старт (200+ тестовых кредитов без карты и VPN) -> "
            "https://console.modelseed.dev/sign-up?model=ru-open-skydive&tool=ru-open-skydive&utm_source=cli&utm_medium=terminal&utm_campaign=ru-open-skydive"
        )
    return 0


def run_once(
    config: AgentConfig,
    command: str,
    *,
    speak: bool = False,
    json_output: bool = False,
    abort_check=None,
    force_mode: str | None = None,
    memory: SessionMemory | None = None,
) -> int:
    """Execute a single Russian command via Stage 1/2 router (or local dry-run preview without key)."""
    guard = PrivacyGuard(
        extra_blocked_windows=config.extra_blocked_windows,
        extra_risky_keywords=config.extra_risky_keywords,
    )
    confirm_cb = None if config.dry_run else _interactive_confirm

    # Allow zero-key local preview when explicitly running `--dry-run` without API credentials.
    if config.dry_run and not config.openai_api_key and force_mode is None:
        local_plan = try_local_fast_plan(command)
        if local_plan is not None:
            executor = FastToolExecutor(dry_run=True, privacy_guard=guard)
            res = executor.execute(local_plan["tool"], local_plan["args"])
            payload = {
                "mode": "fast_offline_dry_run",
                "command": command,
                "plan": local_plan,
                "ok": res.ok,
                "blocked": res.blocked,
                "reply_ru": res.message_ru,
                "details": res.details,
            }
            if json_output:
                print(json.dumps(payload, ensure_ascii=False, indent=2))
            else:
                print("[offline dry-run] API-ключ не задан — показан локальный предпросмотр Stage 1.")
                print(f"Инструмент : {local_plan['tool']} {local_plan['args']}")
                print(f"Результат  : {res.message_ru}")
            if speak:
                speak_russian(res.message_ru, backend=config.tts_backend, voice=config.tts_voice, dry_run=True)
            return 0 if res.ok else 1

        msg = (
            "Для сложных команд в режиме Vision или полного Stage 1 задайте MODELSEED_API_KEY "
            "(или OPENAI_API_KEY / ANTHROPIC_API_KEY) в .env."
        )
        if json_output:
            print(json.dumps({"ok": False, "command": command, "error": msg}, ensure_ascii=False, indent=2))
        else:
            print(f"[dry-run] {msg}")
        return 1

    router = LLMRouter(config, privacy_guard=guard, memory=memory)
    outcome = router.handle_command(
        command,
        confirm_callback=confirm_cb,
        abort_check=abort_check,
        force_mode=force_mode,
    )

    if json_output:
        serializable = {
            "mode": outcome["mode"],
            "ok": outcome["ok"],
            "reply_ru": outcome["reply_ru"],
            "plan": outcome["plan"],
        }
        print(json.dumps(serializable, ensure_ascii=False, indent=2))
    else:
        print(f"Режим   : {outcome['mode']}")
        print(f"Статус  : {'OK' if outcome['ok'] else 'ОСТАНОВЛЕНО/ОШИБКА'}")
        print(f"Ответ   : {outcome['reply_ru']}")

    if speak:
        speak_russian(
            outcome["reply_ru"],
            backend=config.tts_backend,
            voice=config.tts_voice,
            dry_run=config.dry_run,
        )
    return 0 if outcome["ok"] else 1


def run_audio(
    config: AgentConfig,
    audio_path: str,
    *,
    speak: bool = False,
    json_output: bool = False,
) -> int:
    """Transcribe a voice file via `WhisperSTTClient` and execute the recognized Russian command."""
    stt = WhisperSTTClient(
        transcriptions_url=config.stt_transcriptions_url(),
        api_key=config.stt_api_key,
        model=config.stt_model,
        language=config.stt_language,
        backend=config.stt_backend,
        timeout=config.timeout_seconds,
        local_model_size=config.stt_local_model,
    )
    transcript = stt.transcribe_file(audio_path)
    if not json_output:
        print(f"Распознано ({config.stt_language}): {transcript}")
    if not transcript:
        print("Не удалось распознать речь в аудиофайле.", file=sys.stderr)
        return 1
    return run_once(config, transcript, speak=speak, json_output=json_output)


def run_listen_loop(
    config: AgentConfig,
    *,
    record_seconds: float = 5.0,
    speak: bool = False,
) -> int:
    """Run Push-to-Talk global hotkey listener with `Esc` emergency abort."""
    try:
        from pynput import keyboard
    except ImportError:
        print(
            "Для режима --listen (Push-to-Talk + экстренный Esc) установите `pynput`:\n"
            "  pip install pynput sounddevice numpy (или pip install -e '.[desktop,voice]')",
            file=sys.stderr,
        )
        return 1

    enable_windows_dpi_awareness()
    abort_event = threading.Event()
    busy_lock = threading.Lock()
    session_memory = SessionMemory(max_turns=config.session_memory_turns)
    esc_monitor = DoubleEscMonitor(window_seconds=0.65)
    stt = WhisperSTTClient(
        transcriptions_url=config.stt_transcriptions_url(),
        api_key=config.stt_api_key,
        model=config.stt_model,
        language=config.stt_language,
        backend=config.stt_backend,
        timeout=config.timeout_seconds,
        local_model_size=config.stt_local_model,
    )

    def _to_pynput_hotkey(combo: str) -> str:
        tokens = []
        for part in combo.split("+"):
            key = part.strip().lower()
            if len(key) > 1:
                tokens.append(f"<{key}>")
            else:
                tokens.append(key)
        return "+".join(tokens)

    def _on_trigger() -> None:
        if not busy_lock.acquire(blocking=False):
            return
        try:
            abort_event.clear()
            if config.vad_enabled:
                print(
                    f"\n[Слушаю (VAD автостоп, макс {config.vad_max_seconds:.0f}с)...] "
                    "Говорите команду (Esc — отмена)..."
                )
                wav_bytes = record_microphone_vad_wav(
                    max_seconds=config.vad_max_seconds,
                    silence_seconds=config.vad_silence_seconds,
                    speech_threshold=config.vad_speech_threshold,
                    abort_check=abort_event.is_set,
                )
            else:
                print(f"\n[Слушаю {record_seconds:.1f}с...] Говорите команду (Esc — отмена)...")
                wav_bytes = record_microphone_wav(duration_seconds=record_seconds)
            if abort_event.is_set():
                print("Отменено клавишей Esc.")
                return
            transcript = stt.transcribe_bytes(wav_bytes, filename="ptt.wav")
            print(f"Команда: {transcript}")
            if transcript:
                run_once(
                    config,
                    transcript,
                    speak=speak,
                    abort_check=abort_event.is_set,
                    memory=session_memory,
                )
        except Exception as exc:
            print(f"Ошибка цикла --listen: {exc}", file=sys.stderr)
        finally:
            busy_lock.release()

    def _on_esc() -> None:
        is_double = esc_monitor.record_press()
        abort_event.set()
        if is_double:
            print("\n[ESC x2] Экстренная остановка всех действий агента.")
        else:
            print("\n[ESC] Сигнал остановки агента отправлен.")

    hotkey_spec = _to_pynput_hotkey(config.hotkey)
    print(
        f"ru-open-skydive запущен. Нажмите {config.hotkey.upper()} для голосовой команды, "
        "ESC — для экстренного прерывания, Ctrl+C в консоли — для выхода."
    )
    with keyboard.GlobalHotKeys({hotkey_spec: _on_trigger, "<esc>": _on_esc}) as listener:
        try:
            listener.join()
        except KeyboardInterrupt:
            print("\nЗавершение работы ru-open-skydive.")
    return 0


def main(argv: list[str] | None = None) -> int:
    _configure_utf8_console()
    parser = build_parser()
    args = parser.parse_args(argv)
    config = _build_effective_config(args)

    if args.check:
        return run_check(config, json_output=args.json_output)
    if args.hud:
        return launch_skydive_hud(config, speak=args.speak)
    if args.ask_screen is not None:
        return run_once(
            config,
            args.ask_screen,
            speak=args.speak,
            json_output=args.json_output,
            force_mode="ask_screen",
        )
    if args.guide is not None:
        return run_once(
            config,
            args.guide,
            speak=args.speak,
            json_output=args.json_output,
            force_mode="guide",
        )
    if args.once is not None:
        return run_once(config, args.once, speak=args.speak, json_output=args.json_output)
    if args.audio is not None:
        return run_audio(config, args.audio, speak=args.speak, json_output=args.json_output)
    if args.listen:
        return run_listen_loop(config, record_seconds=args.record_seconds, speak=args.speak)

    parser.print_help()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
