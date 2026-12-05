# #783 DV: the official OpenAI and Anthropic Python SDKs against alice's AICC protocol server
# (non-streaming), with the key and models protocol_server_783_dv.mjs wrote:
#   BUCKYOS_TEST_DNS=<sn ip> uv run --no-project --with openai --with anthropic --with dnspython \
#     python test/aicc_test/protocol_server_783_sdk_dv.py <out.json> <evidence dir> [--skip-video | --video-from <id>]
# Real calls: a few images, two short speeches and transcriptions, three 4-second videos at the model's default size.
# `--video-from <id>` reuses a completed video of the same key instead of creating one.
# The Python SDK (3.65) cannot send `videos.edit`/`extend` with `video={"id": …}`: its file extraction
# refuses a dict there. So the edit passes the reference in `extra_body`, which the SDK flattens into
# the multipart form as `video[id]`, and the extension goes as JSON through the SDK's `client.post`.
import base64, json, os, socket, struct, sys, time, zlib
import anthropic, dns.resolver, openai
import httpx2

cfg = json.load(open(sys.argv[1]))
evidence = sys.argv[2]
os.makedirs(evidence, exist_ok=True)
skip_video = "--skip-video" in sys.argv
video_from = sys.argv[sys.argv.index("--video-from") + 1] if "--video-from" in sys.argv else None
resolver = dns.resolver.Resolver(configure=False)
resolver.nameservers = [os.environ["BUCKYOS_TEST_DNS"]]
address = resolver.resolve(cfg["host"], "A")[0].to_text()
real = socket.getaddrinfo
socket.getaddrinfo = lambda host, *a, **k: real(address if host == cfg["host"] else host, *a, **k)
http = httpx2.Client(verify=os.path.expanduser("~/buckycli/ca/buckyos_test_ca_ca_cert.pem"), timeout=600)
client = openai.OpenAI(base_url=f"https://{cfg['host']}/kapi/aicc/openai/v1", api_key=cfg["key"], http_client=http, max_retries=0)
claude = anthropic.Anthropic(base_url=f"https://{cfg['host']}/kapi/aicc/anthropic", api_key=cfg["key"], http_client=http, max_retries=0)

def model(api_type, name):
    exact = f"{name}@gemini-dv" if "@" not in name else name
    assert exact in cfg["by_type"].get(api_type, []), (api_type, exact)
    return exact

LLM = model("llm", "gemini-3.5-flash-lite")
IMAGE = model("image.txt2img", "gemini-3.1-flash-lite-image")
INPAINT = model("image.inpaint", "gpt-image-2@codex-dv")
TTS = model("audio.tts", "gemini-3.8-flash-lite-tts")
ASR = model("audio.asr", "gemini-3.5-transcribe")
VIDEO = model("video.generate", "gemini-omni-1.1-flash")

ok, failed = 0, []
def check(cond, label, detail=None):
    global ok
    if cond:
        ok += 1
        print("PASS", label)
    else:
        failed.append(label)
        print("FAILED", label, json.dumps(detail, default=str)[:1500] if detail is not None else "")
def report(label, value):
    print(json.dumps({label: value}, default=str)[:1500])
def refused(label, call, status, code=None, param=None):
    try:
        call()
        check(False, label, "no error")
    except (openai.APIStatusError, anthropic.APIStatusError) as error:
        body = error.body if isinstance(error.body, dict) else {}
        report(label, {"status": error.status_code, "body": body})
        inner = body.get("error", body) if isinstance(body, dict) else {}
        check(error.status_code == status
              and (code is None or inner.get("code") == code or inner.get("type") == code)
              and (param is None or inner.get("param") == param), label, {"status": error.status_code, "body": body})
def step(label, call):
    """Runs one real call; a failure is recorded and the run goes on."""
    try:
        return call()
    except Exception as error:
        detail = {"error": repr(error)[:600]}
        if isinstance(error, (openai.APIStatusError, anthropic.APIStatusError)):
            detail = {"status": error.status_code, "body": error.body}
        check(False, label, detail)
        return None
def save(name, data):
    with open(os.path.join(evidence, name), "wb") as f:
        f.write(data)
    return len(data)

def png(width, height, pixel):
    """A plain PNG; `pixel(x, y)` gives RGBA bytes."""
    rows = b"".join(b"\x00" + b"".join(pixel(x, y) for x in range(width)) for y in range(height))
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b""))

print(json.dumps({"host": cfg["host"], "via": address, "openai": openai.__version__, "anthropic": anthropic.__version__}))

