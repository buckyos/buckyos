/* The model of this browser's wish runs (浏览器优先 Q1, AI Native 第一期 §2.4, 余下任务 A): a stage's model loop and a
 * macro's `aiws.ai.complete` / `aiws.llm.map` call it with the user's own AICC session — the service calls no model.
 * The client is xllm's `AiccLlmClient` over the page's kRPC client (or, in development, the OpenAI-format endpoint of
 * the dev override), so a refusal arrives classified (`refused { code }`), never as text to match. `aiws.ai.image` /
 * `ai.video` call AICC the same way (`aiccCall`) and follow its tasks in the task manager (`aiccTask`). */

import { buckyos, getActiveSessionToken } from 'buckyos'
import { AiccLlmClient, LLMComputeException, providerErrorFromRpc, type AiMessage, type LlmClient } from 'buckyos/xllm'
import { OpenAiLlmClient } from 'buckyos/xllm/dev'
import type { InferAnswer, InferRequest } from '../../../../../aiworkspace/aiws/host.js'
import { toAiccRpcCallOptions } from '../../../api/aicc_rpc_options'
import { devModelEndpoint } from '../api/transport'
import { aiwsT } from '../i18n'

export type Infer = (req: InferRequest) => Promise<InferAnswer>

/** The run's sub-code of an AICC refusal (§7.4); one this does not know is `AI_UNAVAILABLE`, never a used-up quota. */
const REFUSALS: Record<string, string> = {
  quota_exhausted: 'AI_QUOTA_EXHAUSTED',
  credit_insufficient: 'AI_CREDIT_INSUFFICIENT',
  resource_not_permitted: 'AI_RESOURCE_NOT_PERMITTED',
  attribution_unavailable: 'AI_ATTRIBUTION_UNAVAILABLE',
  no_candidate_model: 'AI_NO_CANDIDATE_MODEL',
  unsupported_operation: 'AI_UNSUPPORTED_OPERATION',
  policy_denied: 'AI_POLICY_DENIED',
  credentials: 'AI_UNAVAILABLE',
}

/** The run's sub-code of a refusal a model loop stopped on (xllm names the refusal code as the error's kind). */
export function refusalCode(kind: string | undefined): string | undefined {
  return kind ? REFUSALS[kind] : undefined
}

/** An error carrying the run's sub-code when the AI service refused, else as it came. */
export function classified(error: unknown): Error & { code?: string } {
  if (error instanceof LLMComputeException && error.error.kind === 'provider') {
    const failure = error.error.failure
    if (typeof failure === 'object' && failure && 'refused' in failure) {
      const e = new Error(error.message) as Error & { code?: string }
      e.code = REFUSALS[failure.refused.code] ?? 'AI_UNAVAILABLE'
      return e
    }
  }
  return error instanceof Error ? error : new Error(String(error))
}

async function sessionToken(): Promise<string> {
  const account = await buckyos.getAccountInfo().catch(() => null)
  const token = account?.session_token || await getActiveSessionToken()
  if (!token) throw new Error(aiwsT('aiworkspace.wish.error.noSession'))
  return token
}

/** The page's AICC client in the shape `AiccLlmClient` reads: the user's session pays. */
function aiccClient() {
  const call = async (method: string, params: unknown) => {
    try {
      return await buckyos.getServiceRpcClient('aicc').call(method, params as never, toAiccRpcCallOptions(await sessionToken()))
    } catch (error) {
      throw providerErrorFromRpc(`aicc ${method} failed`, error)
    }
  }
  return { chatCompletionsCreate: (r: unknown) => call('chat.completions.create', r), helperLlmChat: (r: unknown) => call('helper.llm_chat', r) }
}

/** One AICC call of a macro's generated picture or clip, paid by the user's session; a refusal carries its sub-code. */
export async function aiccCall(method: string, params: Record<string, unknown>): Promise<unknown> {
  try {
    return await buckyos.getServiceRpcClient('aicc').call(method, params as never, toAiccRpcCallOptions(await sessionToken()))
  } catch (error) {
    throw classified(providerErrorFromRpc(`aicc ${method} failed`, error))
  }
}

/** The task manager's record of an AICC task the user started. */
export async function aiccTask(id: string): Promise<unknown> {
  return buckyos.getServiceRpcClient('task-manager').call('get_task', { task_id: id } as never, toAiccRpcCallOptions(await sessionToken()))
}

/** The model client of this browser: AICC with the user's session, or the dev override's endpoint. */
export function stageLlm(): LlmClient {
  const dev = devModelEndpoint()
  if (dev) return new OpenAiLlmClient({ baseUrl: dev.baseUrl, apiKey: dev.apiKey ?? 'dev' })
  return new AiccLlmClient(aiccClient() as unknown as ConstructorParameters<typeof AiccLlmClient>[0])
}

function textOf(message: AiMessage): string {
  return message.content.map((c) => (c.type === 'text' ? c.text : '')).join('')
}

export function createInfer(signal?: AbortSignal): Infer {
  const client = stageLlm()
  return async (req) => {
    try {
      const r = await client.infer({
        messages: req.messages.map((m) => ({ role: m.role, content: [{ type: 'text', text: m.text }] })),
        model_alias: req.model, fallbacks: [], temperature: 0, max_completion_tokens: req.max_tokens,
        force_json: req.schema !== null, ...(req.schema !== null ? { json_schema: req.schema as never } : {}),
        disable_capabilities: [], tool_specs: [], allow_tool_calls: false, signal: signal ?? new AbortController().signal,
      })
      // both clients name the model that answered in `extra.model` (AICC: its route's final model)
      const model = (r.extra as { model?: unknown } | undefined)?.model
      return { text: textOf(r.message), tokens: r.usage?.output_tokens, input_tokens: r.usage?.input_tokens, model: typeof model === 'string' && model ? model : undefined }
    } catch (error) {
      throw classified(error)
    }
  }
}
