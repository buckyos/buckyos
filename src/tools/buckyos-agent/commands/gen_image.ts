// gen_image — helper.text_to_image → images.generate
// Doc: aicc_agent_cli_tools.md §3.1
//
// 这个文件是 Agent 写自己的 AICC 工具的范本。结构上从上到下就是一份配方:
//
//   1) 解析 argv → 位置参数 + 选项
//   2) 构造 canonical helper request
//   3) initRuntime() 拿到登录后的 BuckyOS 会话
//   4) callAicc() 同步调用 + 等待 task 完成
//   5) 把产物交到本 Agent 的 artifacts 桶（obj://bucket/...），需要时另存本地
//   6) emit() 一行 AgentToolResult JSON 给上游
//
// 改用途时，主要变化点只有 (1) (2) (5)；(3)(4)(6) 是机械的。

import { ndm_proxy } from "buckyos";

import {
  ArgError,
  bailArgError,
  COMMON_OPTIONS_HELP,
  DELIVERY_HELP,
  flagInt,
  parseArgvOrExit,
  requireString,
} from "../lib/cli.ts";
import { initRuntime } from "../lib/runtime.ts";
import {
  commonPolicyOptions,
  describeFailure,
  textToImage,
} from "../lib/aicc.ts";
import type { TextToImageOptions } from "../lib/aicc.ts";
import {
  pickArtifact,
  deliverArtifact,
  deliveredSummary,
} from "../lib/io.ts";
import {
  bailAiccError,
  bailAiccFailed,
  bailIoError,
  bailNoArtifact,
  bailRuntimeError,
  emitAndExit,
  errorResult,
  EXIT_ARG_ERROR,
  EXIT_SUCCESS,
  successResult,
} from "../lib/result.ts";

const TOOL = "gen_image";
const METHOD = "helper.text_to_image";
const DEFAULT_LOGICAL_MODEL = "image.txt2img";

export const HELP = `Usage: gen_image <prompt> [output_image] [options]

Positional:
  <prompt>            Text prompt
  [output_image]      Optional local copy of the generated image

Options:
  --negative <text>
  --n <count>
  --aspect <W:H>         e.g. 16:9, 21:9
  --size <WxH|2K|auto>   e.g. 1536x1024, 2K
  --quality <level>      whatever the model offers, e.g. low, medium, high
  --seed <int>
  --format <png|jpg|webp>
Which values a model takes: ai_provider models --api-type image.txt2img.
AICC checks --size and --aspect; a model ignores options it lacks.
${COMMON_OPTIONS_HELP}${DELIVERY_HELP}`;

function formatToMime(format: string | undefined): string | undefined {
  if (!format) return undefined;
  if (format === "png") return "image/png";
  if (format === "jpg" || format === "jpeg") return "image/jpeg";
  if (format === "webp") return "image/webp";
  throw new ArgError(`--format invalid: ${format}`);
}

/**
 * The canonical helper request for these flags. Size and aspect spellings
 * and the values a model accepts are checked by AICC, not here; only `--n`
 * and `--seed` must be integers of the right sign.
 */
export function buildRequest(
  prompt: string,
  flags: Map<string, string | true>,
): TextToImageOptions["request"] {
  const request: TextToImageOptions["request"] = { prompt };
  const negative = requireString(flags, "negative");
  if (negative !== undefined) request.negative_prompt = negative;
  const n = flagInt(flags, "n");
  if (n !== undefined) {
    if (n < 1 || !Number.isSafeInteger(n)) {
      throw new ArgError(`--n must be a positive integer, got ${n}`);
    }
    request.n = n;
  }
  const aspect = requireString(flags, "aspect");
  if (aspect !== undefined) request.aspect_ratio = aspect;
  const size = requireString(flags, "size");
  if (size !== undefined) request.size = size;
  const quality = requireString(flags, "quality");
  if (quality !== undefined) request.quality = quality;
  const seed = flagInt(flags, "seed");
  if (seed !== undefined) {
    if (seed < 0 || !Number.isSafeInteger(seed)) {
      throw new ArgError(`--seed must be a non-negative integer, got ${seed}`);
    }
    request.seed = seed;
  }
  const mime = formatToMime(requireString(flags, "format"));
  if (mime) request.output = { media_type: mime };
  return request;
}

