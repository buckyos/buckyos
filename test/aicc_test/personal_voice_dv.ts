// Personal voice DV (notepads/aicc-audio-tts-personal-voice-todo.md, acceptance).
//
// Runs against a real Zone, phase by phase, so the operator can restart the
// Zone or stop a device between phases. State (the issued voice_ref, timings)
// is kept in $VOICE_DV_DIR/state.json.
//
//   deno run -A --unsafely-ignore-certificate-errors personal_voice_dv.ts <phase>
//
// Phases:
//   providers  add (or update) two vLLM-Omni speech devices: A (bound) and B
//   compat     a preset-voice request still works; native voice IDs and
//              unissued references are refused
//   register   upload the reference recording as a Zone object, register it
//              on device A, list it
//   speak      English and Japanese narration with the voice, by usecase path
//              and by exact model; an exact model of another Provider is refused
//   isolate    run while device A is stopped: usecase and exact requests fail
//              and nothing is sent elsewhere
//   peer       another user can neither use, list nor delete the voice
//   delete     the owner deletes it; replays of earlier requests fail
//   token      print the owner's session token (for the CLI checks)
//
// Environment: VOICE_DV_DIR (output, required), VOICE_DV_REFERENCE (wav),
// VOICE_DV_REFERENCE_TEXT, VOICE_DV_KEY_A / VOICE_DV_KEY_B (device API keys),
// VOICE_DV_URL_A / VOICE_DV_URL_B, VOICE_DV_PEER_USER / VOICE_DV_PEER_PASSWORD,
// VOICE_DV_CLOUD_TTS (a preset-voice exact model, default the Gemini one),
// VOICE_DV_EXACT_MODEL (the voice-cloning model; with a local one, skip
// `providers` and stop the model App for `isolate`), VOICE_DV_ROUND (a label
// that makes a repeated `speak` send new requests rather than replay).

import { buckyos, ndm, ndm_proxy } from "buckyos";
import { initTestRuntime } from "../test_helpers/buckyos_client.ts";

const env = (name: string, fallback?: string): string => {
  const value = Deno.env.get(name)?.trim();
  if (value) return value;
  if (fallback !== undefined) return fallback;
  throw new Error(`${name} is required`);
};

const DIR = env("VOICE_DV_DIR");
const MODEL_ID = "Qwen/Qwen3-TTS-12Hz-1.7B-Base";
const DEVICE_A = "voice-device-a";
const DEVICE_B = "voice-device-b";
// VOICE_DV_EXACT_MODEL: the Zone's own model instead of device A, e.g. qwen3-tts-12hz-0.6b-base@local (local-model phase 2).
const EXACT_A = env("VOICE_DV_EXACT_MODEL", `${MODEL_ID}@${DEVICE_A}`);
const ROUND = env("VOICE_DV_ROUND", "");
const CLOUD_TTS = env("VOICE_DV_CLOUD_TTS", "gemini-2.5-flash-preview-tts@gemini-default");
const NARRATION = {
  en: { text: "When she blew out the candles, everyone started clapping.", language: "en-US" },
  ja: { text: "ろうそくを吹き消すと、みんなが拍手しました。", language: "ja-JP" },
};

type State = Record<string, unknown>;
const statePath = `${DIR}/state.json`;
async function loadState(): Promise<State> {
  try {
    return JSON.parse(await Deno.readTextFile(statePath));
  } catch {
    return {};
  }
}
async function saveState(state: State) {
  await Deno.mkdir(DIR, { recursive: true });
  await Deno.writeTextFile(statePath, JSON.stringify(state, null, 2));
}

let failures = 0;
function check(name: string, ok: boolean, detail: unknown = "") {
  if (!ok) failures++;
  console.log(`${ok ? "PASS" : "FAIL"} ${name}${detail === "" ? "" : ` — ${typeof detail === "string" ? detail : JSON.stringify(detail)}`}`);
}

