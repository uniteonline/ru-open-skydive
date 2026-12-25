"""Russian Speech-to-Text (Whisper API + optional faster-whisper) and Text-to-Speech helpers.

Uses Python 3.10+ stdlib `urllib.request` with hand-crafted multipart/form-data encoding
for zero-dependency Whisper-compatible `/v1/audio/transcriptions` uploads. Optional desktop
audio packages (`faster-whisper`, `sounddevice`, `numpy`, `edge-tts`, `pyttsx3`) are lazy-imported
with clear Russian/English installation hints.
"""

from __future__ import annotations

import asyncio
import io
import json
import math
import mimetypes
import os
import struct
import subprocess
import sys
import tempfile
import urllib.error
import urllib.request
import uuid
import wave
from pathlib import Path
from typing import Any, Callable


def build_multipart_form_data(
    fields: dict[str, str],
    files: dict[str, tuple[str, bytes, str]],
    *,
    boundary: str | None = None,
) -> tuple[bytes, str]:
    """Encode form fields and binary files into RFC 7578 `multipart/form-data` using stdlib only."""
    sep = boundary or f"----ruOpenSkydiveBoundary{uuid.uuid4().hex}"
    chunks: list[bytes] = []

    for name, value in fields.items():
        chunks.append(f"--{sep}\r\n".encode("utf-8"))
        chunks.append(
            f'Content-Disposition: form-data; name="{name}"\r\n\r\n'.encode("utf-8")
        )
        chunks.append(f"{value}\r\n".encode("utf-8"))

    for field_name, (filename, data, content_type) in files.items():
        safe_filename = filename.replace('"', "_")
        chunks.append(f"--{sep}\r\n".encode("utf-8"))
        chunks.append(
            (
                f'Content-Disposition: form-data; name="{field_name}"; '
                f'filename="{safe_filename}"\r\n'
            ).encode("utf-8")
        )
        chunks.append(f"Content-Type: {content_type}\r\n\r\n".encode("utf-8"))
        chunks.append(data)
        chunks.append(b"\r\n")

    chunks.append(f"--{sep}--\r\n".encode("utf-8"))
    return b"".join(chunks), f"multipart/form-data; boundary={sep}"


def _guess_audio_mime(filename: str) -> str:
    ext = Path(filename).suffix.lower()
    explicit = {
        ".wav": "audio/wav",
        ".ogg": "audio/ogg",
        ".oga": "audio/ogg",
        ".mp3": "audio/mpeg",
        ".m4a": "audio/mp4",
        ".webm": "audio/webm",
        ".flac": "audio/flac",
    }
    if ext in explicit:
        return explicit[ext]
    guessed, _ = mimetypes.guess_type(filename)
    return guessed or "application/octet-stream"


_LOCAL_WHISPER_MODEL_CACHE: dict[tuple[str, str, str], Any] = {}


