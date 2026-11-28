import { useEffect, useState } from 'react'
import { Check, Copy } from 'lucide-react'
import { useI18n } from '../../../../i18n/provider'
import { copyText } from '../../../settings/components/shared/format'
import { buttonStyle, fieldStyle } from '../policy/policy-labels'

/** A labelled value with a copy button (API keys, base URLs, DIDs). */
export function CopyValue({ label, value, testId }: { label: string; value: string; testId?: string }) {
  const { t } = useI18n()
  const [state, setState] = useState<'idle' | 'copied' | 'failed'>('idle')
  useEffect(() => {
    if (state === 'idle') return
    const timer = window.setTimeout(() => setState('idle'), 2000)
    return () => window.clearTimeout(timer)
  }, [state])
  return (
    <div className="flex min-w-0 flex-col gap-1" data-testid={testId}>
      <span className="text-xs" style={{ color: 'var(--cp-muted)' }}>{label}</span>
      <div className="flex min-w-0 items-center gap-2">
        <code data-testid={testId ? `${testId}-value` : undefined} className="min-w-0 flex-1 break-all rounded-lg px-3 py-2 text-xs" style={{ ...fieldStyle, background: 'var(--cp-bg)' }}>{value}</code>
        <button
          type="button"
          onClick={() => void copyText(value).then((ok) => setState(ok ? 'copied' : 'failed'))}
          aria-label={`${t('aiCenter.copy.copy', 'Copy')}: ${label}`}
          className="inline-flex min-h-10 shrink-0 items-center gap-1 rounded-lg px-3 text-xs"
          style={buttonStyle.secondary}
        >
          {state === 'copied' ? <Check size={14} /> : <Copy size={14} />}
          {state === 'copied' ? t('aiCenter.copy.copied', 'Copied') : state === 'failed' ? t('aiCenter.copy.failed', 'Copy failed') : t('aiCenter.copy.copy', 'Copy')}
        </button>
      </div>
    </div>
  )
}
