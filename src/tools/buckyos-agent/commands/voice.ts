// voice — audio.voice.create / audio.voice.list / audio.voice.delete
// Doc: notepads/local-model-phase2-todo.md §4.12.4; aicc-audio-tts-personal-voice-todo.md
//
// The caller's own voices, for `text_to_speech --voice-ref`. Not inference
// methods: no task, no usage event; called on the SDK client directly.

import {
  ArgError,
  bailArgError,
  COMMON_OPTIONS_HELP,
  parseArgvOrExit,
  requireString,
} from "../lib/cli.ts";
import { initRuntime } from "../lib/runtime.ts";
import { isUrl, isNamedObjectRef, isBucketObjectRef, resolveInputResource } from "../lib/io.ts";
import {
  bailAiccError,
  bailRuntimeError,
  emitAndExit,
  errorResult,
  EXIT_ARG_ERROR,
  EXIT_SUCCESS,
  successResult,
} from "../lib/result.ts";
import { JsonValue } from "../lib/types.ts";

const TOOL = "voice";
const VOICE_REF = /^vref_[0-9a-f]{32}$/;
/** What AICC keeps as the reference: WAV or MP3, at most 30 seconds. */
const KEPT_EXTENSIONS = [".wav", ".mp3"];

export const HELP = `Usage:
  voice list
  voice create <recording> --text <transcript> [--model <exact model>] [--name <label>]
  voice delete <vref_...>

The user's own voices, spoken by text_to_speech --voice-ref <vref_...>.

create registers a recording of the user's voice: a local file, URL,
obj://bucket/... or named_object:cyfile:..., at most 30 seconds. WAV or MP3 is
sent as is; other local formats are converted to 24 kHz mono WAV with ffmpeg.
--text is the exact words spoken in the recording. --model is the local
voice-cloning model, e.g. qwen3-tts-12hz-1.7b-base@local; without it the
local one is used (the larger if both are deployed). The recording is kept by
the Zone's AI service until the voice is deleted, and only sent to the Zone's
own local model. Only register a recording of the user, with their consent.
${COMMON_OPTIONS_HELP}`;

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** The exact names of the local models that clone a voice from a kept recording. */
export function localVoiceModels(response: unknown): string[] {
  const models = isRecord(response) && Array.isArray(response.models) ? (response.models as unknown[]).filter(isRecord) : [];
  return models
    .filter((m) => {
      const ops = isRecord(m.operations) ? m.operations : {};
      return typeof m.exact_model === "string" && m.exact_model.endsWith("@local") &&
        typeof ops["audio.tts"] === "string" && (ops["audio.tts"] as string).startsWith("llama-server-tts/");
    })
    .map((m) => m.exact_model as string)
    .sort((a, b) => Number(b.includes("1.7b")) - Number(a.includes("1.7b")) || a.localeCompare(b));
}

/** A local recording AICC does not keep as is, converted to 24 kHz mono WAV. */
async function keptRecording(path: string): Promise<{ path: string; cleanup?: () => Promise<void> }> {
  const lower = path.toLowerCase();
  if (KEPT_EXTENSIONS.some((ext) => lower.endsWith(ext))) return { path };
  const dir = await Deno.makeTempDir({ prefix: "voice-" });
  const out = `${dir}/recording.wav`;
  let status;
  try {
    status = await new Deno.Command("ffmpeg", {
      args: ["-v", "error", "-y", "-i", path, "-ac", "1", "-ar", "24000", "-c:a", "pcm_s16le", out],
      stdout: "null",
      stderr: "piped",
    }).output();
  } catch {
    await Deno.remove(dir, { recursive: true });
    throw new ArgError(`${path} is not WAV or MP3 and ffmpeg is not available to convert it`);
  }
  if (!status.success) {
    await Deno.remove(dir, { recursive: true });
    throw new ArgError(`ffmpeg could not convert ${path}: ${new TextDecoder().decode(status.stderr).trim()}`);
  }
  return { path: out, cleanup: () => Deno.remove(dir, { recursive: true }) };
}

