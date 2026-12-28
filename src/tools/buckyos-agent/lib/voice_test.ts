import { localVoiceModels } from "../commands/voice.ts";
import { EXIT_ARG_ERROR } from "./result.ts";

function assertEquals(actual: unknown, expected: unknown, what = ""): void {
  const actualJson = JSON.stringify(actual);
  const expectedJson = JSON.stringify(expected);
  if (actualJson !== expectedJson) throw new Error(`${what} expected ${expectedJson}, got ${actualJson}`);
}

Deno.test("voice create defaults to the local voice-cloning model, the larger first", () => {
  const model = (exact: string, op?: string) => ({ exact_model: exact, api_types: ["audio.tts"], operations: op ? { "audio.tts": op } : {} });
  const listed = {
    models: [
      model("qwen3-tts-12hz-0.6b-base@local", "llama-server-tts/audio.speech"),
      model("qwen3-tts-12hz-1.7b-base@local", "llama-server-tts/audio.speech"),
      // a user's own vLLM-Omni keeps voices on its device: not this command's default
      model("Qwen/Qwen3-TTS-12Hz-1.7B-Base@voice-device-a", "legacy-openai-audio/audio.speech"),
      model("gpt-4o-mini-tts@openai", "openai-audio/audio.speech"),
      model("broken@local"),
    ],
  };
  assertEquals(localVoiceModels(listed), ["qwen3-tts-12hz-1.7b-base@local", "qwen3-tts-12hz-0.6b-base@local"]);
  assertEquals(localVoiceModels({ models: [] }), []);
  assertEquals(localVoiceModels(null), []);
});

Deno.test("voice refuses bad arguments before calling anything", async () => {
  const run = async (...args: string[]) => {
    const out = await new Deno.Command(Deno.execPath(), {
      args: ["run", "--allow-all", new URL("../aicc-tool.ts", import.meta.url).pathname, "voice", ...args],
      stdout: "piped",
      stderr: "piped",
    }).output();
    return { code: out.code, json: JSON.parse(new TextDecoder().decode(out.stdout).trim().split("\n").pop() ?? "{}") };
  };
  for (const args of [[], ["speak"], ["delete", "nope"], ["create", "a.wav"], ["list", "x"]]) {
    const { code, json } = await run(...args);
    assertEquals(code, EXIT_ARG_ERROR, args.join(" "));
    assertEquals(json.status, "error", args.join(" "));
  }
});