# ── OpenAI: models ──
ids = [m.id for m in client.models.list()]
report("models", {"count": len(ids)})
check(all(m in ids for m in [LLM, IMAGE, INPAINT, TTS, ASR, VIDEO]), "GET /models lists chat, image, inpaint, speech, transcription and video models")
retrieved = client.models.retrieve(VIDEO)
check(retrieved.id == VIDEO and retrieved.owned_by == "gemini-dv", "GET /models/{model} returns one model", retrieved.model_dump())
refused("GET /models/{model} of a usecase name is 404", lambda: client.models.retrieve("llm.chat"), 404, "model_not_found")
chat = step("chat completions still answer", lambda: client.chat.completions.create(model=LLM, messages=[{"role": "user", "content": "Reply with the single word: pong"}], max_tokens=32))
if chat:
    check("pong" in (chat.choices[0].message.content or "").lower(), "chat completions still answer", chat.model_dump())

# ── OpenAI: images ──
generated = step("images.generate", lambda: client.images.generate(model=IMAGE, prompt="A small red apple on a white table, simple flat illustration", n=1, size="1024x1024"))
image_bytes = None
if generated:
    image_bytes = base64.b64decode(generated.data[0].b64_json)
    report("images.generate", {"bytes": save("generated." + (generated.output_format or "img"), image_bytes), "output_format": generated.output_format, "usage": generated.usage.model_dump() if generated.usage else None, "head": image_bytes[:8].hex()})
    check(len(image_bytes) > 1000 and (image_bytes[:4] == b"\x89PNG" or image_bytes[:3] == b"\xff\xd8\xff" or image_bytes[8:12] == b"WEBP"), "images.generate returns a real image as b64_json")
refused("images.generate with response_format=url is refused", lambda: client.images.generate(model=IMAGE, prompt="x", response_format="url"), 400, "unsupported_value", "response_format")
if image_bytes:
    if len(image_bytes) > 4 * 1024 * 1024:
        print("NOTE generated image is over 4 MiB, img2img uses a synthetic one")
        image_bytes = png(256, 256, lambda x, y: bytes([200, 30, 30, 255]) if (x - 128) ** 2 + (y - 128) ** 2 < 60 ** 2 else bytes([250, 250, 250, 255]))
    edited = step("images.edit (img2img)", lambda: client.images.edit(model=IMAGE, image=("apple.png", image_bytes, "image/png" if image_bytes[:4] == b"\x89PNG" else "image/jpeg"), prompt="Make the apple green"))
    if edited:
        out = base64.b64decode(edited.data[0].b64_json)
        report("images.edit", {"bytes": save("edited.img", out)})
        check(len(out) > 1000, "images.edit without a mask is img2img and returns an image")
# Inpainting: a grey square with a transparent hole in the mask.
size = 256
square = png(size, size, lambda x, y: bytes([90, 140, 210, 255]) if 64 <= x < 192 and 64 <= y < 192 else bytes([235, 235, 235, 255]))
mask = png(size, size, lambda x, y: bytes([0, 0, 0, 0]) if 64 <= x < 192 and 64 <= y < 192 else bytes([0, 0, 0, 255]))
inpainted = step("images.edit with a mask (inpaint)", lambda: client.images.edit(model=INPAINT, image=("square.png", square, "image/png"), mask=("mask.png", mask, "image/png"), prompt="Put a yellow star in the masked area"))
if inpainted:
    out = base64.b64decode(inpainted.data[0].b64_json)
    report("images.edit inpaint", {"bytes": save("inpainted.img", out)})
    check(len(out) > 1000, "images.edit with a mask is inpainting and returns an image")
refused("an inpaint with quality=high is refused", lambda: client.images.edit(model=INPAINT, image=("square.png", square, "image/png"), mask=("mask.png", mask, "image/png"), prompt="x", quality="high"), 400, "unsupported_value", "quality")

# ── OpenAI: speech and transcription ──
speech = step("audio.speech mp3", lambda: client.audio.speech.create(model=TTS, voice="coral", input="Hello from the BuckyOS zone. The protocol server works."))
speech_file = None
if speech:
    audio = speech.content
    report("audio.speech", {"bytes": save("speech.mp3", audio), "content_type": speech.response.headers.get("content-type"), "head": audio[:4].hex()})
    check(speech.response.headers.get("content-type", "").startswith("audio/mpeg") and len(audio) > 1000, "audio.speech returns mp3 bytes by default")
    speech_file = ("speech.mp3", audio, "audio/mpeg", "protocol server")