class WhisperSTTClient:
    """Russian Speech-to-Text client supporting OpenAI/Whisper HTTP API and local `faster-whisper`."""

    def __init__(
        self,
        *,
        transcriptions_url: str,
        api_key: str = "",
        model: str = "whisper-1",
        language: str = "ru",
        backend: str = "api",
        timeout: float = 45.0,
        local_model_size: str = "base",
        on_status: Callable[[str], None] | None = None,
    ) -> None:
        self.transcriptions_url = transcriptions_url
        self.api_key = api_key
        self.model = model
        self.language = language
        self.backend = backend.strip().lower() or "api"
        self.timeout = timeout
        self.local_model_size = (local_model_size or "base").strip().lower()
        self.on_status = on_status

    def transcribe_file(self, audio_path: str | Path) -> str:
        """Transcribe an audio file (`.wav`, `.ogg`, `.mp3`, `.m4a`, etc.) into Russian text."""
        path = Path(audio_path)
        if not path.is_file():
            raise FileNotFoundError(f"Аудиофайл не найден: {path}")

        if self.backend == "faster-whisper":
            return self._transcribe_local_faster_whisper(path)

        return self.transcribe_bytes(path.read_bytes(), filename=path.name)

    def transcribe_bytes(
        self,
        audio_bytes: bytes,
        *,
        filename: str = "voice.wav",
        content_type: str | None = None,
    ) -> str:
        """Upload raw audio bytes to a Whisper-compatible `/v1/audio/transcriptions` endpoint."""
        if self.backend == "faster-whisper":
            with tempfile.NamedTemporaryFile(suffix=Path(filename).suffix or ".wav", delete=False) as tmp:
                tmp.write(audio_bytes)
                tmp_path = Path(tmp.name)
            try:
                return self._transcribe_local_faster_whisper(tmp_path)
            finally:
                tmp_path.unlink(missing_ok=True)

        mime = content_type or _guess_audio_mime(filename)
        body, header_content_type = build_multipart_form_data(
            fields={
                "model": self.model,
                "language": self.language,
                "response_format": "json",
            },
            files={
                "file": (filename, audio_bytes, mime),
            },
        )
        headers = {
            "Content-Type": header_content_type,
        }
        if self.api_key:
            headers["Authorization"] = f"Bearer {self.api_key}"

        req = urllib.request.Request(
            url=self.transcriptions_url,
            data=body,
            headers=headers,
            method="POST",
        )
        try:
            with urllib.request.urlopen(req, timeout=self.timeout) as resp:
                raw = resp.read().decode("utf-8", errors="replace").strip()
        except urllib.error.HTTPError as exc:
            err_body = exc.read().decode("utf-8", errors="replace") if exc.fp else ""
            raise RuntimeError(
                f"Ошибка STT HTTP {exc.code} от {self.transcriptions_url}: {err_body[:300]}"
            ) from exc
        except urllib.error.URLError as exc:
            raise RuntimeError(
                f"Сетевая ошибка STT ({self.transcriptions_url}): {exc.reason}"
            ) from exc

        try:
            data = json.loads(raw)
            if isinstance(data, dict) and "text" in data:
                return str(data["text"]).strip()
        except json.JSONDecodeError:
            pass
        return raw

    def _transcribe_local_faster_whisper(self, path: Path) -> str:
        try:
            from faster_whisper import WhisperModel
        except ImportError as exc:
            raise RuntimeError(
                "Для локального распознавания речи установите `faster-whisper`: "
                "pip install faster-whisper (или запустите install-windows.bat)."
            ) from exc

        cache_key = (self.local_model_size, "auto", "int8")
        model = _LOCAL_WHISPER_MODEL_CACHE.get(cache_key)
        if model is None:
            if self.on_status is not None:
                try:
                    self.on_status(
                        f"⏳ Загружаю локальную модель речи ({self.local_model_size}, 1-й раз)..."
                    )
                except Exception:
                    pass
            model = WhisperModel(self.local_model_size, device="auto", compute_type="int8")
            _LOCAL_WHISPER_MODEL_CACHE[cache_key] = model
        segments, _ = model.transcribe(str(path), language=self.language)
        return " ".join(seg.text.strip() for seg in segments if seg.text.strip()).strip()


def record_microphone_wav(duration_seconds: float = 5.0, sample_rate: int = 16000) -> bytes:
    """Record mono 16-bit PCM WAV audio from the default microphone (lazy-imports `sounddevice`)."""
    try:
        import numpy as np
        import sounddevice as sd
    except ImportError as exc:
        raise RuntimeError(
            "Для записи с микрофона установите `sounddevice` и `numpy`: "
            "pip install sounddevice numpy (или pip install -e '.[voice]')."
        ) from exc

    frames = max(1, int(duration_seconds * sample_rate))
    recording = sd.rec(frames, samplerate=sample_rate, channels=1, dtype="int16")
    sd.wait()
    pcm_bytes = np.asarray(recording, dtype="int16").tobytes()

    buffer = io.BytesIO()
    with wave.open(buffer, "wb") as wav_file:
        wav_file.setnchannels(1)
        wav_file.setsampwidth(2)
        wav_file.setframerate(sample_rate)
        wav_file.writeframes(pcm_bytes)
    return buffer.getvalue()


