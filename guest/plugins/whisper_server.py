#!/usr/bin/env python3
# DICTATOR_WHISPER_V2_FAST_CPU
"""Dictator guest faster-whisper HTTP transcription daemon (127.0.0.1:8643)."""

from __future__ import annotations

import io
import json
import os
import signal
import subprocess
import sys
import threading
import time
import wave
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any
from urllib.parse import parse_qs, urlparse

HOST = os.environ.get("DICTATOR_LIBERATED_WHISPER_HOST", "127.0.0.1")
PORT = int(os.environ.get("DICTATOR_LIBERATED_WHISPER_PORT", "8643"))
MODEL_DIR = os.environ.get("DICTATOR_LIBERATED_WHISPER_MODEL_DIR", "/opt/dictator-liberated/whisper/models/base")
MAX_BYTES = int(os.environ.get("DICTATOR_LIBERATED_WHISPER_MAX_BYTES", str(25 * 1024 * 1024)))
TIMEOUT_SECS = int(os.environ.get("DICTATOR_LIBERATED_WHISPER_TIMEOUT_SECS", "180"))
_DEFAULT_CPU_THREADS = max(1, min(4, os.cpu_count() or 2))
CPU_THREADS = int(os.environ.get("DICTATOR_LIBERATED_WHISPER_THREADS", str(_DEFAULT_CPU_THREADS)))
FINAL_BEAM_SIZE = max(1, int(os.environ.get("DICTATOR_LIBERATED_WHISPER_BEAM_SIZE", "1")))
COMPUTE_TYPE = os.environ.get("DICTATOR_LIBERATED_WHISPER_COMPUTE_TYPE", "int8")
TEMP_DIR = os.environ.get("DICTATOR_LIBERATED_WHISPER_TMPDIR", "/run/dictator-liberated-whisper")

_MODEL_LOCK = threading.Lock()
_MODEL: Any = None
_FINAL_LOCK = threading.Lock()
_FINAL_WAITING = 0
_FINAL_EVENT = threading.Event()


def _normalize_language(raw: str | None) -> str | None:
    """Normalize BCP-47 locale (e.g. 'ru-RU', 'en_US') or 'auto' to ISO-639-1 for faster-whisper."""
    if not raw:
        return None
    clean = raw.strip().lower()
    if not clean or clean in {"auto", "system", "detect", "default"}:
        return None
    primary = clean.replace("_", "-").split("-", 1)[0].strip()
    if primary == "iw":
        primary = "he"
    elif primary == "in":
        primary = "id"
    if 2 <= len(primary) <= 3 and primary.isascii() and primary.isalpha():
        return primary
    return None


def _decode_audio_to_float32(payload: bytes) -> Any:
    """Decode incoming WAV/audio bytes to a 16 kHz mono float32 numpy array.

    Avoids faster-whisper's PyAV file-path decoder (`av.open(..., metadata_errors=...)`),
    which breaks under PyAV >= 19.
    """
    import numpy as np  # type: ignore

    if len(payload) >= 12 and payload[:4] == b"RIFF" and payload[8:12] == b"WAVE":
        try:
            with wave.open(io.BytesIO(payload), "rb") as wf:
                if (
                    wf.getnchannels() == 1
                    and wf.getsampwidth() == 2
                    and wf.getframerate() == 16000
                ):
                    raw_frames = wf.readframes(wf.getnframes())
                    if not raw_frames:
                        return np.zeros((0,), dtype=np.float32)
                    return np.frombuffer(raw_frames, dtype="<i2").astype(np.float32) / 32768.0
        except (wave.Error, ValueError):
            pass

    proc = subprocess.run(
        [
            "ffmpeg",
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-i",
            "pipe:0",
            "-f",
            "f32le",
            "-ac",
            "1",
            "-ar",
            "16000",
            "pipe:1",
        ],
        input=payload,
        capture_output=True,
        check=True,
        timeout=30,
    )
    if not proc.stdout:
        return np.zeros((0,), dtype=np.float32)
    return np.frombuffer(proc.stdout, dtype="<f4").copy()


