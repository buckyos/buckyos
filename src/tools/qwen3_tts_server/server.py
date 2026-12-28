#!/usr/bin/env python3
"""Minimal local Qwen3-TTS voice-clone server (vLLM-Omni speech API subset). See README.md."""

import os

os.environ["HF_HUB_OFFLINE"] = "1"
os.environ["TRANSFORMERS_OFFLINE"] = "1"
os.environ["HF_HUB_DISABLE_TELEMETRY"] = "1"
os.environ["HF_HUB_DISABLE_IMPLICIT_TOKEN"] = "1"
os.environ["DO_NOT_TRACK"] = "1"
os.environ["TRANSFORMERS_VERBOSITY"] = "error"
os.environ.setdefault("TOKENIZERS_PARALLELISM", "false")

import argparse
import hmac
import importlib.machinery
import io
import json
import logging
import re
import secrets
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import traceback
import types
import wave
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Optional

import numpy as np

log = logging.getLogger("qwen3_tts_server")

DEFAULT_MODEL_NAME = "Qwen/Qwen3-TTS-12Hz-1.7B-Base"
VOICE_NAME_RE = re.compile(r"^[A-Za-z0-9_-]{1,64}$")
MAX_AUDIO_BYTES = 10 * 1024 * 1024
MAX_VOICE_REQUEST_BYTES = MAX_AUDIO_BYTES + 256 * 1024
MAX_JSON_REQUEST_BYTES = 1024 * 1024
MAX_FIELD_CHARS = {"consent": 1024, "speaker_description": 1024, "ref_text": 4096}
MIN_REF_SECONDS = 1.0
OUTPUT_SAMPLE_RATE = 24000
PROMPT_FORMAT = "qwen3-tts-voice-clone-prompt/1"

LANGUAGES = [
    "Auto", "Chinese", "English", "Japanese", "Korean", "German",
    "French", "Russian", "Portuguese", "Spanish", "Italian",
]
LANGUAGE_BY_LOWER = {name.lower(): name for name in LANGUAGES}

MIME_BY_EXT = {
    ".wav": "audio/wav", ".mp3": "audio/mpeg", ".flac": "audio/flac",
    ".ogg": "audio/ogg", ".oga": "audio/ogg", ".opus": "audio/ogg",
    ".m4a": "audio/mp4", ".mp4": "audio/mp4", ".aac": "audio/aac",
    ".webm": "audio/webm",
}


class ApiError(Exception):
    def __init__(self, status: int, message: str, err_type: str = "invalid_request_error"):
        super().__init__(message)
        self.status = status
        self.message = message
        self.err_type = err_type


class BodyTooLarge(Exception):
    pass


class VoiceError(Exception):
    def __init__(self, status: int, message: str):
        super().__init__(message)
        self.status = status
        self.message = message


class _BlockedModule(types.ModuleType):
    def __getattr__(self, attr):
        if attr.startswith("__"):
            raise AttributeError(attr)
        raise ImportError(
            f"{self.__name__} is deliberately not loaded: qwen-tts only needs it for the 25 Hz tokenizer, "
            "and importing onnxruntime makes it send telemetry to Microsoft")


def block_unused_qwen_tts_imports() -> None:
    for name in ("onnxruntime", "sox"):
        module = _BlockedModule(name)
        module.__spec__ = importlib.machinery.ModuleSpec(name, None)
        sys.modules[name] = module


def describe_exception(exc: BaseException) -> str:
    frames = traceback.extract_tb(exc.__traceback__)
    where = " <- ".join(f"{Path(f.filename).name}:{f.lineno}:{f.name}" for f in reversed(frames[-6:]))
    return f"{type(exc).__name__} at {where}"


def _to_mono_float32(audio: np.ndarray) -> np.ndarray:
    if audio.ndim > 1:
        audio = audio.mean(axis=1)
    return np.ascontiguousarray(audio, dtype=np.float32)


def _decode_with_soundfile(data: bytes, max_seconds: float) -> Optional[tuple[np.ndarray, int]]:
    import soundfile as sf

    try:
        with sf.SoundFile(io.BytesIO(data)) as f:
            sr = int(f.samplerate)
            if f.frames > 0 and f.frames / sr > max_seconds + 1:
                raise VoiceError(400, f"audio_sample is longer than {max_seconds:g} seconds")
            audio = f.read(dtype="float32", always_2d=True)
    except VoiceError:
        raise
    except Exception:
        return None
    return _to_mono_float32(audio), sr


