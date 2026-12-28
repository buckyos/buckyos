import { ArgError } from "./cli.ts";
import { buildRequest } from "../commands/gen_image.ts";

function flags(entries: Record<string, string>): Map<string, string | true> {
  return new Map(Object.entries(entries));
}

function assertEquals(actual: unknown, expected: unknown): void {
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) throw new Error(`expected ${e}, got ${a}`);
}

function assertArgError(run: () => unknown, flag: string): void {
  try {
    run();
  } catch (err) {
    if (err instanceof ArgError && err.message.includes(flag)) return;
    throw err;
  }
  throw new Error(`expected an ArgError naming ${flag}`);
}

Deno.test("gen_image passes model-defined values through for AICC to check", () => {
  // Values a model may offer that the old fixed lists rejected.
  assertEquals(
    buildRequest(
      "lamp",
      flags({ aspect: "21:9", size: "2K", quality: "xhigh", n: "2", seed: "0", negative: "text", format: "jpg" }),
    ),
    {
      prompt: "lamp",
      negative_prompt: "text",
      n: 2,
      aspect_ratio: "21:9",
      size: "2K",
      quality: "xhigh",
      seed: 0,
      output: { media_type: "image/jpeg" },
    },
  );
  assertEquals(buildRequest("lamp", flags({ size: "1536*1024" })).size, "1536*1024");
  assertEquals(buildRequest("lamp", flags({ size: "auto" })).size, "auto");
});

Deno.test("gen_image still checks --n and --seed are integers of the right sign", () => {
  for (const n of ["0", "-1", "1.5", "two", "1e300"]) assertArgError(() => buildRequest("lamp", flags({ n })), "--n");
  for (const seed of ["-1", "1.5", "seed", "1e300"]) {
    assertArgError(() => buildRequest("lamp", flags({ seed })), "--seed");
  }
  assertArgError(() => buildRequest("lamp", flags({ format: "gif" })), "--format");
});