def _load_model() -> Any:
    global _MODEL
    if _MODEL is not None:
        return _MODEL
    from faster_whisper import WhisperModel  # type: ignore

    _MODEL = WhisperModel(
        MODEL_DIR,
        device="cpu",
        compute_type=COMPUTE_TYPE,
        cpu_threads=max(1, CPU_THREADS),
        local_files_only=True,
    )
    return _MODEL


def _read_body_capped(handler: BaseHTTPRequestHandler, max_bytes: int) -> bytes | None:
    content_length_hdr = handler.headers.get("Content-Length")
    if content_length_hdr is None:
        return b""
    try:
        content_length = int(content_length_hdr)
    except ValueError:
        return None
    if content_length < 0 or content_length > max_bytes:
        return None
    remaining = content_length
    chunks: list[bytes] = []
    while remaining > 0:
        chunk = handler.rfile.read(min(65536, remaining))
        if not chunk:
            break
        chunks.append(chunk)
        remaining -= len(chunk)
    return b"".join(chunks)


class WhisperRequestHandler(BaseHTTPRequestHandler):
    server_version = "DictatorLiberatedWhisper/1.0"
    timeout = 60

    def log_message(self, fmt: str, *args: Any) -> None:
        sys.stderr.write(f"[dictator-liberated-whisper] {self.address_string()} - {fmt % args}\n")
        sys.stderr.flush()

    def _send_json(self, status: int, payload: dict[str, Any]) -> None:
        body = json.dumps(payload, ensure_ascii=False).encode("utf-8")
        try:
            self.send_response(status)
            self.send_header("Content-Type", "application/json; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        except (BrokenPipeError, ConnectionResetError):
            pass

    def do_GET(self) -> None:  # noqa: N802
        parsed = urlparse(self.path)
        if parsed.path == "/health":
            self._send_json(
                HTTPStatus.OK,
                {
                    "ok": True,
                    "engine": "faster-whisper",
                    "model_dir": MODEL_DIR,
                    "model_variant": Path(MODEL_DIR).name,
                    "multilingual": True,
                    "compute_type": COMPUTE_TYPE,
                    "max_bytes": MAX_BYTES,
                    "timeout_secs": TIMEOUT_SECS,
                },
            )
            return
        self._send_json(HTTPStatus.NOT_FOUND, {"ok": False, "error": "not_found"})

    def do_POST(self) -> None:  # noqa: N802
        parsed = urlparse(self.path)
        if parsed.path != "/transcribe":
            self._send_json(HTTPStatus.NOT_FOUND, {"ok": False, "error": "not_found"})
            return

        payload = _read_body_capped(self, MAX_BYTES)
        if payload is None:
            self._send_json(
                HTTPStatus.REQUEST_ENTITY_TOO_LARGE,
                {"ok": False, "error": f"payload exceeds {MAX_BYTES} byte cap"},
            )
            return
        if not payload:
            self._send_json(HTTPStatus.BAD_REQUEST, {"ok": False, "error": "empty audio payload"})
            return

        params = parse_qs(parsed.query)
        language_vals = params.get("language")
        language = _normalize_language(language_vals[0] if language_vals else None)
        fast_vals = params.get("fast")
        fast_mode = bool(
            fast_vals and fast_vals[0].strip().lower() in {"1", "true", "yes"}
        )

        started = time.monotonic()
        if fast_mode and _FINAL_EVENT.is_set():
            self._send_json(
                HTTPStatus.OK,
                {
                    "ok": True,
                    "text": "",
                    "skipped": True,
                    "language": language or "unknown",
                    "duration": 0.0,
                    "elapsed_secs": round(time.monotonic() - started, 3),
                },
            )
            return

        registered_final = False
        if not fast_mode:
            global _FINAL_WAITING
            with _FINAL_LOCK:
                _FINAL_WAITING += 1
                _FINAL_EVENT.set()
                registered_final = True

        try:
            audio_input = _decode_audio_to_float32(payload)
            if audio_input.size == 0:
                self._send_json(
                    HTTPStatus.OK,
                    {
                        "ok": True,
                        "text": "",
                        "language": language or "unknown",
                        "duration": 0.0,
                        "elapsed_secs": round(time.monotonic() - started, 3),
                    },
                )
                return

            if fast_mode and _FINAL_EVENT.is_set():
                self._send_json(
                    HTTPStatus.OK,
                    {
                        "ok": True,
                        "text": "",
                        "skipped": True,
                        "language": language or "unknown",
                        "duration": 0.0,
                        "elapsed_secs": round(time.monotonic() - started, 3),
                    },
                )
                return

            aborted_for_final = False
            with _MODEL_LOCK:
                if fast_mode and _FINAL_EVENT.is_set():
                    aborted_for_final = True
                    parts: list[str] = []
                    info: Any = None
                else:
                    model = _load_model()
                    if fast_mode:
                        segments, info = model.transcribe(
                            audio_input,
                            language=language,
                            vad_filter=True,
                            beam_size=1,
                            best_of=1,
                            temperature=0.0,
                            condition_on_previous_text=False,
                        )
                    else:
                        segments, info = model.transcribe(
                            audio_input,
                            language=language,
                            vad_filter=True,
                            beam_size=FINAL_BEAM_SIZE,
                            best_of=1,
                            temperature=0.0,
                            condition_on_previous_text=False,
                        )
                    parts = []
                    for seg in segments:
                        if fast_mode and _FINAL_EVENT.is_set():
                            aborted_for_final = True
                            break
                        if time.monotonic() - started > TIMEOUT_SECS:
                            raise TimeoutError(f"transcription exceeded {TIMEOUT_SECS}s timeout")
                        text = seg.text.strip()
                        if text:
                            parts.append(text)

            if aborted_for_final:
                self._send_json(
                    HTTPStatus.OK,
                    {
                        "ok": True,
                        "text": "",
                        "skipped": True,
                        "language": language or "unknown",
                        "duration": 0.0,
                        "elapsed_secs": round(time.monotonic() - started, 3),
                    },
                )
                return

            self._send_json(
                HTTPStatus.OK,
                {
                    "ok": True,
                    "text": " ".join(parts),
                    "language": getattr(info, "language", language or "unknown"),
                    "duration": float(getattr(info, "duration", 0.0) or 0.0),
                    "elapsed_secs": round(time.monotonic() - started, 3),
                },
            )
        except (BrokenPipeError, ConnectionResetError):
            return
        except TimeoutError as exc:
            self._send_json(HTTPStatus.GATEWAY_TIMEOUT, {"ok": False, "error": str(exc)})
        except Exception as exc:  # noqa: BLE001
            self._send_json(HTTPStatus.INTERNAL_SERVER_ERROR, {"ok": False, "error": str(exc)})
        finally:
            if registered_final:
                with _FINAL_LOCK:
                    _FINAL_WAITING = max(0, _FINAL_WAITING - 1)
                    if _FINAL_WAITING == 0:
                        _FINAL_EVENT.clear()


def main() -> int:
    server = ThreadingHTTPServer((HOST, PORT), WhisperRequestHandler)
    server.daemon_threads = True

    def _shutdown(_signum: int, _frame: Any) -> None:
        threading.Thread(target=server.shutdown, daemon=True).start()

    signal.signal(signal.SIGTERM, _shutdown)
    signal.signal(signal.SIGINT, _shutdown)

    sys.stderr.write(f"[dictator-liberated-whisper] listening on http://{HOST}:{PORT} model={MODEL_DIR}\n")
    sys.stderr.flush()

    def _warm_model() -> None:
        try:
            with _MODEL_LOCK:
                _load_model()
            sys.stderr.write(f"[dictator-liberated-whisper] model pre-warmed: {MODEL_DIR}\n")
            sys.stderr.flush()
        except Exception as exc:  # noqa: BLE001
            sys.stderr.write(f"[dictator-liberated-whisper] model pre-warm failed: {exc}\n")
            sys.stderr.flush()

    threading.Thread(target=_warm_model, daemon=True).start()
    try:
        server.serve_forever(poll_interval=0.5)
    finally:
        server.server_close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
