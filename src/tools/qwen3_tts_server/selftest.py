#!/usr/bin/env python3
"""Self-test for a running qwen3_tts_server (stdlib only).

Flow: register a voice from a recording + transcript, list it, synthesize one
English and one Japanese sentence, delete the voice, and check that synthesis
then returns 404. Also checks auth and a few validation errors.

  python3 selftest.py --api-key KEY --ref-audio ref.wav --ref-text "..." \
      --out-en out_en.wav --out-ja out_ja.wav

Use --skip-register / --skip-delete to split the flow around a server restart
(persistence check).
"""

from __future__ import annotations

import argparse
import io
import json
import sys
import time
import urllib.error
import urllib.request
import uuid
import wave

EN_TEXT = "When she blew out the candles, everyone started clapping."
JA_TEXT = "ろうそくを吹き消すと、みんなが拍手しました。"


class Client:
    def __init__(self, base_url: str, api_key: str | None, timeout: float):
        self.base = base_url.rstrip("/")
        self.api_key = api_key
        self.timeout = timeout

    def request(self, method: str, path: str, body: bytes | None = None,
                content_type: str | None = None, auth: bool = True):
        req = urllib.request.Request(self.base + path, data=body, method=method)
        if content_type:
            req.add_header("Content-Type", content_type)
        if auth and self.api_key:
            req.add_header("Authorization", f"Bearer {self.api_key}")
        try:
            with urllib.request.urlopen(req, timeout=self.timeout) as resp:
                return resp.status, dict(resp.headers), resp.read()
        except urllib.error.HTTPError as err:
            return err.code, dict(err.headers), err.read()

    def json(self, method: str, path: str, payload=None, auth: bool = True):
        body = json.dumps(payload).encode() if payload is not None else None
        status, headers, data = self.request(method, path, body, "application/json" if body else None, auth)
        return status, headers, data

    def upload_voice(self, fields: dict[str, str], audio: bytes, filename: str, mime: str):
        boundary = uuid.uuid4().hex
        out = io.BytesIO()
        for key, val in fields.items():
            out.write(f"--{boundary}\r\nContent-Disposition: form-data; name=\"{key}\"\r\n\r\n".encode())
            out.write(val.encode("utf-8") + b"\r\n")
        out.write(f"--{boundary}\r\nContent-Disposition: form-data; name=\"audio_sample\"; "
                  f"filename=\"{filename}\"\r\nContent-Type: {mime}\r\n\r\n".encode())
        out.write(audio + b"\r\n")
        out.write(f"--{boundary}--\r\n".encode())
        return self.request("POST", "/v1/audio/voices", out.getvalue(),
                            f"multipart/form-data; boundary={boundary}")


FAILURES: list[str] = []


def check(cond: bool, what: str) -> None:
    print(("ok   " if cond else "FAIL ") + what, flush=True)
    if not cond:
        FAILURES.append(what)


def wav_info(data: bytes) -> tuple[int, int, int, float]:
    with wave.open(io.BytesIO(data)) as w:
        return w.getframerate(), w.getnchannels(), w.getsampwidth(), w.getnframes() / w.getframerate()


def synthesize(c: Client, model: str, voice: str, text: str, language: str, out_path: str | None,
               fmt: str = "wav"):
    t0 = time.monotonic()
    status, headers, data = c.json("POST", "/v1/audio/speech", {
        "model": model, "input": text, "voice": voice, "language": language, "response_format": fmt})
    dt = time.monotonic() - t0
    check(status == 200, f"speech {language} -> 200 (got {status})")
    if status != 200:
        print("     body:", data[:300])
        return
    ctype = headers.get("Content-Type") or headers.get("content-type")
    if fmt == "wav":
        sr, ch, sw, secs = wav_info(data)
        check(ctype == "audio/wav", f"speech {language} content-type audio/wav (got {ctype})")
        check((sr, ch, sw) == (24000, 1, 2), f"speech {language} is 24 kHz mono 16-bit (got {sr}/{ch}/{sw * 8})")
    else:
        secs = len(data) / 2 / 24000
        check(ctype == "audio/pcm", f"speech {language} content-type audio/pcm (got {ctype})")
    check(secs > 1.0, f"speech {language} has non-trivial length ({secs:.2f}s)")
    print(f"     {language}: {secs:.2f}s audio in {dt:.1f}s wall, RTF {dt / max(secs, 1e-6):.2f}")
    if out_path:
        with open(out_path, "wb") as f:
            f.write(data)
        print(f"     saved {out_path}")