wav = step("audio.speech wav", lambda: client.audio.speech.create(model=TTS, voice="onyx", input="Second voice, as a wave file.", response_format="wav", speed=1.0))
if wav:
    report("audio.speech wav", {"bytes": save("speech.wav", wav.content), "content_type": wav.response.headers.get("content-type"), "head": wav.content[:4]})
    check(wav.content[:4] == b"RIFF", "audio.speech with response_format=wav returns WAV")
    speech_file = speech_file or ("speech.wav", wav.content, "audio/wav", "second voice")
refused("a personal voice is refused to an API key", lambda: client.audio.speech.create(model=TTS, voice={"id": "vref_" + "0" * 32}, input="x"), 400, "voice_unavailable", "voice")
if speech_file:
    *speech_file, spoken = speech_file
    speech_file = tuple(speech_file)
    text = step("audio.transcriptions json", lambda: client.audio.transcriptions.create(model=ASR, file=speech_file))
    if text:
        report("transcription json", text.model_dump())
        check(spoken in text.text.lower(), "audio.transcriptions (json) transcribes the speech", text.text)
    plain = step("audio.transcriptions text", lambda: client.audio.transcriptions.create(model=ASR, file=speech_file, response_format="text"))
    if plain is not None:
        report("transcription text", plain)
        check(isinstance(plain, str) and spoken in plain.lower(), "response_format=text is plain text", plain)
    # Gemini transcription carries no times through AICC (its adapter returns no segments and takes
    # word timestamps only), so the formats that need them are refused; srt/vtt/verbose_json
    # rendering is covered by the unit tests.
    refused("srt from a model without segment times is refused", lambda: client.audio.transcriptions.create(model=ASR, file=speech_file, response_format="srt"), 400, "unsupported_operation")
    refused("verbose_json from a model without segment times is refused", lambda: client.audio.transcriptions.create(model=ASR, file=speech_file, response_format="verbose_json", timestamp_granularities=["segment"]), 400, "unsupported_operation")
    refused("word timestamps are refused", lambda: client.audio.transcriptions.create(model=ASR, file=speech_file, response_format="verbose_json", timestamp_granularities=["word"]), 400, "unsupported_value", "timestamp_granularities")

# ── OpenAI: videos ──
def finish(video, label, limit=900):
    started = time.time()
    while video.status in ("queued", "in_progress") and time.time() - started < limit:
        time.sleep(10)
        video = client.videos.retrieve(video.id)
    report(label, video.model_dump())
    return video
if not skip_video:
    # `size` is an exact WxH; Gemini declares resolution tiers, not exact sizes, so AICC refuses it
    # before any spend and the video is made at the model's default size.
    refused("an exact size a tier model does not list is refused", lambda: client.videos.create(model=VIDEO, prompt="x", seconds="4", size="640x360"), 400, "unsupported_operation")
    if video_from:
        created = client.videos.retrieve(video_from)
    else:
        created = step("videos.create", lambda: client.videos.create(model=VIDEO, prompt="A paper boat floating on a calm pond, gentle ripples", seconds="4"))
    if created:
        report("videos.create", created.model_dump())
        check(created.status in ("in_progress", "queued", "completed") and created.model == VIDEO, "videos.create starts a video job")
        done = finish(created, "video done")
        check(done.status == "completed" and done.progress == 100, "GET /videos/{id} reports the job as completed", done.model_dump())
        if done.status == "completed":
            content = client.videos.download_content(done.id)
            data = content.read()
            report("video content", {"bytes": save("video.mp4", data), "head": data[:12].hex()})
            check(data[4:8] == b"ftyp", "GET /videos/{id}/content streams the MP4")
            refused("a thumbnail is refused", lambda: client.videos.download_content(done.id, variant="thumbnail"), 400, "unsupported_value", "variant")
            edit = step("videos.edit", lambda: client.videos.edit(prompt="Make it night with moonlight", video=openai.NOT_GIVEN, extra_body={"video": {"id": done.id}}))
            if edit:
                check(edit.model == VIDEO, "videos.edit with {id} (sent as video[id] in a form) starts a job on the source model", edit.model_dump())
                edit = finish(edit, "edit done")
                check(edit.status == "completed", "the edited video completes", edit.model_dump())
                if edit.status == "completed":
                    data = client.videos.download_content(edit.id).read()
                    report("edit content", {"bytes": save("video-edit.mp4", data)})
                    check(data[4:8] == b"ftyp", "the edited video downloads")
            extend = step("videos.extend", lambda: client.post("/videos/extensions", body={"prompt": "The boat drifts to the shore", "seconds": "4", "video": {"id": done.id}}, cast_to=openai.types.Video))
            if extend:
                check(extend.model == VIDEO, "videos.extend with {id} (JSON) starts a job", extend.model_dump())
                extend = finish(extend, "extend done")
                check(extend.status == "completed", "the extended video completes", extend.model_dump())
                if extend.status == "completed":
                    data = client.videos.download_content(extend.id).read()
                    report("extend content", {"bytes": save("video-extend.mp4", data)})
                    check(data[4:8] == b"ftyp", "the extended video downloads")
    refused("an unknown video id is 404", lambda: client.videos.retrieve("task-does-not-exist"), 404, "video_not_found")