def _run_ffmpeg(ffmpeg: str, src: str, stdin_data: Optional[bytes], max_seconds: float,
                pass_fds: tuple[int, ...] = ()) -> Optional[np.ndarray]:
    cmd = [
        ffmpeg, "-hide_banner", "-nostats", "-loglevel", "error",
        "-protocol_whitelist", "file,pipe,fd",
        "-i", src,
        "-t", f"{max_seconds + 1:g}",
        "-vn", "-ac", "1", "-ar", str(OUTPUT_SAMPLE_RATE),
        "-f", "f32le", "pipe:1",
    ]
    try:
        proc = subprocess.run(
            cmd, input=stdin_data, stdin=None if stdin_data is not None else subprocess.DEVNULL,
            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=120, pass_fds=pass_fds,
        )
    except (OSError, subprocess.TimeoutExpired):
        return None
    if proc.returncode != 0 or len(proc.stdout) < 4:
        return None
    return np.frombuffer(proc.stdout, dtype="<f4").astype(np.float32)


def _decode_with_ffmpeg(data: bytes, ffmpeg: Optional[str], max_seconds: float) -> Optional[tuple[np.ndarray, int]]:
    if not ffmpeg:
        return None
    audio = _run_ffmpeg(ffmpeg, "pipe:0", data, max_seconds)
    if audio is not None:
        return audio, OUTPUT_SAMPLE_RATE
    if hasattr(os, "memfd_create"):
        fd = os.memfd_create("qwen3-tts-upload", 0)
        try:
            os.write(fd, data)
            os.lseek(fd, 0, os.SEEK_SET)
            audio = _run_ffmpeg(ffmpeg, f"file:/proc/self/fd/{fd}", None, max_seconds, pass_fds=(fd,))
        finally:
            os.close(fd)
        return None if audio is None else (audio, OUTPUT_SAMPLE_RATE)
    tmp_dir = tempfile.mkdtemp(prefix="qwen3-tts-")
    try:
        path = os.path.join(tmp_dir, "upload")
        with open(path, "wb") as f:
            f.write(data)
        audio = _run_ffmpeg(ffmpeg, f"file:{path}", None, max_seconds)
    finally:
        shutil.rmtree(tmp_dir, ignore_errors=True)
    return None if audio is None else (audio, OUTPUT_SAMPLE_RATE)


def decode_audio(data: bytes, ffmpeg: Optional[str], max_seconds: float) -> tuple[np.ndarray, int]:
    decoded = _decode_with_soundfile(data, max_seconds) or _decode_with_ffmpeg(data, ffmpeg, max_seconds)
    if decoded is None:
        raise VoiceError(400, "audio_sample could not be decoded (supported: wav, mp3, flac, ogg, m4a, webm)")
    audio, sr = decoded
    seconds = audio.shape[0] / sr
    if seconds > max_seconds:
        raise VoiceError(400, f"audio_sample is longer than {max_seconds:g} seconds")
    if seconds < MIN_REF_SECONDS:
        raise VoiceError(400, f"audio_sample is shorter than {MIN_REF_SECONDS:g} second")
    if not np.isfinite(audio).all() or float(np.max(np.abs(audio))) < 1e-4:
        raise VoiceError(400, "audio_sample is silent or invalid")
    return audio, sr


def guess_mime_type(content_type: Optional[str], filename: Optional[str]) -> str:
    ct = (content_type or "").split(";")[0].strip().lower()
    if ct != "application/octet-stream" and re.fullmatch(r"[a-z]+/[a-z0-9.+-]{1,64}", ct):
        return ct
    ext = Path(filename or "").suffix.lower()
    return MIME_BY_EXT.get(ext, "application/octet-stream")


