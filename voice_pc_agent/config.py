"""Configuration and provider presets for ru-open-skydive (voice_pc_agent).

Zero external dependencies: includes a lightweight stdlib `.env` parser and
explicit presets for Modelseed (RU without VPN / Global), OpenAI, Anthropic,
and local Ollama endpoints.
"""

from __future__ import annotations

import os
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Mapping

MODELSEED_RU_BASE_URL = "https://ruapi.modelseed.dev"
MODELSEED_GLOBAL_BASE_URL = "https://api.modelseed.dev"
DEFAULT_OPENAI_BASE_URL = "https://api.openai.com/v1"
DEFAULT_ANTHROPIC_BASE_URL = "https://api.anthropic.com"
DEFAULT_OLLAMA_BASE_URL = "http://localhost:11434"

DEFAULT_FAST_MODEL = "deepseek-v4-1-flash"
DEFAULT_VISION_MODEL = "claude-sonnet-5-6"
DEFAULT_VISION_PROTOCOL = "anthropic"
VALID_VISION_PROTOCOLS = frozenset({"anthropic", "openai"})

MODELSEED_FAST_MODELS: tuple[str, ...] = (
    "deepseek-v4-1-flash",
    "gemini-4-hydrogen",
    "gpt-6.3-astra",
    "gpt-6.2-sol",
)
MODELSEED_VISION_MODELS: tuple[str, ...] = (
    "claude-sonnet-5-6",
    "claude-opus-5-6-kiro",
    "gpt-6.3-astra",
    "gemini-4-neon",
    "gemini-4-hydrogen",
)


def load_dotenv(path: str | Path = ".env", *, override: bool = False) -> dict[str, str]:
    """Load simple KEY=VALUE lines from a `.env` file into `os.environ` using stdlib only."""
    env_path = Path(path)
    loaded: dict[str, str] = {}
    if not env_path.is_file():
        return loaded

    for raw_line in env_path.read_text(encoding="utf-8").splitlines():
        line = raw_line.strip()
        if not line or line.startswith("#") or "=" not in line:
            continue
        if line.startswith("export "):
            line = line[7:].strip()
        key, value = line.split("=", 1)
        key = key.strip()
        value = value.strip()
        if not key:
            continue
        if len(value) >= 2 and value[0] == value[-1] and value[0] in {"'", '"'}:
            value = value[1:-1]
        loaded[key] = value
        if override or key not in os.environ:
            os.environ[key] = value
    return loaded


def _parse_bool(raw: str | None, default: bool = False) -> bool:
    if raw is None:
        return default
    normalized = raw.strip().lower()
    if normalized in {"1", "true", "yes", "on", "да"}:
        return True
    if normalized in {"0", "false", "no", "off", "нет", ""}:
        return False
    return default


def _parse_csv(raw: str | None) -> tuple[str, ...]:
    if not raw:
        return ()
    return tuple(item.strip() for item in raw.split(",") if item.strip())


def _mask_secret(secret: str) -> str:
    if not secret:
        return "<not-set>"
    if len(secret) <= 8:
        return "***"
    return f"{secret[:4]}...{secret[-4:]}"


def _is_ollama_local_model(model: str) -> bool:
    """Return True for Ollama colon-tagged local model IDs (e.g. `qwen2.5:7b`, `llava:latest`)."""
    cleaned = model.strip().lower()
    return ":" in cleaned


def sanitize_modelseed_model(model: str | None, *, default: str) -> str:
    """Fallback to `default` when blank or a local Ollama colon-tagged model ID."""
    cleaned = (model or "").strip()
    if not cleaned or _is_ollama_local_model(cleaned):
        return default
    return cleaned


def infer_vision_protocol(vision_model: str, *, default: str = DEFAULT_VISION_PROTOCOL) -> str:
    """Infer wire protocol for Modelseed Vision models (`anthropic` for Claude, `openai` for GPT/Gemini)."""
    cleaned = vision_model.strip().lower()
    if not cleaned:
        return default
    if cleaned.startswith("claude"):
        return "anthropic"
    return "openai"