def compute_pcm16_rms(pcm_bytes: bytes) -> float:
    """Compute root-mean-square amplitude of signed 16-bit little-endian mono PCM bytes (stdlib only)."""
    usable = len(pcm_bytes) - (len(pcm_bytes) % 2)
    if usable <= 0:
        return 0.0
    sample_count = usable // 2
    samples = struct.unpack(f"<{sample_count}h", pcm_bytes[:usable])
    mean_sq = sum(s * s for s in samples) / sample_count
    return math.sqrt(mean_sq)


class VADRecorderState:
    """Pure-Python energy-based Voice Activity Detection state machine (stops after post-speech silence)."""

    def __init__(
        self,
        *,
        speech_threshold: float = 450.0,
        silence_seconds: float = 1.1,
        max_seconds: float = 15.0,
        no_speech_timeout: float = 4.5,
        chunk_seconds: float = 0.1,
    ) -> None:
        self.speech_threshold = float(speech_threshold)
        self.silence_seconds = max(0.2, float(silence_seconds))
        self.max_seconds = max(1.0, float(max_seconds))
        self.no_speech_timeout = max(1.0, float(no_speech_timeout))
        self.chunk_seconds = max(0.02, float(chunk_seconds))

        self.elapsed: float = 0.0
        self.speech_started: bool = False
        self.trailing_silence: float = 0.0
        self.peak_rms: float = 0.0
        self.stop_reason: str = ""

    def feed_chunk(self, pcm_bytes: bytes) -> bool:
        """Process one PCM16 chunk and return `True` when recording should stop."""
        rms = compute_pcm16_rms(pcm_bytes)
        if rms > self.peak_rms:
            self.peak_rms = rms
        self.elapsed += self.chunk_seconds

        if rms >= self.speech_threshold:
            self.speech_started = True
            self.trailing_silence = 0.0
        elif self.speech_started:
            self.trailing_silence += self.chunk_seconds
            if self.trailing_silence >= self.silence_seconds:
                self.stop_reason = "silence_after_speech"
                return True
        elif self.elapsed >= self.no_speech_timeout:
            self.stop_reason = "no_speech_timeout"
            return True

        if self.elapsed >= self.max_seconds:
            self.stop_reason = "max_duration"
            return True
        return False


def encode_pcm16_wav(pcm_bytes: bytes, sample_rate: int = 16000) -> bytes:
    """Wrap raw 16-bit mono PCM bytes into an in-memory WAV container."""
    buffer = io.BytesIO()
    with wave.open(buffer, "wb") as wav_file:
        wav_file.setnchannels(1)
        wav_file.setsampwidth(2)
        wav_file.setframerate(sample_rate)
        wav_file.writeframes(pcm_bytes)
    return buffer.getvalue()


