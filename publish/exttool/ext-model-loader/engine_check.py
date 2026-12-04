#!/usr/bin/env python3
"""Engine consistency check (notepads/local-model-phase2-todo.md W4-4).

AICC does not tell inference engines apart (V12): a local model is one exact model name whichever engine serves it, so
every engine of ext-model-loader has to answer the requests AICC's chat client (`legacy-openai-chat-completions`) sends the same
way. Engines may differ only in addresses (the engine table) and in what they can do (`unsupported_features`).

This starts an engine with node_daemon's command line (model_runtime/engine.rs `llama_server_args`, model_runtime/mlx.rs)
on a free loopback port with a fresh key, sends the request set and checks each answer against what AICC relies on.
Each run writes a fingerprint of the answers' structure; `compare` puts two runs side by side and fails on any
difference. The Linux half runs in ext-model-loader.yml with the smallest model; mlx-serve only runs on Apple Silicon
(macOS 26.2+), so the whole check is run there by hand:

  engine_check.py llama --binary <llama-server> --model <x.gguf> [--mmproj <mmproj.gguf>] [--out llama.json]
  engine_check.py mlx --binary <mlx-serve> --model <mlx dir> [--out mlx.json]
  engine_check.py compare llama.json mlx.json

The model is a Qwen3.5 chat model. `--vision` adds the picture request (llama.cpp needs `--mmproj` for it).
"""
from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import secrets
import socket
import struct
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
import zlib

ALIAS = "engine-check"
# What AICC sends for the reasoning variants of a local Qwen model (driver_metadata/providers/buckyos-local.provider.json):
# the bare model and `reasoning-thinking` ask for thinking, `reasoning-none` turns it off. Both fields go to both
# engines; each reads the one it knows.
THINKING = {"enable_thinking": True}
NO_THINKING = {"reasoning_effort": "none", "enable_thinking": False}


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def engine_command(engine: str, args, port: int, key: str, home: Path) -> tuple[list[str], dict]:
    """node_daemon's command line for the engine (keep in step with model_runtime/engine.rs and mlx.rs)."""
    ctx = str(args.ctx_size)
    env = dict(os.environ)
    if args.lib_dir:
        # In front of what is there, as node_daemon does (model_runtime/engine.rs `library_path_env`).
        var = "PATH" if os.name == "nt" else "DYLD_LIBRARY_PATH" if sys.platform == "darwin" else "LD_LIBRARY_PATH"
        env[var] = os.pathsep.join(args.lib_dir + ([env[var]] if env.get(var) else []))
    if engine == "llama":
        key_file = home / "engine.key"
        key_file.write_text(key)
        command = [args.binary, "--model", args.model]
        if args.mmproj:
            command += ["--mmproj", args.mmproj]
        command += ["--host", "127.0.0.1", "--port", str(port), "--api-key-file", str(key_file), "--alias", ALIAS,
                    "--ctx-size", ctx, "--parallel", "1", "--offline", "--no-ui", "--load-mode", "dio"]
        if args.cpu:
            command += ["--device", "none"]
        elif args.device:
            command += ["--device", args.device]
        return command, env
    command = [args.binary, "--model", args.model, "--host", "127.0.0.1", "--port", str(port),
               "--api-key-env", "BUCKYOS_ENGINE_KEY", "--api-key-strict", "--ctx-size", ctx, "--max-tokens", ctx,
               "--max-concurrent", "1", "--log-file", "off", "--log-level", "warn", "--no-plugins",
               "--shutdown-persist-secs", "0"]
    env.update({"BUCKYOS_ENGINE_KEY": key, "HOME": str(home), "HF_ENDPOINT": "http://127.0.0.1:9", "HF_HUB_OFFLINE": "1"})
    return command, env


def red_png(size: int = 64) -> bytes:
    row = b"\x00" + b"\xdc\x14\x14" * size
    raw = zlib.compress(row * size)

    def chunk(kind: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)

    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 2, 0, 0, 0)) + chunk(b"IDAT", raw) + chunk(b"IEND", b"")


