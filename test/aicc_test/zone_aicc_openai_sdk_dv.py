# Step 4 of the zone-aicc DV: the official OpenAI SDK against alice's protocol server (non-streaming),
# with the sub-account key zone_aicc_provider_dv.mjs wrote to its output file:
#   BUCKYOS_TEST_DNS=<sn ip> uv run --no-project --with openai --with dnspython \
#     python test/aicc_test/zone_aicc_openai_sdk_dv.py ./zone_aicc_dv.out.json
import json, os, socket, sys
import dns.resolver, openai
import httpx2 as httpx

cfg = json.load(open(sys.argv[1]))
resolver = dns.resolver.Resolver(configure=False)
resolver.nameservers = [os.environ["BUCKYOS_TEST_DNS"]]
address = resolver.resolve(cfg["host"], "A")[0].to_text()
real = socket.getaddrinfo
socket.getaddrinfo = lambda host, *a, **k: real(address if host == cfg["host"] else host, *a, **k)
client = openai.OpenAI(
    base_url=f"https://{cfg['host']}/kapi/aicc/openai/v1",
    api_key=cfg["sub_key"],
    http_client=httpx.Client(verify=os.path.expanduser("~/buckycli/ca/buckyos_test_ca_ca_cert.pem")),
)
ok = 0
def check(cond, label, detail=None):
    global ok
    if not cond:
        print("FAILED", label, detail); sys.exit(1)
    ok += 1; print("PASS", label)

print(json.dumps({"host": cfg["host"], "via": address, "sdk": openai.__version__}))
models = [m.id for m in client.models.list()]
check(cfg["model"] in models and cfg["embedding"] in models, "/models lists the exact models", models[:6])
reply = client.chat.completions.create(model=cfg["model"], messages=[{"role": "user", "content": "Reply with the single word: pong"}], max_tokens=64)
print(json.dumps({"id": reply.id, "content": reply.choices[0].message.content, "finish": reply.choices[0].finish_reason, "usage": reply.usage.model_dump() if reply.usage else None}))
check("pong" in (reply.choices[0].message.content or "").lower(), "chat.completions.create answers through the SDK")
tool = client.chat.completions.create(
    model=cfg["model"], max_tokens=256,
    messages=[{"role": "user", "content": "What is the weather in Paris? Use the tool."}],
    tools=[{"type": "function", "function": {"name": "get_weather", "description": "Weather of a city",
             "parameters": {"type": "object", "properties": {"city": {"type": "string"}}, "required": ["city"]}}}],
)
calls = tool.choices[0].message.tool_calls or []
print(json.dumps({"tool_calls": [c.model_dump() for c in calls], "finish": tool.choices[0].finish_reason}))
check(calls and calls[0].function.name == "get_weather" and "paris" in calls[0].function.arguments.lower(), "a tool call comes back in OpenAI form")
emb = client.embeddings.create(model=cfg["embedding"], input=["hello", "world"])
check(len(emb.data) == 2 and len(emb.data[0].embedding) > 0, "embeddings (the SDK asks for base64) decode", len(emb.data))
for label, call in [
    ("stream: true is refused", lambda: client.chat.completions.create(model=cfg["model"], messages=[{"role": "user", "content": "hi"}], stream=True)),
    ("a usecase name is not a model", lambda: client.chat.completions.create(model="llm.chat", messages=[{"role": "user", "content": "hi"}])),
]:
    try:
        call(); check(False, label, "no error")
    except openai.APIStatusError as error:
        print(json.dumps({"status": error.status_code, "body": error.body}))
        check(error.status_code in (400, 404), label)
bad = openai.OpenAI(base_url=client.base_url, api_key="bkai_0123456789abcdef_" + "00" * 32, http_client=client._client)
try:
    bad.models.list(); check(False, "a wrong key is refused", "no error")
except openai.APIStatusError as error:
    check(error.status_code == 401, "a wrong key is refused", error.status_code)
print(f"{ok} checks passed")