// deno-lint-ignore no-explicit-any
function errorOf(error: any): { code?: string; reason?: string; message: string } {
  const text = String(error?.message ?? error);
  const data = error?.data ?? error?.error?.data;
  let parsed: Record<string, unknown> | undefined;
  for (const candidate of [data, error?.details]) {
    if (candidate && typeof candidate === "object") parsed = candidate as Record<string, unknown>;
  }
  if (!parsed) {
    const match = text.match(/\{.*\}/s);
    if (match) {
      try {
        parsed = JSON.parse(match[0]);
      } catch { /* not JSON */ }
    }
  }
  const details = (parsed?.details ?? parsed?.data) as Record<string, unknown> | undefined;
  return {
    code: (parsed?.code as string | undefined) ?? text.match(/\b(resource_not_permitted|invalid_request|no_provider_available|unsupported_operation|provider_error)\b/)?.[1],
    reason: (details?.reason as string | undefined) ?? text.match(/"reason":"([a-z_]+)"/)?.[1],
    message: text,
  };
}

async function expectRefused(name: string, run: () => Promise<unknown>, reason?: string) {
  try {
    const result = await run();
    check(name, false, { unexpected_success: result });
  } catch (error) {
    const e = errorOf(error);
    check(name, reason === undefined || e.reason === reason || e.message.includes(reason), `${e.code ?? ""} ${e.reason ?? ""} :: ${e.message.slice(0, 300)}`);
  }
}

// deno-lint-ignore no-explicit-any
async function waitTask(taskId: string): Promise<any> {
  const tm = buckyos.getTaskManagerClient();
  for (let i = 0; i < 600; i++) {
    // deno-lint-ignore no-explicit-any
    const task: any = await tm.getTask(taskId);
    if (task?.phase === "Terminal") return task;
    await new Promise((r) => setTimeout(r, 1000));
  }
  throw new Error(`task ${taskId} did not finish`);
}

async function readObject(objId: string): Promise<Uint8Array> {
  // deno-lint-ignore no-explicit-any
  const reader: any = await (ndm_proxy as any).createNdmProxyClient().openReader({ obj_id: objId });
  return new Uint8Array(await new Response(reader.stream ?? reader.body ?? reader).arrayBuffer());
}

async function ffprobeSeconds(path: string): Promise<number> {
  const out = await new Deno.Command("ffprobe", {
    args: ["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", path],
  }).output();
  return Number(new TextDecoder().decode(out.stdout).trim());
}

// deno-lint-ignore no-explicit-any
async function speak(aicc: any, voiceRef: string, which: "en" | "ja", exactModel: string, idempotencyKey?: string) {
  const started = Date.now();
  const response = await aicc.audioTextToSpeech({
    exact_model: exactModel,
    text: NARRATION[which].text,
    voice: { voice_ref: voiceRef, language: NARRATION[which].language },
    output: { media_type: "audio/wav" },
    ...(idempotencyKey ? { idempotency_key: idempotencyKey } : {}),
  });
  const task = response.status === "succeeded" ? null : await waitTask(response.task_id);
  const result = task ? (task.result?.result ?? task.result ?? task.data?.aicc?.output) : response;
  if (task && task.outcome !== "Succeeded" && task.outcome !== "Completed") {
    throw new Error(`task ${response.task_id} ${task.outcome}: ${JSON.stringify(task.error ?? task.message)}`);
  }
  const audio = result?.audio ?? response.audio;
  if (!audio?.obj_id) throw new Error(`no audio in ${JSON.stringify(result).slice(0, 400)}`);
  return { taskId: response.task_id as string, objId: audio.obj_id as string, elapsedMs: Date.now() - started };
}

async function phaseProviders() {
  const { buckyos } = await initTestRuntime();
  const aicc = buckyos.getAiccClient();
  const listed = await aicc.listProviders();
  for (const [name, url, key] of [
    [DEVICE_A, env("VOICE_DV_URL_A", "http://127.0.0.1:8091/v1"), env("VOICE_DV_KEY_A")],
    [DEVICE_B, env("VOICE_DV_URL_B", "http://127.0.0.1:8092/v1"), env("VOICE_DV_KEY_B")],
  ]) {
    if (listed.providers.some((provider) => provider.provider_instance_name === name)) {
      await aicc.deleteProvider({ provider_instance_name: name });
    }
    const added = await aicc.addProvider({
      provider_instance_name: name,
      provider_type: "local_inference",
      provider_profile_id: "vllm-omni",
      base_url: url,
      credentials: { api_token: { inline_secret: key } },
      timeout_ms: 600_000,
    // deno-lint-ignore no-explicit-any
    } as any);
    check(`add ${name}`, added.ok, added);
  }
  const after = await aicc.listProviders();
  for (const name of [DEVICE_A, DEVICE_B]) {
    const view = after.providers.find((provider) => provider.provider_instance_name === name);
    check(`${name} inventory loaded`, view?.inventory.state === "loaded" && view.inventory.model_count >= 1, view?.inventory);
  }
}