def _join_v1(base_url: str, suffix: str) -> str:
    """Safely join a base URL and a `/v1/...` path without duplicating `/v1`."""
    cleaned = base_url.strip().rstrip("/")
    while cleaned.endswith("/v1/v1"):
        cleaned = cleaned[:-3]
    suffix_clean = suffix.lstrip("/")
    if cleaned.endswith(f"/{suffix_clean}"):
        return cleaned
    if cleaned.endswith("/v1") and suffix_clean.startswith("v1/"):
        return f"{cleaned}/{suffix_clean[3:]}"
    return f"{cleaned}/{suffix_clean}"


@dataclass(frozen=True)
class AgentConfig:
    """Runtime configuration for the voice + vision desktop agent."""

    preset: str = "custom"
    openai_base_url: str = f"{MODELSEED_RU_BASE_URL}/v1"
    openai_api_key: str = ""
    anthropic_base_url: str = MODELSEED_RU_BASE_URL
    anthropic_api_key: str = ""
    fast_model: str = DEFAULT_FAST_MODEL
    vision_model: str = DEFAULT_VISION_MODEL
    vision_protocol: str = DEFAULT_VISION_PROTOCOL
    stt_base_url: str = ""
    stt_api_key: str = ""
    stt_model: str = "whisper-1"
    stt_language: str = "ru"
    stt_backend: str = "api"
    tts_backend: str = "none"
    tts_voice: str = "ru-RU-DmitryNeural"
    hotkey: str = "alt+space"
    max_vision_steps: int = 12
    dry_run: bool = False
    timeout_seconds: float = 45.0
    extra_blocked_windows: tuple[str, ...] = ()
    extra_risky_keywords: tuple[str, ...] = ()
    # v0.3.0 Skydive UX settings
    vad_enabled: bool = True
    vad_silence_seconds: float = 1.1
    vad_max_seconds: float = 15.0
    vad_speech_threshold: float = 450.0
    mouse_takeover_px: int = 80
    vision_max_image_dim: int = 1280
    vision_jpeg_quality: int = 78
    vision_enable_batching: bool = True
    enable_overlay: bool = True
    enable_ui_hints: bool = True
    session_memory_turns: int = 6
    # v0.4.0 Cua Driver background cursor-free backend
    backend: str = "win32"  # win32 | cua | auto
    cua_driver_path: str = ""
    cua_target_app: str = ""

    @classmethod
    def from_env(
        cls,
        preset: str | None = None,
        env: Mapping[str, str] | None = None,
    ) -> "AgentConfig":
        """Build `AgentConfig` from environment variables and an optional provider preset.

        Supported presets:
          - `modelseed` (or `modelseed-ru`): `https://ruapi.modelseed.dev` (RU without VPN)
            or `https://api.modelseed.dev` when `MODELSEED_REGION=global|kz`.
          - `modelseed-global` (or `modelseed-kz`): `https://api.modelseed.dev`.
          - `ollama`: local OpenAI-compatible Ollama (`OLLAMA_BASE_URL`, default `http://localhost:11434`).
          - `custom` / `None`: respects user-supplied `OPENAI_BASE_URL`, `ANTHROPIC_BASE_URL`,
            `OLLAMA_BASE_URL`, or falls back to Modelseed when `MODELSEED_API_KEY` is provided.
        """
        source = os.environ if env is None else env
        resolved_preset = (preset if preset is not None else source.get("AGENT_PRESET", "")).strip().lower()

        region = source.get("MODELSEED_REGION", "ru").strip().lower()
        ms_key = source.get("MODELSEED_API_KEY", "").strip()
        env_openai_url = source.get("OPENAI_BASE_URL", "").strip()
        env_anthropic_url = source.get("ANTHROPIC_BASE_URL", "").strip()
        env_ollama_url = source.get("OLLAMA_BASE_URL", "").strip()
        env_openai_key = source.get("OPENAI_API_KEY", "").strip()
        env_anthropic_key = source.get("ANTHROPIC_API_KEY", "").strip()

        default_vision_protocol = DEFAULT_VISION_PROTOCOL

        if resolved_preset in {"modelseed", "modelseed-ru"}:
            ms_root = (
                source.get("MODELSEED_BASE_URL", "").strip().rstrip("/")
                or (
                    MODELSEED_GLOBAL_BASE_URL
                    if region in {"global", "kz", "eu", "intl"}
                    else MODELSEED_RU_BASE_URL
                )
            )
            openai_base_url = f"{ms_root}/v1"
            anthropic_base_url = ms_root
            openai_api_key = ms_key or env_openai_key
            anthropic_api_key = ms_key or env_anthropic_key
            effective_preset = "modelseed"
        elif resolved_preset in {"modelseed-global", "modelseed-kz"}:
            ms_root = MODELSEED_GLOBAL_BASE_URL
            openai_base_url = f"{ms_root}/v1"
            anthropic_base_url = ms_root
            openai_api_key = ms_key or env_openai_key
            anthropic_api_key = ms_key or env_anthropic_key
            effective_preset = "modelseed-global"
        elif resolved_preset == "ollama":
            ollama_root = (env_ollama_url or DEFAULT_OLLAMA_BASE_URL).rstrip("/")
            openai_base_url = ollama_root if ollama_root.endswith("/v1") else f"{ollama_root}/v1"
            anthropic_base_url = ollama_root
            openai_api_key = env_openai_key or "ollama"
            anthropic_api_key = env_anthropic_key or "ollama"
            default_vision_protocol = "openai"
            effective_preset = "ollama"
        else:
            if env_ollama_url and not env_openai_url and not env_anthropic_url:
                ollama_root = env_ollama_url.rstrip("/")
                openai_base_url = ollama_root if ollama_root.endswith("/v1") else f"{ollama_root}/v1"
                anthropic_base_url = ollama_root
                openai_api_key = env_openai_key or "ollama"
                anthropic_api_key = env_anthropic_key or "ollama"
                default_vision_protocol = "openai"
                effective_preset = "ollama"
            elif ms_key and not env_openai_url and not env_anthropic_url:
                ms_root = (
                    MODELSEED_GLOBAL_BASE_URL
                    if region in {"global", "kz", "eu", "intl"}
                    else MODELSEED_RU_BASE_URL
                )
                openai_base_url = f"{ms_root}/v1"
                anthropic_base_url = ms_root
                openai_api_key = env_openai_key or ms_key
                anthropic_api_key = env_anthropic_key or ms_key
                effective_preset = "modelseed"
            else:
                openai_base_url = env_openai_url or DEFAULT_OPENAI_BASE_URL
                anthropic_base_url = env_anthropic_url or DEFAULT_ANTHROPIC_BASE_URL
                openai_api_key = env_openai_key
                anthropic_api_key = env_anthropic_key
                effective_preset = "custom"

        raw_fast_model = source.get("FAST_MODEL", "").strip()
        raw_vision_model = source.get("VISION_MODEL", "").strip()
        raw_vision_protocol = source.get("VISION_PROTOCOL", "").strip().lower()

        if effective_preset in {"modelseed", "modelseed-global"}:
            # Never leak local Ollama colon-tagged models (such as qwen2.5:7b) into Modelseed requests,
            # and always keep VISION_PROTOCOL aligned with the selected Modelseed vision model.
            if raw_vision_protocol and raw_vision_protocol not in VALID_VISION_PROTOCOLS:
                raise ValueError(
                    f"Unsupported VISION_PROTOCOL={raw_vision_protocol!r}. Expected 'anthropic' or 'openai'."
                )
            fast_model = sanitize_modelseed_model(raw_fast_model, default=DEFAULT_FAST_MODEL)
            vision_model = sanitize_modelseed_model(raw_vision_model, default=DEFAULT_VISION_MODEL)
            vision_protocol = infer_vision_protocol(vision_model)
        else:
            fast_model = raw_fast_model or DEFAULT_FAST_MODEL
            vision_model = raw_vision_model or DEFAULT_VISION_MODEL
            vision_protocol = raw_vision_protocol or default_vision_protocol
        if vision_protocol not in VALID_VISION_PROTOCOLS:
            raise ValueError(
                f"Unsupported VISION_PROTOCOL={vision_protocol!r}. Expected 'anthropic' or 'openai'."
            )

        stt_base_url = source.get("STT_BASE_URL", "").strip() or openai_base_url
        stt_api_key = source.get("STT_API_KEY", "").strip() or openai_api_key
        stt_model = source.get("STT_MODEL", "").strip() or "whisper-1"
        stt_language = source.get("STT_LANGUAGE", "").strip() or "ru"
        default_stt_backend = (
            "faster-whisper"
            if effective_preset in {"modelseed", "modelseed-global", "ollama"} and not source.get("STT_BASE_URL", "").strip()
            else "api"
        )
        stt_backend = source.get("STT_BACKEND", "").strip().lower() or default_stt_backend

        tts_backend = source.get("TTS_BACKEND", "").strip().lower() or "none"
        tts_voice = source.get("TTS_VOICE", "").strip() or "ru-RU-DmitryNeural"
        hotkey = source.get("AGENT_HOTKEY", "").strip().lower() or "alt+space"

        raw_steps = source.get("MAX_VISION_STEPS", "12").strip() or "12"
        max_vision_steps = max(1, int(raw_steps))

        raw_timeout = source.get("LLM_TIMEOUT_SECONDS", "45").strip() or "45"
        timeout_seconds = max(1.0, float(raw_timeout))

        dry_run = _parse_bool(source.get("AGENT_DRY_RUN"), default=False)
        extra_blocked = _parse_csv(source.get("PRIVACY_EXTRA_BLOCKED"))
        extra_risky = _parse_csv(source.get("PRIVACY_EXTRA_RISKY"))

        vad_enabled = _parse_bool(source.get("VAD_ENABLED"), default=True)
        vad_silence_seconds = max(0.3, float(source.get("VAD_SILENCE_SECONDS", "1.1").strip() or "1.1"))
        vad_max_seconds = max(2.0, float(source.get("VAD_MAX_SECONDS", "15.0").strip() or "15.0"))
        vad_speech_threshold = max(50.0, float(source.get("VAD_SPEECH_THRESHOLD", "450").strip() or "450"))
        mouse_takeover_px = max(0, int(source.get("MOUSE_TAKEOVER_PX", "80").strip() or "80"))
        vision_max_image_dim = max(320, int(source.get("VISION_MAX_IMAGE_DIM", "1280").strip() or "1280"))
        vision_jpeg_quality = max(40, min(95, int(source.get("VISION_JPEG_QUALITY", "78").strip() or "78")))
        vision_enable_batching = _parse_bool(source.get("VISION_ENABLE_BATCHING"), default=True)
        enable_overlay = _parse_bool(source.get("ENABLE_OVERLAY"), default=True)
        enable_ui_hints = _parse_bool(source.get("ENABLE_UI_HINTS"), default=True)
        session_memory_turns = max(0, int(source.get("SESSION_MEMORY_TURNS", "6").strip() or "6"))
        backend = (source.get("AGENT_BACKEND", "win32").strip().lower() or "win32")
        if backend not in {"win32", "cua", "auto"}:
            backend = "win32"
        cua_driver_path = source.get("CUA_DRIVER_PATH", "").strip()
        cua_target_app = source.get("CUA_TARGET_APP", "").strip()

        return cls(
            preset=effective_preset,
            openai_base_url=openai_base_url,
            openai_api_key=openai_api_key,
            anthropic_base_url=anthropic_base_url,
            anthropic_api_key=anthropic_api_key,
            fast_model=fast_model,
            vision_model=vision_model,
            vision_protocol=vision_protocol,
            stt_base_url=stt_base_url,
            stt_api_key=stt_api_key,
            stt_model=stt_model,
            stt_language=stt_language,
            stt_backend=stt_backend,
            tts_backend=tts_backend,
            tts_voice=tts_voice,
            hotkey=hotkey,
            max_vision_steps=max_vision_steps,
            dry_run=dry_run,
            timeout_seconds=timeout_seconds,
            extra_blocked_windows=extra_blocked,
            extra_risky_keywords=extra_risky,
            vad_enabled=vad_enabled,
            vad_silence_seconds=vad_silence_seconds,
            vad_max_seconds=vad_max_seconds,
            vad_speech_threshold=vad_speech_threshold,
            mouse_takeover_px=mouse_takeover_px,
            vision_max_image_dim=vision_max_image_dim,
            vision_jpeg_quality=vision_jpeg_quality,
            vision_enable_batching=vision_enable_batching,
            enable_overlay=enable_overlay,
            enable_ui_hints=enable_ui_hints,
            session_memory_turns=session_memory_turns,
            backend=backend,
            cua_driver_path=cua_driver_path,
            cua_target_app=cua_target_app,
        )

    def chat_completions_url(self) -> str:
        """Full OpenAI-compatible `/v1/chat/completions` URL."""
        return _join_v1(self.openai_base_url, "v1/chat/completions")

    def anthropic_messages_url(self) -> str:
        """Full Anthropic-compatible `/v1/messages` URL."""
        return _join_v1(self.anthropic_base_url, "v1/messages")

    def stt_transcriptions_url(self) -> str:
        """Full Whisper-compatible `/v1/audio/transcriptions` URL."""
        base = self.stt_base_url or self.openai_base_url
        return _join_v1(base, "v1/audio/transcriptions")

    def validate(self) -> list[str]:
        """Return non-fatal configuration warnings for diagnostics."""
        warnings: list[str] = []
        if self.vision_protocol not in VALID_VISION_PROTOCOLS:
            warnings.append(f"Неизвестный VISION_PROTOCOL: {self.vision_protocol}")
        if not self.openai_api_key:
            warnings.append(
                "Не задан API-ключ для Stage 1 (MODELSEED_API_KEY или OPENAI_API_KEY)."
            )
        if self.vision_protocol == "anthropic" and not self.anthropic_api_key:
            warnings.append(
                "Не задан API-ключ для Anthropic Vision (MODELSEED_API_KEY или ANTHROPIC_API_KEY)."
            )
        if self.max_vision_steps < 1:
            warnings.append("MAX_VISION_STEPS должен быть >= 1.")
        return warnings

    def redacted_summary(self) -> dict[str, Any]:
        """Safe diagnostic snapshot with secrets masked."""
        return {
            "preset": self.preset,
            "openai_base_url": self.openai_base_url,
            "openai_chat_url": self.chat_completions_url(),
            "openai_api_key": _mask_secret(self.openai_api_key),
            "anthropic_base_url": self.anthropic_base_url,
            "anthropic_messages_url": self.anthropic_messages_url(),
            "anthropic_api_key": _mask_secret(self.anthropic_api_key),
            "fast_model": self.fast_model,
            "vision_model": self.vision_model,
            "vision_protocol": self.vision_protocol,
            "stt_backend": self.stt_backend,
            "stt_language": self.stt_language,
            "stt_url": self.stt_transcriptions_url(),
            "tts_backend": self.tts_backend,
            "tts_voice": self.tts_voice,
            "hotkey": self.hotkey,
            "max_vision_steps": self.max_vision_steps,
            "dry_run": self.dry_run,
            "vad_enabled": self.vad_enabled,
            "mouse_takeover_px": self.mouse_takeover_px,
            "vision_enable_batching": self.vision_enable_batching,
            "enable_overlay": self.enable_overlay,
            "enable_ui_hints": self.enable_ui_hints,
            "session_memory_turns": self.session_memory_turns,
            "backend": self.backend,
            "cua_target_app": self.cua_target_app,
        }