def record_microphone_vad_wav(
    *,
    max_seconds: float = 15.0,
    silence_seconds: float = 1.1,
    speech_threshold: float = 450.0,
    no_speech_timeout: float = 4.5,
    sample_rate: int = 16000,
    abort_check: Callable[[], bool] | None = None,
    stop_check: Callable[[], bool] | None = None,
    on_level: Callable[[float], None] | None = None,
) -> bytes:
    """Record mono 16-bit WAV audio with adaptive silence stop (auto-finishes when user stops speaking)."""
    try:
        import numpy as np
        import sounddevice as sd
    except ImportError as exc:
        raise RuntimeError(
            "Для записи с микрофона установите `sounddevice` и `numpy`: "
            "pip install sounddevice numpy (или pip install -e '.[voice]')."
        ) from exc

    chunk_seconds = 0.1
    block_frames = max(160, int(sample_rate * chunk_seconds))
    vad = VADRecorderState(
        speech_threshold=speech_threshold,
        silence_seconds=silence_seconds,
        max_seconds=max_seconds,
        no_speech_timeout=no_speech_timeout,
        chunk_seconds=chunk_seconds,
    )
    chunks: list[bytes] = []

    with sd.InputStream(samplerate=sample_rate, channels=1, dtype="int16", blocksize=block_frames) as stream:
        while True:
            if abort_check is not None and abort_check():
                break
            if stop_check is not None and stop_check():
                break
            data, _overflowed = stream.read(block_frames)
            raw_chunk = np.asarray(data, dtype="int16").tobytes()
            chunks.append(raw_chunk)
            if on_level is not None:
                try:
                    on_level(compute_pcm16_rms(raw_chunk))
                except Exception:
                    pass
            if vad.feed_chunk(raw_chunk):
                break

    return encode_pcm16_wav(b"".join(chunks), sample_rate=sample_rate)


def speak_russian(
    text: str,
    *,
    backend: str = "edge-tts",
    voice: str = "ru-RU-DmitryNeural",
    dry_run: bool = False,
) -> dict[str, Any]:
    """Speak a Russian reply via optional `edge-tts` (`ru-RU-DmitryNeural`) or offline `pyttsx3`."""
    cleaned = (text or "").strip()
    mode = (backend or "none").strip().lower()

    if dry_run or mode == "none" or not cleaned:
        return {
            "ok": True,
            "dry_run": dry_run,
            "backend": mode,
            "voice": voice,
            "text": cleaned,
        }

    if mode == "edge-tts":
        try:
            import edge_tts
        except ImportError as exc:
            raise RuntimeError(
                "Для нейросетевого озвучивания установите `edge-tts`: "
                "pip install edge-tts (или pip install -e '.[voice]')."
            ) from exc

        async def _save_mp3(out_path: str) -> None:
            comm = edge_tts.Communicate(cleaned, voice)
            await comm.save(out_path)

        with tempfile.NamedTemporaryFile(suffix=".mp3", delete=False) as tmp:
            mp3_path = tmp.name

        asyncio.run(_save_mp3(mp3_path))
        played = _play_audio_file_best_effort(mp3_path)
        return {
            "ok": True,
            "dry_run": False,
            "backend": "edge-tts",
            "voice": voice,
            "audio_path": mp3_path,
            "played": played,
        }

    if mode == "pyttsx3":
        try:
            import pyttsx3
        except ImportError as exc:
            raise RuntimeError(
                "Для офлайн-озвучивания установите `pyttsx3`: "
                "pip install pyttsx3 (или pip install -e '.[tts-offline]')."
            ) from exc

        engine = pyttsx3.init()
        for available in engine.getProperty("voices") or []:
            voice_id = str(getattr(available, "id", "")).lower()
            voice_name = str(getattr(available, "name", "")).lower()
            if "ru" in voice_id or "russian" in voice_name or "irina" in voice_name or "pavel" in voice_name:
                engine.setProperty("voice", available.id)
                break
        engine.say(cleaned)
        engine.runAndWait()
        return {"ok": True, "dry_run": False, "backend": "pyttsx3", "voice": voice}

    raise ValueError(f"Unsupported TTS backend {backend!r}. Expected 'none', 'edge-tts', or 'pyttsx3'.")


def _play_audio_file_best_effort(path: str) -> bool:
    """Attempt native OS playback without adding extra pip dependencies."""
    try:
        if sys.platform == "win32":
            os.startfile(path)  # type: ignore[attr-defined]
            return True
        if sys.platform == "darwin":
            subprocess.Popen(["afplay", path], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            return True
        subprocess.Popen(["xdg-open", path], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        return True
    except Exception:
        return False
