# qwen3_tts_server

A small local TTS backend for BuckyOS AICC personal-voice cloning. It serves
the subset of [vLLM-Omni's speech API](https://docs.vllm.ai/projects/vllm-omni/en/stable/serving/speech_api/)
that AICC uses, on top of the official [`qwen-tts`](https://github.com/QwenLM/Qwen3-TTS)
package and the `Qwen/Qwen3-TTS-12Hz-1.7B-Base` (voice clone) model. It runs
on CPU. Users with a GPU can run vLLM-Omni itself; AICC talks to both the same
way.

Privacy: the registration recording is decoded in memory and discarded. Only
the derived voice-clone prompt (speaker embedding, reference codec codes and
the transcript, which the model needs at synthesis time) and small metadata are
stored, under `<voices-dir>/<name>/` (`prompt.safetensors` + `voice.json`,
written to a temp directory and renamed into place; no pickle). Request bodies, transcripts, narration
text and audio never appear in logs or error messages. After setup the server
makes no network connections.

## API

All endpoints are under `/v1`. With `--api-key` (or `QWEN_TTS_API_KEY`) every
`/v1` request needs `Authorization: Bearer <key>`, otherwise
`401 {"error":{"message":"...","type":"authentication_error",...}}`.
`GET /health` (no auth, empty 200) is for readiness checks.

| Endpoint | Notes |
|---|---|
| `GET /v1/models` | one entry, id = `--served-model-name` |
| `POST /v1/audio/voices` | multipart: `audio_sample` (file, ≤10 MiB; wav/mp3/flac/ogg/m4a/webm), `name` (`^[A-Za-z0-9_-]{1,64}$`), `consent`, optional `ref_text`, `speaker_description`. With `ref_text` the voice uses in-context cloning (better); without it, speaker-embedding-only cloning. Returns `{"success":true,"voice":{name,consent,created_at,mime_type,file_size}}` (plus `speaker_description` when given) |
| `GET /v1/audio/voices` | `{"voices":[names],"uploaded_voices":[{name,consent,created_at,mime_type,file_size}]}` |
| `DELETE /v1/audio/voices/{name}` | removes files and the cached prompt; 404 if unknown |
| `POST /v1/audio/speech` | JSON: `input`, `voice` (an uploaded name), optional `model`, `language` (`Auto` default; Chinese, English, Japanese, Korean, German, French, Russian, Portuguese, Spanish, Italian; case-insensitive), `response_format` (`wav` default, 24 kHz mono 16-bit; or `pcm`, raw s16le), `speed` (1.0 only), `task_type` (`Base` only), `instructions` (empty only), `sample_rate` (24000 only), `max_new_tokens` (default 2048 ≈ 160 s of audio, max 8192), `seed`, `non_streaming_mode` |

Speech responses carry `x-audio-sample-rate`, `x-audio-channels`,
`x-audio-duration-seconds` and `x-audio-truncated` (true when the token budget
ran out) like vLLM-Omni. Inference is serialized: one request at a time; other
requests queue, while listing and deleting voices stay responsive. The log has
one line per request: method, path, status, duration, voice name, input length
in characters, audio seconds, queue wait and generation time.

### Differences from vLLM-Omni

- Base (voice clone) task only; no built-in speakers, `CustomVoice` or
  `VoiceDesign`, no `instructions`.
- Voice names are immutable (as `VLLM_OMNI_SPEAKER_REGISTRATION_POLICY=immutable`):
  registering an existing name returns 400; delete it first.
- The uploaded audio is not kept, and `ref_text` is never returned by the
  register or list endpoints (vLLM-Omni returns it).
- Registration recordings must be 1–60 s long (`--max-ref-seconds`); longer
  references make every synthesis slower.
- No streaming (`stream`, `stream_format`), no inline `ref_audio`/`ref_text`
  in speech requests, no mp3/flac/opus output, no speed change; such requests
  get 400 instead of being silently ignored.
- Usage headers (`x-vllm-omni-*-tokens`) are not sent. `GET /health` is
  unauthenticated, as in vLLM.
- A voice registered with one model size cannot be used with another (the
  speaker embedding sizes differ); the server returns 400 and you register it
  again.

## Setup

Needs `uv`, Linux x86_64, about 5 GB of disk for the 1.7B model and 12 GB of
RAM (float32). ffmpeg is used for m4a/webm uploads.

```sh
./setup.sh [VENV_DIR] [MODELS_DIR]
# defaults: $HOME/.local/share/qwen3-tts/venv  $HOME/.local/share/qwen3-tts
# also fetch the 0.6B model:
QWEN_TTS_MODELS="Qwen/Qwen3-TTS-12Hz-1.7B-Base Qwen/Qwen3-TTS-12Hz-0.6B-Base" ./setup.sh
```

The script creates a Python 3.12 venv, installs CPU torch and the pinned lock
(`requirements.txt`, generated from `requirements.in`), and downloads the
model at a pinned revision into `MODELS_DIR/<repo name>/`. The speech
tokenizer ships inside the model repo (`speech_tokenizer/`), so there is no
separate tokenizer download.

## Run

```sh
QWEN_TTS_API_KEY=<key> $HOME/.local/share/qwen3-tts/venv/bin/python server.py \
    --model-path $HOME/.local/share/qwen3-tts/Qwen3-TTS-12Hz-1.7B-Base \
    --voices-dir $HOME/.local/share/qwen3-tts/voices
```

Options: `--host` (127.0.0.1), `--port` (8091), `--device` (cpu), `--dtype`
(float32; bfloat16 is over 30x slower on CPUs without native bf16), `--threads`
(torch intra-op threads, 0 = torch default), `--served-model-name`,
`--max-ref-seconds`, `--max-new-tokens`, `--max-voices`, `--ffmpeg`.
The server sets `HF_HUB_OFFLINE=1`/`TRANSFORMERS_OFFLINE=1` before loading, so
`--model-path` must be a local directory.

`qwen-tts` imports `onnxruntime` and `sox` at import time although only the
25 Hz tokenizer uses them. The server replaces both with stub modules before
importing `qwen-tts`, and they are not installed: `import onnxruntime` (1.32 on
Linux) opens a TLS connection to Microsoft's telemetry endpoint
(`mobile.events.data.microsoft.com`) about 10 s later, even after
`onnxruntime.disable_telemetry_events()`.

Self-test against a running server:

```sh
python3 selftest.py --api-key <key> --ref-audio ref.wav --ref-text "<exact transcript>" \
    --out-en /tmp/en.wav --out-ja /tmp/ja.wav
```

## Performance (CPU)

Measured on an i7-13700KF (8P+8E cores, 24 threads, AVX2, no AVX-512/AMX),
shared with VMs (load average 4–12), 16.9 s reference recording with
transcript:

| | 1.7B float32 | 0.6B float32 |
|---|---|---|
| Model load (page cache warm / evicted) | 0.8–1.8 s / 3.2 s (6.6 s process start to ready) | 0.9 s |
| Register a voice | 0.5–0.9 s | 0.5 s |
| "When she blew out the candles, everyone started clapping." | 3.1 s of audio in 18.4–18.9 s, RTF ≈ 6 | 3.4 s in 15.5 s, RTF ≈ 4.5 |
| "ろうそくを吹き消すと、みんなが拍手しました。" | 3.8 s in 21.7 s, RTF ≈ 5.7 | 3.1 s in 15–16 s, RTF ≈ 5 |
| Peak / steady RSS | 11.8 GB / 9.2 GB | 6.3 GB / 5.3 GB |

bfloat16 is not usable on this CPU: building the voice prompt took 26 s instead
of 0.6 s and the English sentence took 711 s (RTF ≈ 200). 8 threads was not
faster than torch's default (16). On CPU, synthesis takes about 5–6 times the
length of the audio it produces, so narration is a background job, not an
interactive one. The first request after a cold start is slower while weights
are paged in.

## Using it from AICC

Add the server as an instance of the Known Provider `vllm-omni` with provider
type `local_inference` (AICC registers personal voices only on local
inference instances). With the Web SDK, as the Zone owner:

```ts
await aicc.addProvider({
  provider_instance_name: "home-voice",
  provider_type: "local_inference",
  provider_profile_id: "vllm-omni",
  base_url: "http://127.0.0.1:8091/v1",
  credentials: { api_token: { inline_secret: "<the --api-key value>" } },
  timeout_ms: 600_000,
})
```

`base_url` is the device's address as AICC sees it; the default fits a server
on the same machine as AICC. AICC discovers the model through `GET /v1/models`
and exposes it as `Qwen/Qwen3-TTS-12Hz-1.7B-Base@home-voice`, mounted at
`audio.tts.voice_clone`. A CPU synthesis takes about 20 s for a short sentence,
so give the instance a long `timeout_ms`; Rust callers of `audio.tts` need a
kRPC client timeout above the default 15 s.

Then register a voice with `audio.voice.create` (exact model, the recording as
a Zone object or inline bytes, its transcript) and use the returned
`voice_ref` in `audio.tts` (`voice.voice_ref`, or `text_to_speech --voice-ref`).
AICC sends the recording and transcript only to this server, and the narration
of a personal-voice request only to the instance the voice was registered on.
Contract: `design/aicc/aicc_api设计.md` §10.5. End-to-end check:
`test/aicc_test/personal_voice_dv.ts`.
