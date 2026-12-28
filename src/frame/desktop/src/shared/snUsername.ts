export function snUsernameFormatError(name: string) {
  if (!name) return 'format_hint'
  if (/[A-Z]/.test(name)) return 'lowercase'
  if (/[^a-z0-9-]/.test(name)) return 'characters'
  if (!/^[a-z]/.test(name)) return 'start'
  if (name.endsWith('-')) return 'end'
  return null
}

export function snUsernameRejection(code: string, message: string) {
  if (code === 'already_exists' || code === 'username_already_exists') return 'taken'
  if (code === 'bns_name_already_exists') return 'bns_taken'
  if (code !== 'invalid_username') return null
  if (message === 'username is reserved by server') return 'reserved'
  return 'unavailable'
}

type CheckUsername = (name: string) => Promise<{
  valid: boolean
  reason: string
  message: string
  normalized_name: string
}>

export type SnUsernameResult = NonNullable<ReturnType<typeof snUsernameRejection>> | 'ok' | 'check_failed' | 'check_timeout'
export type SnUsernameAvailability = { name: string, result: SnUsernameResult }

export function snUsernameField(name: string, availability: SnUsernameAvailability | null) {
  const result = availability?.name === name ? availability.result : null
  const status = snUsernameFormatError(name) ?? result ?? 'checking'
  const checking = status === 'checking'
  const canRetry = status === 'check_failed' || status === 'check_timeout'
  return { status, checking, canRetry, invalid: !checking && status !== 'format_hint' && status !== 'ok' }
}

export async function checkRegistrationUsername(name: string, check: CheckUsername): Promise<SnUsernameResult> {
  try {
    const result = await check(name)
    if (result.valid === false) return snUsernameRejection(result.reason, result.message) ?? 'unavailable'
    return result.valid === true && result.normalized_name === name ? 'ok' : 'check_failed'
  } catch (error) {
    const failure = error as { codeName?: string, detail?: string, message?: string } | null
    if (failure?.codeName === 'sn_check_timeout') return 'check_timeout'
    return snUsernameRejection(failure?.codeName ?? '', failure?.detail ?? failure?.message ?? '') ?? 'check_failed'
  }
}

export function scheduleSnUsernameCheck(
  name: string,
  delay: number,
  check: CheckUsername,
  done: (availability: SnUsernameAvailability) => void,
) {
  let cancelled = false
  const timer = setTimeout(async () => {
    const result = await checkRegistrationUsername(name, check)
    if (!cancelled) done({ name, result })
  }, delay)
  return () => {
    cancelled = true
    clearTimeout(timer)
  }
}