class Engine:
    def __init__(self, base: str, key: str):
        self.base, self.key = base, key

    def post(self, body: dict, key: str | None = "", stream: bool = False, timeout: int = 600):
        key = self.key if key == "" else key
        headers = {"Content-Type": "application/json", **({"Authorization": f"Bearer {key}"} if key else {})}
        request = urllib.request.Request(self.base + "/v1/chat/completions", data=json.dumps(body).encode(), headers=headers)
        try:
            with urllib.request.urlopen(request, timeout=timeout) as r:
                if stream:
                    return r.status, [line.decode().rstrip("\n") for line in r if line.strip()]
                return r.status, json.loads(r.read())
        except urllib.error.HTTPError as e:
            raw = e.read().decode(errors="replace")
            try:
                return e.code, json.loads(raw)
            except ValueError:
                return e.code, raw[:300]


def message(body) -> dict:
    return ((body.get("choices") or [{}])[0].get("message") or {}) if isinstance(body, dict) else {}


def finish(body) -> str | None:
    return (body.get("choices") or [{}])[0].get("finish_reason") if isinstance(body, dict) else None


def usage_ok(body) -> bool:
    usage = body.get("usage") if isinstance(body, dict) else None
    return isinstance(usage, dict) and all(isinstance(usage.get(k), int) for k in ("prompt_tokens", "completion_tokens"))


def json_content(body):
    try:
        return json.loads(message(body).get("content") or "")
    except ValueError:
        return None