# ── Anthropic ──
page = claude.models.list(limit=1000)
anthropic_ids = [m.id for m in page.data]
report("anthropic models", {"count": len(anthropic_ids), "first": page.first_id, "has_more": page.has_more})
check(LLM in anthropic_ids and VIDEO not in anthropic_ids and TTS not in anthropic_ids, "Anthropic /v1/models lists the chat models only")
small = claude.models.list(limit=2)
check(len(small.data) == 2 and small.has_more, "Anthropic /v1/models pages", small.model_dump())
check(claude.models.retrieve(LLM).id == LLM, "Anthropic /v1/models/{id} returns one model")
message = step("messages.create", lambda: claude.messages.create(model=LLM, max_tokens=64, system="Answer with one word.", messages=[{"role": "user", "content": "Reply with the single word: pong"}]))
if message:
    report("message", message.model_dump())
    text = "".join(block.text for block in message.content if block.type == "text")
    check(message.type == "message" and "pong" in text.lower() and message.stop_reason == "end_turn" and message.usage.input_tokens > 0, "messages.create answers through the Anthropic SDK", message.model_dump())
tools = [{"name": "get_weather", "description": "Weather of a city", "input_schema": {"type": "object", "properties": {"city": {"type": "string"}}, "required": ["city"]}}]
first = step("messages tool use", lambda: claude.messages.create(model=LLM, max_tokens=256, tools=tools, messages=[{"role": "user", "content": "What is the weather in Paris? Use the tool."}]))
if first:
    report("tool use", first.model_dump())
    uses = [block for block in first.content if block.type == "tool_use"]
    check(uses and uses[0].name == "get_weather" and first.stop_reason == "tool_use", "a tool_use block comes back")
    if uses:
        second = step("messages tool result", lambda: claude.messages.create(model=LLM, max_tokens=128, tools=tools, messages=[
            {"role": "user", "content": "What is the weather in Paris? Use the tool."},
            {"role": "assistant", "content": [block.model_dump(exclude_none=True) for block in first.content]},
            {"role": "user", "content": [{"type": "tool_result", "tool_use_id": uses[0].id, "content": "Sunny, 21 degrees"}]},
        ]))
        if second:
            report("tool result", second.model_dump())
            check(any(block.type == "text" and ("21" in block.text or "sunny" in block.text.lower()) for block in second.content), "the model answers from the tool_result")
refused("stream: true is refused", lambda: claude.messages.create(model=LLM, max_tokens=16, stream=True, messages=[{"role": "user", "content": "hi"}]), 400, "invalid_request_error")
refused("an unknown model is not_found_error", lambda: claude.messages.create(model="claude-sonnet-4-5", max_tokens=16, messages=[{"role": "user", "content": "hi"}]), 404, "not_found_error")
refused("count_tokens is not served", lambda: claude.messages.count_tokens(model=LLM, messages=[{"role": "user", "content": "hi"}]), 404, "not_found_error")
refused("cache_control is refused", lambda: claude.messages.create(model=LLM, max_tokens=16, messages=[{"role": "user", "content": [{"type": "text", "text": "hi", "cache_control": {"type": "ephemeral"}}]}]), 400, "invalid_request_error")
bad = anthropic.Anthropic(base_url=claude.base_url, api_key="bkai_0123456789abcdef_" + "00" * 32, http_client=http, max_retries=0)
refused("a wrong key is authentication_error", lambda: bad.models.list(), 401, "authentication_error")

print(f"{ok} checks passed, {len(failed)} failed")
for label in failed:
    print("  FAILED", label)
sys.exit(1 if failed else 0)