export async function run(argv: string[]): Promise<never> {
  const parsed = parseArgvOrExit(TOOL, HELP, argv);
  const [sub, target, ...rest] = parsed.positional;
  const usage = (error: string): never =>
    emitAndExit(errorResult(TOOL, `${TOOL} => arg_error`, HELP, { error }), EXIT_ARG_ERROR);
  if (rest.length) usage(`unexpected arguments: ${rest.join(" ")}`);
  if (sub === "list") {
    if (target) usage("list takes no argument");
  } else if (sub === "delete") {
    if (!target || !VOICE_REF.test(target)) usage("delete needs a voice reference vref_...");
  } else if (sub === "create") {
    if (!target) usage("create needs a recording");
  } else {
    usage(sub ? `unknown subcommand ${sub}` : "missing subcommand");
  }
  const method = `audio.voice.${sub}`;

  let text: string | undefined;
  let model: string | undefined;
  let name: string | undefined;
  try {
    text = requireString(parsed.flags, "text");
    model = requireString(parsed.flags, "model") ?? parsed.common.model;
    name = requireString(parsed.flags, "name");
    if (sub === "create" && !text?.trim()) throw new ArgError("--text is required: the exact words of the recording");
  } catch (err) {
    if (err instanceof ArgError) bailArgError(TOOL, err);
    throw err;
  }

  let runtime;
  try {
    runtime = await initRuntime();
  } catch (err) {
    bailRuntimeError(TOOL, err);
  }
  const client = runtime.buckyos.getAiccClient();

  if (sub === "list") {
    let response: JsonValue;
    try {
      response = await client.audioVoiceList() as unknown as JsonValue;
    } catch (err) {
      bailAiccError(TOOL, method, err);
    }
    const voices = isRecord(response) && Array.isArray(response.voices) ? (response.voices as unknown[]).filter(isRecord) : [];
    const lines = [`${voices.length} voice(s)`, ...voices.map((v) => `- ${v.voice_ref} ${v.name ?? ""} (${v.exact_model})`.replace("  (", " ("))];
    emitAndExit(successResult(TOOL, `${TOOL} => done`, lines.join("\n"), { method, response }), EXIT_SUCCESS);
  }

  if (sub === "delete") {
    let response: JsonValue;
    try {
      response = await client.audioVoiceDelete(target) as unknown as JsonValue;
    } catch (err) {
      bailAiccError(TOOL, method, err);
    }
    emitAndExit(successResult(TOOL, `${TOOL} => done`, `deleted ${target}`, { method, response }), EXIT_SUCCESS);
  }

  // create
  if (!model) {
    let models: string[];
    try {
      models = localVoiceModels(await client.listModels());
    } catch (err) {
      bailAiccError(TOOL, "models.list", err);
    }
    if (!models.length) {
      emitAndExit(
        errorResult(TOOL, `${TOOL} => no_local_voice_model`, "No local voice-cloning model is deployed. An administrator deploys Qwen3-TTS in AI Center's model page.", {
          method,
        }),
        EXIT_ARG_ERROR,
      );
    }
    model = models[0];
  }
  const local = !isUrl(target) && !isNamedObjectRef(target) && !isBucketObjectRef(target);
  let recording: { path: string; cleanup?: () => Promise<void> } = { path: target };
  let referenceAudio;
  try {
    if (local) recording = await keptRecording(target);
    referenceAudio = await resolveInputResource(recording.path, "audio/*");
  } catch (err) {
    await recording.cleanup?.();
    if (err instanceof ArgError) bailArgError(TOOL, err);
    bailArgError(TOOL, new ArgError(`cannot read ${target}: ${err instanceof Error ? err.message : String(err)}`));
  }
  await recording.cleanup?.();
  let response: JsonValue;
  try {
    response = await client.audioVoiceCreate({
      exact_model: model,
      // deno-lint-ignore no-explicit-any
      reference_audio: referenceAudio as any,
      reference_text: text!,
      ...(name ? { name } : {}),
    }) as unknown as JsonValue;
  } catch (err) {
    bailAiccError(TOOL, method, err);
  }
  const ref = isRecord(response) ? response.voice_ref : undefined;
  emitAndExit(
    successResult(TOOL, `${TOOL} => done`, `registered ${ref} on ${model}; speak with: text_to_speech <text> --voice-ref ${ref}`, {
      method,
      exact_model: model,
      response,
    }),
    EXIT_SUCCESS,
  );
}

if (import.meta.main) {
  await run(Deno.args);
}