async function phaseCompat() {
  const { buckyos } = await initTestRuntime();
  const aicc = buckyos.getAiccClient();
  const response = await aicc.audioTextToSpeech({
    exact_model: CLOUD_TTS,
    text: "Compatibility check for preset voices.",
    voice: { language: "en-US", style: "warm" },
  });
  const task = await waitTask(response.task_id);
  check("preset voice on the cloud model still works", task.outcome === "Succeeded" || task.outcome === "Completed", task.outcome);
  // Bypass the SDK's own checks: the server must refuse too.
  const raw = buckyos.getServiceRpcClient("aicc");
  await expectRefused("server refuses a native voice_id", () =>
    raw.call("audio.tts", { exact_model: CLOUD_TTS, text: "x", voice: { voice_id: "alloy" } }));
  await expectRefused("server refuses an unissued voice_ref", () =>
    raw.call("audio.tts", { exact_model: CLOUD_TTS, text: "x", voice: { voice_ref: "alloy" } }));
  await expectRefused("server refuses a well-formed but unknown voice_ref", () =>
    raw.call("audio.tts", { exact_model: EXACT_A, text: "x", voice: { voice_ref: "vref_00000000000000000000000000000000" } }), "voice_ref_unavailable");
}

async function phaseRegister() {
  const { buckyos } = await initTestRuntime();
  const aicc = buckyos.getAiccClient();
  const state = await loadState();
  const bytes = await Deno.readFile(env("VOICE_DV_REFERENCE"));
  // The phone flow: the recording is a file the user picks, made a Zone object.
  const rpc = buckyos.getServiceRpcClient("nfs-server");
  const url = buckyos.getZoneServiceURL("nfs-server");
  const endpoint = url.slice(0, url.indexOf("/kapi/"));
  const sessionToken = rpc.getSessionToken();
  const file = new File([bytes], "reference.wav", { type: "audio/wav" });
  // deno-lint-ignore no-explicit-any
  const sdk = ndm as any;
  const snapshot = await sdk.importFiles([file], { mode: "single_file", endpoint, sessionToken });
  try {
    await sdk.ensureUploaded(snapshot.sessionId, { endpoint, sessionToken });
    const objId = snapshot.selection.objectId as string;
    console.log("reference object", objId, bytes.length, "bytes");
    const started = Date.now();
    const voice = await aicc.audioVoiceCreate({
      exact_model: EXACT_A,
      reference_audio: { kind: "named_object", obj_id: objId },
      reference_text: env("VOICE_DV_REFERENCE_TEXT"),
      name: "DV voice",
    });
    const elapsed = Date.now() - started;
    check("voice registered on device A", voice.voice_ref.startsWith("vref_") && voice.exact_model === EXACT_A, voice);
    state.voice_ref = voice.voice_ref;
    state.reference_obj_id = objId;
    state.register_ms = elapsed;
    await saveState(state);
    const listed = await aicc.audioVoiceList();
    check("the owner lists the voice", listed.voices.some((item) => item.voice_ref === voice.voice_ref), listed);
  } finally {
    sdk.releaseImportSession(snapshot.sessionId);
  }
}