def main() -> int:
    p = argparse.ArgumentParser()
    p.add_argument("--base-url", default="http://127.0.0.1:8091")
    p.add_argument("--api-key")
    p.add_argument("--model", default="Qwen/Qwen3-TTS-12Hz-1.7B-Base")
    p.add_argument("--voice", default="selftest_voice")
    p.add_argument("--ref-audio")
    p.add_argument("--ref-text")
    p.add_argument("--out-en")
    p.add_argument("--out-ja")
    p.add_argument("--skip-register", action="store_true", help="voice already exists (after a restart)")
    p.add_argument("--skip-delete", action="store_true", help="keep the voice (to test persistence)")
    p.add_argument("--timeout", type=float, default=900)
    args = p.parse_args()
    c = Client(args.base_url, args.api_key, args.timeout)

    status, _, data = c.json("GET", "/v1/models")
    check(status == 200, f"GET /v1/models -> 200 (got {status})")
    if status == 200:
        ids = [m["id"] for m in json.loads(data)["data"]]
        check(args.model in ids, f"model list contains {args.model} ({ids})")
    if args.api_key:
        status, _, data = c.json("GET", "/v1/models", auth=False)
        err = json.loads(data).get("error", {}) if data else {}
        check(status == 401 and err.get("type") == "authentication_error", f"no key -> 401 (got {status})")

    if not args.skip_register:
        if not (args.ref_audio and args.ref_text):
            p.error("--ref-audio and --ref-text are required unless --skip-register")
        with open(args.ref_audio, "rb") as f:
            audio = f.read()
        fields = {"name": args.voice, "consent": "selftest: speaker agreed to cloning", "ref_text": args.ref_text}
        status, _, data = c.upload_voice({**fields, "name": "bad name!"}, audio, "ref.wav", "audio/wav")
        check(status == 400, f"invalid voice name -> 400 (got {status})")
        t0 = time.monotonic()
        status, _, data = c.upload_voice(fields, audio, "ref.wav", "audio/wav")
        dt = time.monotonic() - t0
        check(status == 200, f"register voice -> 200 (got {status}) in {dt:.1f}s")
        if status == 200:
            body = json.loads(data)
            v = body.get("voice", {})
            check(body.get("success") is True and v.get("name") == args.voice, "register response shape")
            check("ref_text" not in v, "register response does not return ref_text")
            check(v.get("file_size") == len(audio), f"file_size == upload size ({v.get('file_size')})")
        else:
            print("     body:", data[:300])
        status, _, data = c.upload_voice(fields, audio, "ref.wav", "audio/wav")
        check(status == 400 and json.loads(data).get("success") is False,
              f"re-register same name -> 400 (immutable) (got {status})")

    status, _, data = c.json("GET", "/v1/audio/voices")
    check(status == 200, f"GET /v1/audio/voices -> 200 (got {status})")
    if status == 200:
        body = json.loads(data)
        check(args.voice in body.get("voices", []), "voice listed in 'voices'")
        entry = [v for v in body.get("uploaded_voices", []) if v.get("name") == args.voice]
        check(len(entry) == 1 and "ref_text" not in entry[0], "uploaded_voices entry present, no ref_text")
        if entry:
            check(set(entry[0]) >= {"name", "consent", "created_at", "mime_type", "file_size"},
                  f"uploaded_voices entry fields ({sorted(entry[0])})")

    for payload, want, what in [
        ({"input": "x", "voice": args.voice, "speed": 1.5}, 400, "speed != 1.0 -> 400"),
        ({"input": "x", "voice": args.voice, "response_format": "mp3"}, 400, "response_format mp3 -> 400"),
        ({"input": "x", "voice": args.voice, "instructions": "happy"}, 400, "instructions -> 400"),
        ({"input": "x", "voice": args.voice, "task_type": "CustomVoice"}, 400, "task_type CustomVoice -> 400"),
        ({"input": "x", "voice": args.voice, "language": "Klingon"}, 400, "unknown language -> 400"),
        ({"input": "x", "voice": args.voice, "model": "other/model"}, 404, "other model -> 404"),
        ({"input": "x", "voice": "no_such_voice_zz"}, 404, "unknown voice -> 404"),
    ]:
        status, _, data = c.json("POST", "/v1/audio/speech", payload)
        check(status == want, f"{what} (got {status})")
        check(b'"x"' not in data, f"{what}: error does not echo input")

    synthesize(c, args.model, args.voice, EN_TEXT, "English", args.out_en)
    synthesize(c, args.model, args.voice, JA_TEXT, "japanese", args.out_ja)

    if not args.skip_delete:
        status, _, data = c.json("DELETE", f"/v1/audio/voices/{args.voice}")
        check(status == 200 and json.loads(data).get("success") is True, f"delete voice -> 200 (got {status})")
        status, _, data = c.json("DELETE", f"/v1/audio/voices/{args.voice}")
        check(status == 404, f"delete again -> 404 (got {status})")
        status, _, data = c.json("POST", "/v1/audio/speech", {"input": EN_TEXT, "voice": args.voice})
        err = json.loads(data).get("error", {}) if status != 200 else {}
        check(status == 404 and err.get("type") == "invalid_request_error",
              f"speech after delete -> 404 invalid_request_error (got {status})")
        status, _, data = c.json("GET", "/v1/audio/voices")
        check(args.voice not in json.loads(data).get("voices", []), "voice no longer listed")

    print(f"\n{'PASS' if not FAILURES else 'FAILED'}: {len(FAILURES)} failure(s)")
    return 0 if not FAILURES else 1


if __name__ == "__main__":
    sys.exit(main())