def checks(engine: Engine, vision: bool, ctx_size: int):
    """(name, fingerprint, problems) for each request: the fingerprint is what both engines must share."""
    question = [{"role": "user", "content": "What is 17*23? Answer with the number only."}]
    weather = [{"role": "user", "content": "What's the weather in Paris? Use the tool."}]
    tools = [{"type": "function", "function": {"name": "get_weather", "description": "Weather for a city",
                                               "parameters": {"type": "object", "properties": {"city": {"type": "string"}}, "required": ["city"]}}}]

    def chat(extra: dict, messages=question, **kw):
        return engine.post({"model": ALIAS, "messages": messages, **extra}, **kw)

    status, body = chat({"max_tokens": 64, **NO_THINKING})
    m = message(body)
    yield "no thinking", {"status": status, "content": bool(m.get("content")), "reasoning": bool(m.get("reasoning_content")), "usage": usage_ok(body)}, \
        [p for p, bad in [("not 200", status != 200), ("no content", not m.get("content")), ("still thinks", bool(m.get("reasoning_content"))), ("no usage", not usage_ok(body))] if bad]

    status, body = chat({"max_tokens": 2048, **THINKING})
    m = message(body)
    yield "thinking", {"status": status, "reasoning": bool(m.get("reasoning_content")), "content": bool(m.get("content"))}, \
        [p for p, bad in [("not 200", status != 200), ("no reasoning_content", not m.get("reasoning_content"))] if bad]

    status, lines = chat({"max_tokens": 64, "stream": True, "stream_options": {"include_usage": True}, **NO_THINKING}, stream=True)
    datas = [line[5:].strip() for line in lines if isinstance(line, str) and line.startswith("data:")] if status == 200 else []
    chunks = [json.loads(d) for d in datas if d != "[DONE]"]
    has_finish = any((c.get("choices") or [{}])[0].get("finish_reason") for c in chunks if c.get("choices"))
    usage_last = bool(chunks) and chunks[-1].get("choices") == [] and usage_ok(chunks[-1])
    done = bool(datas) and datas[-1] == "[DONE]"
    yield "stream", {"status": status, "finish_chunk": has_finish, "usage_chunk_last": usage_last, "done": done}, \
        [p for p, bad in [("not 200", status != 200), ("no finish_reason chunk", not has_finish), ("last chunk is not choices [] with usage", not usage_last), ("no [DONE]", not done)] if bad]

    status, lines = chat({"max_tokens": 1024, "stream": True, "stream_options": {"include_usage": True}, **THINKING}, stream=True)
    deltas = [((json.loads(line[5:]).get("choices") or [{}])[0].get("delta") or {}) for line in lines
              if isinstance(line, str) and line.startswith("data:") and line[5:].strip() != "[DONE]"] if status == 200 else []
    streamed = any(d.get("reasoning_content") for d in deltas)
    yield "stream thinking", {"status": status, "delta_reasoning": streamed}, [p for p, bad in [("not 200", status != 200), ("no delta.reasoning_content", not streamed)] if bad]

    status, body = chat({"tools": tools, "max_tokens": 256, **NO_THINKING}, messages=weather)
    calls = message(body).get("tool_calls") or []
    arguments = None
    if calls:
        try:
            arguments = json.loads(calls[0]["function"]["arguments"])
        except (KeyError, ValueError, TypeError):
            pass
    named = bool(calls) and calls[0].get("function", {}).get("name") == "get_weather"
    yield "tool call", {"status": status, "finish": finish(body), "named": named, "arguments": isinstance(arguments, dict) and "city" in arguments, "id": bool(calls and calls[0].get("id"))}, \
        [p for p, bad in [("not 200", status != 200), ("finish_reason is not tool_calls", finish(body) != "tool_calls"), ("no get_weather call", not named), ("arguments are not JSON with city", not (isinstance(arguments, dict) and "city" in arguments))] if bad]

    if calls:
        follow = weather + [{"role": "assistant", "content": "", "tool_calls": calls},
                            {"role": "tool", "tool_call_id": calls[0].get("id", "call_0"), "content": json.dumps({"temp_c": 18, "sky": "cloudy"})}]
        status, body = chat({"tools": tools, "max_tokens": 128, **NO_THINKING}, messages=follow)
        yield "tool result", {"status": status, "content": bool(message(body).get("content"))}, [p for p, bad in [("not 200", status != 200), ("no content", not message(body).get("content"))] if bad]

    schema = {"type": "json_schema", "json_schema": {"name": "person", "strict": True, "schema": {
        "type": "object", "properties": {"name": {"type": "string"}, "age": {"type": "integer"}}, "required": ["name", "age"], "additionalProperties": False}}}
    status, body = chat({"response_format": schema, "max_tokens": 128, **NO_THINKING}, messages=[{"role": "user", "content": "Invent a person."}])
    person = json_content(body)
    valid = isinstance(person, dict) and isinstance(person.get("name"), str) and isinstance(person.get("age"), int) and set(person) == {"name", "age"}
    yield "json schema", {"status": status, "valid": valid}, [p for p, bad in [("not 200", status != 200), ("content does not follow the schema", not valid)] if bad]

    history = [{"role": "user", "content": "Hi"}, {"role": "assistant", "content": "Hello!", "reasoning_content": "The user greets me."},
               {"role": "user", "content": "Say OK."}]
    status, body = chat({"max_tokens": 16, **NO_THINKING}, messages=history)
    yield "reasoning in history", {"status": status}, ["not 200"] if status != 200 else []

    status, body = chat(NO_THINKING, messages=[{"role": "user", "content": "Count from 1 to 150 in digits, separated by spaces, nothing else."}])
    produced = (body.get("usage") or {}).get("completion_tokens", 0) if isinstance(body, dict) else 0
    yield "no max_tokens", {"status": status, "over_100_tokens": produced > 100}, \
        [p for p, bad in [("not 200", status != 200), (f"stopped at {produced} tokens: the engine caps an answer that gives no max_tokens", produced <= 100)] if bad]

    if vision:
        image = "data:image/png;base64," + __import__("base64").b64encode(red_png()).decode()
        status, body = chat({"max_tokens": 32, **NO_THINKING}, messages=[{"role": "user", "content": [
            {"type": "text", "text": "What color is this image? One word."}, {"type": "image_url", "image_url": {"url": image}}]}])
        red = "red" in (message(body).get("content") or "").lower()
        yield "image", {"status": status, "red": red}, [p for p, bad in [("not 200", status != 200), ("does not see red", not red)] if bad]

    status, body = chat({"max_tokens": 16, **NO_THINKING}, messages=[{"role": "user", "content": "word " * (ctx_size * 2)}])
    yield "over the context", {"status": status}, [f"{status}, not 400"] if status != 400 else []

    status, _ = chat({"max_tokens": 8, **NO_THINKING}, key="wrong-key")
    yield "wrong key", {"status": status}, [f"{status}, not 401"] if status != 401 else []
    status, _ = chat({"max_tokens": 8, **NO_THINKING}, key=None)
    yield "no key", {"status": status}, [f"{status}, not 401"] if status != 401 else []
    status, _ = engine.post({"model": ALIAS, "max_tokens": 8})
    yield "no messages", {"status": status}, [f"{status}, not 400"] if status != 400 else []