async function phaseSpeak() {
  const { buckyos } = await initTestRuntime();
  const aicc = buckyos.getAiccClient();
  const state = await loadState();
  const voiceRef = state.voice_ref as string;
  for (const which of ["en", "ja"] as const) {
    // Usecase path: route.resolve decides with the voice, then the typed call.
    const route = await aicc.routeResolve({
      api_type: "audio.tts",
      logical_model: "audio.tts",
      requirements: { canonical_fields: { "/voice": { value: { voice_ref: voiceRef, language: NARRATION[which].language } } } },
    // deno-lint-ignore no-explicit-any
    } as any);
    check(`${which}: usecase path resolves to the bound model`, route.selected_exact_model === EXACT_A, route.selected_exact_model);
    // VOICE_DV_ROUND makes a repeated `speak` (after an unload or a reinstall) send new requests instead of replaying.
    const key = `voice-dv-${which}-${voiceRef.slice(-8)}${ROUND ? `-${ROUND}` : ""}`;
    const spoken = await speak(aicc, voiceRef, which, route.selected_exact_model, key);
    const path = `${DIR}/narration_${which}.wav`;
    await Deno.writeFile(path, await readObject(spoken.objId));
    const seconds = await ffprobeSeconds(path);
    check(`${which}: WAV plays`, seconds > 1, { seconds, elapsed_ms: spoken.elapsedMs, task_id: spoken.taskId });
    state[`speak_${which}`] = { ...spoken, seconds, idempotency_key: key, path };
  }
  await saveState(state);
  await expectRefused("an exact model of another Provider is refused, not served", () =>
    aicc.audioTextToSpeech({ exact_model: CLOUD_TTS, text: NARRATION.en.text, voice: { voice_ref: voiceRef } }), "voice_ref_model_mismatch");
  await expectRefused("the Base model takes no style, and says so", () =>
    aicc.audioTextToSpeech({ exact_model: EXACT_A, text: NARRATION.en.text, voice: { voice_ref: voiceRef, style: "warm" } }), "voice_option_unsupported");
  await expectRefused("a language the model does not speak is named", () =>
    aicc.audioTextToSpeech({ exact_model: EXACT_A, text: "สวัสดี", voice: { voice_ref: voiceRef, language: "th-TH" } }), "voice_option_unsupported");
}

async function phaseIsolate() {
  const { buckyos } = await initTestRuntime();
  const aicc = buckyos.getAiccClient();
  const state = await loadState();
  const voiceRef = state.voice_ref as string;
  await expectRefused("usecase path fails while the device is stopped", () =>
    aicc.routeResolve({
      api_type: "audio.tts",
      logical_model: "audio.tts",
      requirements: { canonical_fields: { "/voice": { value: { voice_ref: voiceRef, language: "en-US" } } } },
    // deno-lint-ignore no-explicit-any
    } as any).then((route) => aicc.audioTextToSpeech({
      exact_model: route.selected_exact_model, text: NARRATION.en.text, voice: { voice_ref: voiceRef, language: "en-US" },
    })).then(async (response) => {
      const task = await waitTask(response.task_id);
      if (task.outcome === "Succeeded") return task;
      throw new Error(JSON.stringify(task.error));
    }));
  await expectRefused("exact model fails while the device is stopped", async () => {
    const response = await aicc.audioTextToSpeech({ exact_model: EXACT_A, text: NARRATION.ja.text, voice: { voice_ref: voiceRef, language: "ja-JP" } });
    const task = await waitTask(response.task_id);
    if (task.outcome === "Succeeded") return task;
    throw new Error(JSON.stringify(task.error));
  });
}

async function obtainPeerToken(): Promise<string> {
  const user = env("VOICE_DV_PEER_USER", "voicedvpeer");
  const password = env("VOICE_DV_PEER_PASSWORD", "voice-dv-2026");
  const { buckyos } = await initTestRuntime();
  // deno-lint-ignore no-explicit-any
  const hash = (buckyos as any).hashPassword as (u: string, p: string, n?: number) => string;
  const url = (service: string) => buckyos.getZoneServiceURL(service);
  // deno-lint-ignore no-explicit-any
  const Krpc = (buckyos as any).kRPCClient;
  const target = { kind: "system", service_id: "control-panel" };
  const login = async () => {
    const nonce = Date.now();
    const rpc = new Krpc(url("verify-hub"), null, nonce);
    return await rpc.call("login_by_password", { type: "password", username: user, password: hash(user, password, nonce), target, login_nonce: nonce });
  };
  try {
    return (await login()).session_token;
  } catch {
    const nonce = Date.now();
    const sudo = await new Krpc(url("verify-hub"), null, nonce).call("sudo_by_password", {
      username: "devtest", password: hash("devtest", env("BUCKYOS_TEST_ADMIN_PASSWORD", "bucky2025"), nonce), target, login_nonce: nonce,
    });
    // deno-lint-ignore no-explicit-any
    const cp: any = buckyos.getServiceRpcClient("control-panel");
    await cp.call("user.create", { user_id: user, password_hash: hash(user, password), show_name: "Voice DV peer", user_type: "user" }, { sessionToken: sudo.session_token });
    return (await login()).session_token;
  }
}