def encode_wav(pcm16: bytes, sample_rate: int) -> bytes:
    buf = io.BytesIO()
    with wave.open(buf, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(sample_rate)
        w.writeframes(pcm16)
    return buf.getvalue()


@dataclass
class SpeechResult:
    pcm16: bytes
    seconds: float
    truncated: bool
    wait_seconds: float
    gen_seconds: float


class Engine:
    def __init__(self, args: argparse.Namespace):
        block_unused_qwen_tts_imports()
        import torch
        from qwen_tts import Qwen3TTSModel, VoiceClonePromptItem

        self.torch = torch
        self.PromptItem = VoiceClonePromptItem
        self.served_model_name: str = args.served_model_name
        self.voices_dir = Path(args.voices_dir).resolve()
        self.max_voices: int = args.max_voices
        self.max_ref_seconds: float = args.max_ref_seconds
        self.default_max_new_tokens: int = args.max_new_tokens
        self.ffmpeg = args.ffmpeg if args.ffmpeg and os.path.exists(args.ffmpeg) else shutil.which("ffmpeg")
        self.created = int(time.time())

        self.model_lock = threading.Lock()
        self.registry_lock = threading.Lock()
        self.cache: dict[str, Any] = {}

        self.voices_dir.mkdir(parents=True, exist_ok=True)
        os.chmod(self.voices_dir, 0o700)
        for stale in self.voices_dir.glob(".tmp-*"):
            shutil.rmtree(stale, ignore_errors=True)

        if args.threads > 0:
            torch.set_num_threads(args.threads)
        dtype = {"float32": torch.float32, "bfloat16": torch.bfloat16, "float16": torch.float16}[args.dtype]
        model_path = Path(args.model_path)
        if not (model_path / "config.json").is_file():
            raise SystemExit(f"--model-path {model_path} is not a local model directory (config.json missing)")
        if not (model_path / "speech_tokenizer" / "config.json").is_file():
            raise SystemExit(f"{model_path}/speech_tokenizer/config.json missing (download the full repo)")

        t0 = time.monotonic()
        self.tts = Qwen3TTSModel.from_pretrained(
            str(model_path), device_map=args.device, dtype=dtype, local_files_only=True,
        )
        self.load_seconds = time.monotonic() - t0
        m = self.tts.model
        if m.tts_model_type != "base":
            raise SystemExit(f"model type is {m.tts_model_type!r}; this server needs a *-Base (voice clone) model")
        self.model_size = str(m.tts_model_size)
        self.tokenizer_type = str(m.tokenizer_type)
        self.supported_languages = {str(x).lower() for x in (m.get_supported_languages() or [])}
        self.upsample = int(self.tts.model.speech_tokenizer.get_decode_upsample_rate())
        log.info("model loaded in %.1fs (size=%s dtype=%s device=%s threads=%d)",
                 self.load_seconds, self.model_size, args.dtype, args.device, torch.get_num_threads())

    def _voice_dir(self, name: str) -> Path:
        return self.voices_dir / name

    def _read_meta(self, name: str) -> Optional[dict]:
        try:
            with open(self._voice_dir(name) / "voice.json", encoding="utf-8") as f:
                meta = json.load(f)
        except (OSError, ValueError):
            return None
        return meta if isinstance(meta, dict) else None

    def list_voices(self) -> list[dict]:
        out = []
        with self.registry_lock:
            for entry in sorted(self.voices_dir.iterdir()):
                if entry.name.startswith(".") or not entry.is_dir() or not VOICE_NAME_RE.match(entry.name):
                    continue
                meta = self._read_meta(entry.name)
                if meta is not None:
                    out.append(public_voice(meta))
        return out

    def voice_exists(self, name: str) -> bool:
        return (self._voice_dir(name) / "voice.json").is_file()

    def count_voices(self) -> int:
        return sum(1 for e in self.voices_dir.iterdir()
                   if not e.name.startswith(".") and (e / "voice.json").is_file())

    def delete_voice(self, name: str) -> bool:
        with self.registry_lock:
            self.cache.pop(name, None)
            path = self._voice_dir(name)
            if not (path / "voice.json").is_file():
                return False
            trash = self.voices_dir / f".tmp-del-{name}-{secrets.token_hex(4)}"
            os.rename(path, trash)
        shutil.rmtree(trash, ignore_errors=True)
        return True

    def register_voice(self, name: str, audio_bytes: bytes, mime_type: str, consent: str,
                       ref_text: Optional[str], speaker_description: Optional[str]) -> tuple[dict, dict]:
        from safetensors.torch import save_file

        if self.voice_exists(name):
            raise VoiceError(400, f"Voice '{name}' already exists (names are immutable; delete it first)")
        if self.count_voices() >= self.max_voices:
            raise VoiceError(400, f"Too many uploaded voices (limit {self.max_voices})")

        t0 = time.monotonic()
        audio, sr = decode_audio(audio_bytes, self.ffmpeg, self.max_ref_seconds)
        ref_seconds = audio.shape[0] / sr
        x_vector_only = ref_text is None
        t1 = time.monotonic()
        with self.model_lock:
            t2 = time.monotonic()
            items = self.tts.create_voice_clone_prompt(
                ref_audio=(audio, sr), ref_text=ref_text, x_vector_only_mode=x_vector_only,
            )
            t3 = time.monotonic()
        del audio
        item = items[0]

        tensors = {"ref_spk_embedding": item.ref_spk_embedding.detach().to("cpu", self.torch.float32).contiguous()}
        if item.ref_code is not None:
            tensors["ref_code"] = item.ref_code.detach().to("cpu", self.torch.int64).contiguous()
        prompt_meta = {
            "format": PROMPT_FORMAT,
            "x_vector_only_mode": json.dumps(bool(item.x_vector_only_mode)),
            "icl_mode": json.dumps(bool(item.icl_mode)),
            "ref_text": json.dumps(item.ref_text),
            "tts_model_size": self.model_size,
            "tokenizer_type": self.tokenizer_type,
        }
        meta = {
            "name": name,
            "consent": consent,
            "created_at": int(time.time()),
            "mime_type": mime_type,
            "file_size": len(audio_bytes),
            "speaker_description": speaker_description,
            "mode": "x_vector_only" if x_vector_only else "icl",
            "ref_seconds": round(ref_seconds, 3),
            "model": self.served_model_name,
            "tts_model_size": self.model_size,
        }

        tmp = Path(tempfile.mkdtemp(prefix=f".tmp-{name}-", dir=self.voices_dir))
        try:
            save_file(tensors, str(tmp / "prompt.safetensors"), metadata=prompt_meta)
            with open(tmp / "voice.json", "w", encoding="utf-8") as f:
                json.dump(meta, f, ensure_ascii=False, indent=1)
                f.flush()
                os.fsync(f.fileno())
            for p in tmp.iterdir():
                os.chmod(p, 0o600)
            with self.registry_lock:
                if self.voice_exists(name):
                    raise VoiceError(400, f"Voice '{name}' already exists (names are immutable; delete it first)")
                os.rename(tmp, self._voice_dir(name))
                self.cache[name] = item
        finally:
            if tmp.exists():
                shutil.rmtree(tmp, ignore_errors=True)
        try:
            dir_fd = os.open(self.voices_dir, os.O_RDONLY)
            try:
                os.fsync(dir_fd)
            finally:
                os.close(dir_fd)
        except OSError:
            pass
        timing = {"decode": t1 - t0, "wait": t2 - t1, "prompt": t3 - t2,
                  "ref_seconds": ref_seconds, "mode": meta["mode"]}
        return public_voice(meta), timing

    def load_prompt(self, name: str):
        from safetensors import safe_open

        with self.registry_lock:
            cached = self.cache.get(name)
            if cached is not None:
                return cached
            path = self._voice_dir(name) / "prompt.safetensors"
            if not path.is_file():
                return None
            with safe_open(str(path), framework="pt") as f:
                md = f.metadata() or {}
                if md.get("format") != PROMPT_FORMAT:
                    raise ApiError(400, f"Voice '{name}' has an unsupported prompt format")
                if md.get("tts_model_size") != self.model_size or md.get("tokenizer_type") != self.tokenizer_type:
                    raise ApiError(400, f"Voice '{name}' was registered with a different model "
                                        f"({md.get('tts_model_size')}); register it again for this model")
                spk = f.get_tensor("ref_spk_embedding")
                code = f.get_tensor("ref_code") if "ref_code" in f.keys() else None
            item = self.PromptItem(
                ref_code=code,
                ref_spk_embedding=spk,
                x_vector_only_mode=json.loads(md["x_vector_only_mode"]),
                icl_mode=json.loads(md["icl_mode"]),
                ref_text=json.loads(md["ref_text"]),
            )
            self.cache[name] = item
            return item

    def synthesize(self, text: str, language: str, item, max_new_tokens: int,
                   seed: Optional[int], non_streaming_mode: Optional[bool]) -> SpeechResult:
        t0 = time.monotonic()
        with self.model_lock:
            t1 = time.monotonic()
            if seed is not None:
                self.torch.manual_seed(seed)
            wavs, sr = self.tts.generate_voice_clone(
                text=text, language=language, voice_clone_prompt=[item],
                non_streaming_mode=bool(non_streaming_mode) if non_streaming_mode is not None else False,
                max_new_tokens=max_new_tokens,
            )
            t2 = time.monotonic()
        wav = np.asarray(wavs[0], dtype=np.float32).reshape(-1)
        if sr != OUTPUT_SAMPLE_RATE:
            import librosa
            wav = librosa.resample(wav, orig_sr=sr, target_sr=OUTPUT_SAMPLE_RATE)
        pcm16 = (np.clip(wav, -1.0, 1.0) * 32767.0).round().astype("<i2").tobytes()
        frames = wav.shape[0] / self.upsample
        return SpeechResult(pcm16=pcm16, seconds=wav.shape[0] / OUTPUT_SAMPLE_RATE,
                            truncated=frames >= max_new_tokens - 1, wait_seconds=t1 - t0, gen_seconds=t2 - t1)


def public_voice(meta: dict) -> dict:
    out = {k: meta.get(k) for k in ("name", "consent", "created_at", "mime_type", "file_size")}
    if meta.get("speaker_description"):
        out["speaker_description"] = meta["speaker_description"]
    return out


def build_app(engine: Engine, api_key: Optional[str]):
    from fastapi import FastAPI, Request
    from fastapi.exceptions import RequestValidationError
    from fastapi.responses import JSONResponse, Response
    from starlette.datastructures import UploadFile
    from starlette.exceptions import HTTPException as StarletteHTTPException
    from starlette.formparsers import MultiPartParser
    from starlette.concurrency import run_in_threadpool

    MultiPartParser.spool_max_size = MAX_VOICE_REQUEST_BYTES + 1

    app = FastAPI(docs_url=None, redoc_url=None, openapi_url=None)

    def api_error(status: int, message: str, err_type: str = "invalid_request_error", headers=None):
        return JSONResponse(status_code=status, headers=headers, content={
            "error": {"message": message, "type": err_type, "param": None, "code": status}})

    def voice_error(status: int, message: str):
        return JSONResponse(status_code=status, content={"success": False, "error": message})

    @app.exception_handler(ApiError)
    async def _api_error(_req, exc: ApiError):
        return api_error(exc.status, exc.message, exc.err_type)

    @app.exception_handler(VoiceError)
    async def _voice_error(_req, exc: VoiceError):
        return voice_error(exc.status, exc.message)

    @app.exception_handler(RequestValidationError)
    async def _validation(_req, _exc):
        return api_error(422, "Invalid request")

    @app.exception_handler(StarletteHTTPException)
    async def _http(_req, exc: StarletteHTTPException):
        msg = {404: "Not found", 405: "Method not allowed"}.get(exc.status_code, "Request failed")
        return api_error(exc.status_code, msg)

    @app.exception_handler(Exception)
    async def _unhandled(_req, _exc):
        return api_error(500, "Internal server error", "server_error")

    @app.exception_handler(BodyTooLarge)
    async def _too_large(req: Request, _exc):
        if req.url.path == "/v1/audio/voices":
            return voice_error(400, "audio_sample exceeds the 10 MiB limit")
        return api_error(413, "Request body too large")

    async def asgi_guard(scope, receive, send, inner):
        if scope["type"] != "http":
            return await inner(scope, receive, send)
        method, path = scope["method"], scope["path"]
        start = time.monotonic()
        state = {"status": 0}
        extra = scope.setdefault("qwen_log", {})

        async def send_wrapper(message):
            if message["type"] == "http.response.start":
                state["status"] = message["status"]
            await send(message)

        async def respond(resp):
            await resp(scope, receive, send_wrapper)

        try:
            if api_key and path.startswith("/v1"):
                auth = ""
                for k, v in scope.get("headers", []):
                    if k == b"authorization":
                        auth = v.decode("latin-1")
                        break
                token = auth[7:].strip() if auth[:7].lower() == "bearer " else ""
                if not hmac.compare_digest(token.encode(), api_key.encode()):
                    return await respond(api_error(401, "Invalid or missing API key", "authentication_error",
                                                   headers={"WWW-Authenticate": "Bearer"}))

            limit = MAX_VOICE_REQUEST_BYTES if path == "/v1/audio/voices" else MAX_JSON_REQUEST_BYTES
            too_large = (voice_error(400, "audio_sample exceeds the 10 MiB limit")
                         if path == "/v1/audio/voices" else api_error(413, "Request body too large"))
            for k, v in scope.get("headers", []):
                if k == b"content-length":
                    try:
                        if int(v) > limit:
                            return await respond(too_large)
                    except ValueError:
                        return await respond(api_error(400, "Bad Content-Length"))
            received = 0

            async def limited_receive():
                nonlocal received
                message = await receive()
                if message["type"] == "http.request":
                    received += len(message.get("body", b""))
                    if received > limit:
                        raise BodyTooLarge()
                return message

            try:
                await inner(scope, limited_receive, send_wrapper)
            except BodyTooLarge:
                if state["status"] == 0:
                    await respond(too_large)
            except Exception as exc:
                log.error("%s %s unhandled: %s", method, path, describe_exception(exc))
                if state["status"] == 0:
                    await respond(api_error(500, "Internal server error", "server_error"))
        finally:
            parts = [f"{method} {path} {state['status']} {1000 * (time.monotonic() - start):.0f}ms"]
            for key in ("voice", "chars", "audio_s", "wait_s", "gen_s", "rtf", "ref_s", "mode"):
                if key in extra:
                    val = extra[key]
                    parts.append(f"{key}={val:.2f}" if isinstance(val, float) else f"{key}={val}")
            log.info(" ".join(parts))

    fastapi_call = app.__call__

    async def guarded_app(scope, receive, send):
        await asgi_guard(scope, receive, send, fastapi_call)

    def note(request: Request, **kw):
        request.scope.setdefault("qwen_log", {}).update(kw)

    @app.get("/health")
    async def health():
        return Response(status_code=200)

    @app.get("/v1/models")
    async def models():
        return {"object": "list", "data": [{
            "id": engine.served_model_name, "object": "model",
            "created": engine.created, "owned_by": "qwen"}]}

    @app.get("/v1/audio/voices")
    async def list_voices():
        voices = await run_in_threadpool(engine.list_voices)
        return {"voices": [v["name"] for v in voices], "uploaded_voices": voices}

    @app.delete("/v1/audio/voices/{name}")
    async def delete_voice(name: str, request: Request):
        if not VOICE_NAME_RE.match(name):
            return voice_error(404, "Voice not found")
        note(request, voice=name)
        if not await run_in_threadpool(engine.delete_voice, name):
            return voice_error(404, f"Voice '{name}' not found")
        return {"success": True, "message": f"Voice '{name}' deleted successfully"}

    @app.post("/v1/audio/voices")
    async def upload_voice(request: Request):
        ctype = request.headers.get("content-type", "")
        if not ctype.lower().startswith("multipart/form-data"):
            raise VoiceError(400, "Expected multipart/form-data")
        try:
            form = await request.form(max_files=1, max_fields=8, max_part_size=64 * 1024)
        except BodyTooLarge:
            raise
        except Exception:
            raise VoiceError(400, "Malformed multipart body")
        try:
            def text_field(key: str, required: bool) -> Optional[str]:
                val = form.get(key)
                if isinstance(val, UploadFile) or (val is None and required):
                    raise VoiceError(400, f"Field '{key}' is required" if val is None
                                     else f"Field '{key}' must be a string")
                if val is None:
                    return None
                val = str(val)
                if len(val) > MAX_FIELD_CHARS.get(key, 64):
                    raise VoiceError(400, f"Field '{key}' is too long")
                return val

            name = text_field("name", True)
            if not VOICE_NAME_RE.match(name):
                raise VoiceError(400, "Field 'name' must match ^[A-Za-z0-9_-]{1,64}$")
            note(request, voice=name)
            consent = text_field("consent", True)
            if not consent.strip():
                raise VoiceError(400, "Field 'consent' must not be empty")
            ref_text = text_field("ref_text", False)
            if ref_text is not None and not ref_text.strip():
                ref_text = None
            speaker_description = text_field("speaker_description", False) or None

            upload = form.get("audio_sample")
            if not isinstance(upload, UploadFile):
                raise VoiceError(400, "Field 'audio_sample' (file) is required")
            audio_bytes = await upload.read(MAX_AUDIO_BYTES + 1)
            if len(audio_bytes) > MAX_AUDIO_BYTES:
                raise VoiceError(400, "audio_sample exceeds the 10 MiB limit")
            if not audio_bytes:
                raise VoiceError(400, "audio_sample is empty")
            mime_type = guess_mime_type(upload.content_type, upload.filename)
        finally:
            await form.close()

        try:
            voice, timing = await run_in_threadpool(
                engine.register_voice, name, audio_bytes, mime_type, consent, ref_text, speaker_description)
        except VoiceError:
            raise
        except ValueError as exc:
            log.warning("voice registration rejected: %s", describe_exception(exc))
            raise VoiceError(422, "Could not build a voice prompt from this recording")
        note(request, ref_s=timing["ref_seconds"], mode=timing["mode"], wait_s=timing["wait"], gen_s=timing["prompt"])
        return {"success": True, "voice": voice}

    @app.post("/v1/audio/speech")
    async def speech(request: Request):
        try:
            body = json.loads(await request.body())
        except ValueError:
            raise ApiError(400, "Request body must be JSON")
        if not isinstance(body, dict):
            raise ApiError(400, "Request body must be a JSON object")

        model = body.get("model")
        if model is not None and model != engine.served_model_name:
            raise ApiError(404, "The requested model does not exist on this server")
        text = body.get("input")
        if not isinstance(text, str) or not text.strip():
            raise ApiError(400, "'input' must be a non-empty string")
        voice = body.get("voice")
        if not isinstance(voice, str) or not voice:
            raise ApiError(400, "'voice' is required")
        if not VOICE_NAME_RE.match(voice):
            raise ApiError(404, "Voice not found")
        note(request, voice=voice, chars=len(text))

        language = body.get("language")
        if language is None or language == "":
            language = "Auto"
        if not isinstance(language, str) or language.lower() not in LANGUAGE_BY_LOWER or (
                language.lower() != "auto" and language.lower() not in engine.supported_languages):
            raise ApiError(400, f"Unsupported 'language'; expected one of {', '.join(LANGUAGES)}")
        language = LANGUAGE_BY_LOWER[language.lower()]

        fmt = body.get("response_format") or "wav"
        if fmt not in ("wav", "pcm"):
            raise ApiError(400, "Unsupported 'response_format'; this server supports wav and pcm")
        speed = body.get("speed")
        if speed is not None and (isinstance(speed, bool) or not isinstance(speed, (int, float)) or speed != 1.0):
            raise ApiError(400, "Only speed=1.0 is supported")
        task_type = body.get("task_type")
        if task_type not in (None, "Base"):
            raise ApiError(400, "Only task_type 'Base' is supported")
        instructions = body.get("instructions")
        if instructions not in (None, ""):
            raise ApiError(400, "'instructions' is not supported by the Base (voice clone) model")
        sample_rate = body.get("sample_rate")
        if sample_rate not in (None, OUTPUT_SAMPLE_RATE):
            raise ApiError(400, "Only sample_rate 24000 is supported")
        if body.get("stream") not in (None, False) or body.get("stream_format") is not None:
            raise ApiError(400, "Streaming is not supported by this server")
        for key in ("ref_audio", "ref_text", "x_vector_only_mode", "extra_params"):
            if body.get(key) not in (None, {}, ""):
                raise ApiError(400, f"'{key}' is not supported; register the voice via /v1/audio/voices")
        max_new_tokens = body.get("max_new_tokens")
        if max_new_tokens is None:
            max_new_tokens = engine.default_max_new_tokens
        if isinstance(max_new_tokens, bool) or not isinstance(max_new_tokens, int) or not 1 <= max_new_tokens <= 8192:
            raise ApiError(400, "'max_new_tokens' must be an integer in [1, 8192]")
        seed = body.get("seed")
        if seed is not None and (isinstance(seed, bool) or not isinstance(seed, int) or seed < 0):
            raise ApiError(400, "'seed' must be a non-negative integer")
        non_streaming_mode = body.get("non_streaming_mode")
        if non_streaming_mode is not None and not isinstance(non_streaming_mode, bool):
            raise ApiError(400, "'non_streaming_mode' must be a boolean")
        del body

        item = await run_in_threadpool(engine.load_prompt, voice)
        if item is None:
            raise ApiError(404, f"Voice '{voice}' not found")

        try:
            result = await run_in_threadpool(
                engine.synthesize, text, language, item, max_new_tokens, seed, non_streaming_mode)
        except (ValueError, NotImplementedError) as exc:
            log.warning("synthesis rejected: %s", describe_exception(exc))
            raise ApiError(400, "The model rejected this request")
        note(request, audio_s=result.seconds, wait_s=result.wait_seconds, gen_s=result.gen_seconds,
             rtf=result.gen_seconds / max(result.seconds, 1e-6))

        headers = {
            "x-audio-sample-rate": str(OUTPUT_SAMPLE_RATE),
            "x-audio-channels": "1",
            "x-audio-duration-seconds": f"{result.seconds:.3f}",
            "x-audio-truncated": "true" if result.truncated else "false",
        }
        if fmt == "pcm":
            return Response(content=result.pcm16, media_type="audio/pcm", headers=headers)
        return Response(content=encode_wav(result.pcm16, OUTPUT_SAMPLE_RATE), media_type="audio/wav",
                        headers=headers)

    return guarded_app


def parse_args(argv=None) -> argparse.Namespace:
    p = argparse.ArgumentParser(description="Minimal local Qwen3-TTS voice-clone server (vLLM-Omni speech API subset)")
    p.add_argument("--model-path", required=True, help="local directory of a Qwen3-TTS *-Base model "
                   "(must contain speech_tokenizer/)")
    p.add_argument("--served-model-name", default=DEFAULT_MODEL_NAME)
    p.add_argument("--voices-dir", default="./voices")
    p.add_argument("--host", default="127.0.0.1")
    p.add_argument("--port", type=int, default=8091)
    p.add_argument("--device", default="cpu")
    p.add_argument("--dtype", default="float32", choices=["float32", "bfloat16", "float16"],
                   help="float32 is fastest on most CPUs (see README)")
    p.add_argument("--threads", type=int, default=0, help="torch intra-op threads (0 = torch default)")
    p.add_argument("--api-key", default=os.environ.get("QWEN_TTS_API_KEY"),
                   help="require 'Authorization: Bearer <key>' (default: $QWEN_TTS_API_KEY)")
    p.add_argument("--max-ref-seconds", type=float, default=60.0,
                   help="reject registration recordings longer than this")
    p.add_argument("--max-new-tokens", type=int, default=2048,
                   help="default codec-token budget per request (12.5 tokens = 1 s of audio)")
    p.add_argument("--max-voices", type=int, default=1000)
    p.add_argument("--ffmpeg", default="/usr/bin/ffmpeg", help="ffmpeg used for m4a/webm/etc. (PATH lookup if missing)")
    p.add_argument("--log-level", default="info")
    return p.parse_args(argv)


def main(argv=None) -> None:
    args = parse_args(argv)
    logging.basicConfig(level=args.log_level.upper(), stream=sys.stderr,
                        format="%(asctime)s %(levelname)s %(name)s: %(message)s")
    for noisy in ("transformers", "huggingface_hub", "urllib3", "multipart", "python_multipart", "qwen_tts"):
        logging.getLogger(noisy).setLevel(logging.ERROR)

    engine = Engine(args)
    app = build_app(engine, args.api_key or None)

    import uvicorn

    log.info("serving %s on http://%s:%d (auth %s, voices in %s)", engine.served_model_name, args.host,
             args.port, "on" if args.api_key else "OFF", engine.voices_dir)
    uvicorn.run(app, host=args.host, port=args.port, access_log=False, log_level=args.log_level,
                server_header=False)


if __name__ == "__main__":
    main()