def run(engine: str, args) -> int:
    port, key = free_port(), secrets.token_hex(16)
    with tempfile.TemporaryDirectory(prefix="engine-check-") as temp:
        home = Path(temp)
        command, env = engine_command(engine, args, port, key, home)
        log = open(home / "engine.log", "wb")
        process = subprocess.Popen(command, env=env, stdout=log, stderr=subprocess.STDOUT)
        base = f"http://127.0.0.1:{port}"
        try:
            began = time.time()
            while True:
                if process.poll() is not None:
                    sys.exit(f"{engine} exited: {(home / 'engine.log').read_text(errors='replace')[-2000:]}")
                try:
                    with urllib.request.urlopen(base + "/health", timeout=5) as r:
                        if r.status == 200:
                            break
                except (urllib.error.URLError, OSError):
                    pass
                if time.time() - began > args.load_timeout:
                    sys.exit(f"{engine} not ready in {args.load_timeout}s")
                time.sleep(0.5)
            print(f"{engine}: ready in {time.time() - began:.1f}s", flush=True)
            results, failed = [], 0
            for name, fingerprint, problems in checks(Engine(base, key), args.vision, args.ctx_size):
                failed += bool(problems)
                results.append({"check": name, "fingerprint": fingerprint, "problems": problems})
                print(f"{'FAIL' if problems else 'ok  '} {name:22s} {json.dumps(fingerprint)}{'  ' + '; '.join(problems) if problems else ''}", flush=True)
        finally:
            process.terminate()
            try:
                process.wait(timeout=30)
            except subprocess.TimeoutExpired:
                process.kill()
            log.close()
    if args.out:
        Path(args.out).write_text(json.dumps({"engine": engine, "model": args.model, "results": results}, indent=1) + "\n")
    print(f"{engine}: {len(results) - failed}/{len(results)} as AICC expects")
    return 1 if failed else 0


def compare(a_path: str, b_path: str) -> int:
    a, b = (json.loads(Path(p).read_text()) for p in (a_path, b_path))
    prints = [{r["check"]: r["fingerprint"] for r in run["results"]} for run in (a, b)]
    differ = 0
    for check in sorted(set(prints[0]) | set(prints[1]), key=lambda c: [r["check"] for r in a["results"] + b["results"]].index(c)):
        left, right = prints[0].get(check), prints[1].get(check)
        same = left == right
        differ += not same
        print(f"{'same  ' if same else 'DIFFER'} {check:22s} {a['engine']}={json.dumps(left)}" + ("" if same else f" {b['engine']}={json.dumps(right)}"))
    print(f"{a['engine']} and {b['engine']}: {'answer alike' if not differ else f'{differ} differences'}")
    return 1 if differ else 0


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    for engine in ("llama", "mlx"):
        p = sub.add_parser(engine)
        p.add_argument("--binary", required=True)
        p.add_argument("--model", required=True)
        if engine == "llama":
            p.add_argument("--mmproj")
            p.add_argument("--cpu", action="store_true", help="--device none, as node_daemon runs the CPU build")
            p.add_argument("--device", help="--device <name>, as node_daemon names the GPU it chose (CUDA0, Vulkan0)")
        p.add_argument("--lib-dir", action="append", default=[],
                       help="a directory node_daemon puts on the engine's library path: a CUDA runtime's bin/, ext-model-loader's lib/ (libgomp) on Linux")
        p.add_argument("--ctx-size", type=int, default=8192)
        p.add_argument("--vision", action="store_true")
        p.add_argument("--load-timeout", type=int, default=300)
        p.add_argument("--out")
    p = sub.add_parser("compare")
    p.add_argument("a")
    p.add_argument("b")
    args = parser.parse_args(argv)
    if args.command == "compare":
        return compare(args.a, args.b)
    if args.command == "llama" and args.vision and not args.mmproj:
        parser.error("llama.cpp sees pictures only with --mmproj")
    return run(args.command, args)


if __name__ == "__main__":
    sys.exit(main())