async function phasePeer() {
  const state = await loadState();
  const voiceRef = state.voice_ref as string;
  const token = await obtainPeerToken();
  // deno-lint-ignore no-explicit-any
  const Krpc = (buckyos as any).kRPCClient;
  const peer = new Krpc(buckyos.getZoneServiceURL("aicc"), token, Date.now());
  await expectRefused("another user cannot speak with the voice", () =>
    peer.call("audio.tts", { exact_model: EXACT_A, text: "peer", voice: { voice_ref: voiceRef } }), "voice_ref_unavailable");
  await expectRefused("another user cannot delete the voice", () =>
    peer.call("audio.voice.delete", { voice_ref: voiceRef }), "voice_ref_unavailable");
  const listed = await peer.call("audio.voice.list", {});
  check("another user does not list it", !(listed.voices ?? []).some((v: { voice_ref: string }) => v.voice_ref === voiceRef), listed);
}

async function phaseDelete() {
  const { buckyos } = await initTestRuntime();
  const aicc = buckyos.getAiccClient();
  const state = await loadState();
  const voiceRef = state.voice_ref as string;
  const deleted = await aicc.audioVoiceDelete(voiceRef);
  check("the owner deletes the voice", deleted.deleted && deleted.device_cleared, deleted);
  const listed = await aicc.audioVoiceList();
  check("it is no longer listed", !listed.voices.some((item) => item.voice_ref === voiceRef), listed);
  const en = state.speak_en as { idempotency_key: string };
  // The same request with the same idempotency key once succeeded.
  await expectRefused("replay of an earlier successful request fails", () =>
    aicc.audioTextToSpeech({
      exact_model: EXACT_A, text: NARRATION.en.text, voice: { voice_ref: voiceRef, language: "en-US" },
      output: { media_type: "audio/wav" }, idempotency_key: en.idempotency_key,
    }), "voice_ref_unavailable");
  await expectRefused("usecase path fails after deletion", () =>
    aicc.routeResolve({
      api_type: "audio.tts", logical_model: "audio.tts",
      requirements: { canonical_fields: { "/voice": { value: { voice_ref: voiceRef } } } },
    // deno-lint-ignore no-explicit-any
    } as any), "voice_ref_unavailable");
  // A repeated delete by the owner is idempotent and never brings it back.
  const again = await aicc.audioVoiceDelete(voiceRef);
  const relisted = await aicc.audioVoiceList();
  check("deleting again is idempotent and does not re-create the voice",
    again.deleted && !relisted.voices.some((item) => item.voice_ref === voiceRef), again);
}

async function phaseToken() {
  await initTestRuntime();
  console.log(buckyos.getServiceRpcClient("aicc").getSessionToken());
}

const phases: Record<string, () => Promise<void>> = {
  providers: phaseProviders,
  compat: phaseCompat,
  register: phaseRegister,
  speak: phaseSpeak,
  isolate: phaseIsolate,
  peer: phasePeer,
  delete: phaseDelete,
  token: phaseToken,
};
const phase = Deno.args[0];
if (!phases[phase]) {
  console.error(`phase must be one of ${Object.keys(phases).join(", ")}`);
  Deno.exit(2);
}
await phases[phase]();
console.log(failures === 0 ? `phase ${phase}: ok` : `phase ${phase}: ${failures} failed`);
Deno.exit(failures === 0 ? 0 : 1);
