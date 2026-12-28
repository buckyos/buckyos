import { Button, IconButton } from '@mui/material'
import { X } from 'lucide-react'
import { useState } from 'react'
import { copyText } from '../components/delivery'
import { useI18n } from '../i18n/provider'
import type { DesktopLoadFailure } from '../models/DesktopUIDataModel'

interface DesktopLoadErrorProps {
  failure: DesktopLoadFailure | null
  onRetry: () => Promise<void>
  refreshing?: boolean
}

function CopyDiagnostics({ text }: { text: string }) {
  const { t } = useI18n()
  const [result, setResult] = useState<'copied' | 'failed'>()
  return (
    <>
      {result === 'failed' && (
        <p role="status" className="w-full text-sm text-[color:var(--cp-danger)]">{t('messagehub.message.copyFailed')}</p>
      )}
      <Button
        data-testid="desktop-copy-diagnostics"
        size="small"
        variant="text"
        onClick={() => void copyText(text).then(() => setResult('copied'), () => setResult('failed'))}
      >
        {t(result === 'copied' ? 'common.copied' : 'states.copyDiagnostics')}
      </Button>
    </>
  )
}

export function DesktopLoadError({ failure, onRetry, refreshing = false }: DesktopLoadErrorProps) {
  const { t } = useI18n()
  const [busy, setBusy] = useState(false)
  const [dismissed, setDismissed] = useState(false)
  if (dismissed) return null
  const diagnostics = failure && `stage=${failure.stage}\ncode=${failure.code}\ntime=${failure.time}`
  const reason = failure?.stage === 'apps.list' ? t('states.appListUnavailable')
    : failure?.stage === 'session' ? t('states.sessionUnavailable') : null
  return (
    <div
      data-testid="desktop-load-error"
      data-refreshing={refreshing}
      className={refreshing
        ? 'absolute right-[calc(var(--sar)+0.75rem)] top-[calc(var(--sat)+3.5rem)] z-[1001] w-[min(24rem,100%-var(--sal)-var(--sar)-1.5rem)]'
        : 'absolute inset-0 flex items-center justify-center bg-[color:var(--cp-bg)] p-3'}
    >
      <div className={refreshing
        ? 'shell-panel max-h-[calc(100dvh-var(--sat)-var(--sab)-4.25rem)] overflow-y-auto px-4 py-3 text-sm'
        : 'shell-panel max-h-full max-w-lg overflow-y-auto p-8 text-center'}>
        {refreshing && (
          <IconButton size="small" className="!absolute end-2 top-2" aria-label={t('common.close')} onClick={() => setDismissed(true)}>
            <X className="size-4" />
          </IconButton>
        )}
        <div role="alert">
          <p className={refreshing ? 'pe-7 font-semibold' : 'text-xl font-medium'}>
            {t(refreshing ? 'states.refreshErrorTitle' : 'states.errorTitle')}
          </p>
          <div className={refreshing ? 'text-[color:var(--cp-muted)]' : 'mt-2 text-sm leading-6 text-[color:var(--cp-muted)]'}>
            {reason && <p>{reason}</p>}
            <p>{t(refreshing ? 'states.refreshErrorBody' : 'states.errorBody')}</p>
          </div>
        </div>
        {diagnostics && (
          <pre
            dir="ltr"
            data-testid="desktop-load-diagnostics"
            className="mt-2 select-all whitespace-pre-wrap text-left text-xs leading-5 text-[color:var(--cp-muted)] [overflow-wrap:anywhere]"
          >{diagnostics}</pre>
        )}
        <div className={refreshing ? 'mt-2 flex flex-wrap justify-end gap-2' : 'mt-6 flex flex-wrap justify-center gap-2'}>
          {diagnostics && <CopyDiagnostics text={diagnostics} />}
          <Button
            data-testid="desktop-load-retry"
            size={refreshing ? 'small' : 'medium'}
            disabled={busy}
            onMouseDown={refreshing ? event => event.preventDefault() : undefined}
            onClick={() => {
              setBusy(true)
              void onRetry().finally(() => setBusy(false))
            }}
          >
            {t(busy ? 'states.loading' : 'common.retry')}
          </Button>
        </div>
      </div>
    </div>
  )
}
