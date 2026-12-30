import { errorCodeText } from '../../api/session'
import type { CommitOutcome } from '../../api/types'

/** Why a Commit was refused, in the user's words where there are any. */
export function reasonOf(outcome: CommitOutcome): string {
  const refused = outcome as { code?: string; errors?: { data?: unknown }[]; status: string }
  return errorCodeText(refused.code, refused.errors?.[0]?.data as Record<string, unknown> | undefined) ?? refused.code ?? refused.status
}