export async function run(argv: string[]): Promise<never> {
  // ── 1. 解析参数 ────────────────────────────────────────────────────────
  const parsed = parseArgvOrExit(TOOL, HELP, argv);
  if (parsed.positional.length < 1) {
    emitAndExit(
      errorResult(TOOL, `${TOOL} => arg_error`, HELP, {
        error: "missing positional arguments",
      }),
      EXIT_ARG_ERROR,
    );
  }
  const [prompt, outputPath] = parsed.positional;

  // ── 2. 构造 canonical helper request ──────────────────────────────────
  // 字段名 (prompt / negative_prompt / aspect_ratio / size / quality / seed /
  // n / output.media_type) 来自 aicc_api设计.md image capability 那一节。
  // 文生图的尺寸在顶层 size，图生图在 output.size。每个 method 的可选字段需要查 doc。
  let request: TextToImageOptions["request"];
  try {
    request = buildRequest(prompt, parsed.flags);
  } catch (err) {
    if (err instanceof ArgError) bailArgError(TOOL, err);
    throw err;
  }

  // ── 3. 拿到 BuckyOS 运行时 ────────────────────────────────────────────
  let runtime;
  try {
    runtime = await initRuntime();
  } catch (err) {
    bailRuntimeError(TOOL, err);
  }

  // ── 4. 调用 AICC ─────────────────────────────────────────────────────
  // callAicc 会:
  //   • 用 logical_model / policy 和图像业务字段构造 helper request
  //   • 一次性走 aicc.<method> RPC，拿到 succeeded / running / failed
  //   • 如果是 running，按返回的 TaskMgr task_id 直接轮询到终态
  let call;
  try {
    call = await textToImage(runtime, {
      model: parsed.common.model ?? DEFAULT_LOGICAL_MODEL,
      request,
      ...commonPolicyOptions(parsed.common),
    });
  } catch (err) {
    bailAiccError(TOOL, METHOD, err);
  }
  if (call.status === "failed" || !call.summary) {
    bailAiccFailed(TOOL, METHOD, call.taskId, describeFailure(call));
  }

  // ── 5. 把产物交到 Agent 的 artifacts 桶 ───────────────────────────────
  // pickArtifact: 按 mime 前缀（"image/" / "audio/" / "video/"）筛，没命中
  // 就返回第一个 artifact。
  // deliverArtifact: 结果一律进本 Agent 的 artifacts 桶（返回 obj://bucket/...）:
  //   - AICC 已存进它的 outputs 桶 → bucket.copy，不再上传字节
  //   - 其他（url / base64 / 无桶引用的 named_object）→ 读出字节后上传
  // 只有给了 outputPath 才另写一份本地文件（本地工具要路径时的降级）。
  const artifact = pickArtifact(call.summary, "image");
  if (!artifact) bailNoArtifact(TOOL, METHOD, call.taskId);
  // deno-lint-ignore no-explicit-any
  const ndmProxy = (ndm_proxy as any).createNdmProxyClient();
  let saved;
  try {
    saved = await deliverArtifact(runtime, call.summary, artifact, ndmProxy, {
      tool: TOOL,
      path: outputPath,
      defaultMime: "image/png",
    });
  } catch (err) {
    bailIoError(TOOL, call.taskId, err);
  }

  // ── 6. emit AgentToolResult ───────────────────────────────────────────
  emitAndExit(
    successResult(TOOL, `${TOOL} => done`, deliveredSummary(TOOL, [saved]), {
      method: METHOD,
      capability: "image",
      task_id: call.taskId,
      files: [saved],
    }),
    EXIT_SUCCESS,
  );
}

if (import.meta.main) {
  await run(Deno.args);
}
