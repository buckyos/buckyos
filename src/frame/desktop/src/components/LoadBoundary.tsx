/* A part of the page that did not load or that threw shows this in its own place; the rest of the Desktop stays
 * (#946). The usual reason is an upgrade: a page of the old build asks for a chunk the server no longer has. */
import { Component, useEffect, useState, type ErrorInfo, type ReactNode } from 'react'
import { useI18n } from '../i18n/provider'
import { desktopUIStore } from '../models/DesktopUIDataModel'
import { LoadingOrb } from './LoadingOrb'

const CHECK_TIMEOUT_MS = 5000

/** Whether the server has another build than this page's: the page it serves starts from another entry script. */
async function anotherBuildDeployed(): Promise<boolean> {
  const entry = document.querySelector<HTMLScriptElement>('script[type="module"][src]')
  if (!entry) return false
  const response = await fetch('/', { cache: 'no-store', signal: AbortSignal.timeout(CHECK_TIMEOUT_MS) })
  return response.ok && !(await response.text()).includes(new URL(entry.src).pathname)
}

async function reloadPage() {
  if (await desktopUIStore.mayCloseAll('shell')) window.location.reload()
}

export function LoadFailure({ onRetry, onClose }: { onRetry?: () => void; onClose?: () => void }) {
  const { t } = useI18n()
  const [updated, setUpdated] = useState<boolean | null>(null)
  useEffect(() => {
    let live = true
    void anotherBuildDeployed().catch(() => false).then((value) => { if (live) setUpdated(value) })
    return () => { live = false }
  }, [])
  if (updated === null) {
    return (
      <div aria-busy="true" className="flex h-full min-h-[160px] w-full items-center justify-center">
        <LoadingOrb size={44} />
      </div>
    )
  }
  return (
    <div role="alert" data-testid="load-failure" data-reason={updated ? 'updated' : 'failed'} className="flex h-full min-h-[160px] w-full flex-col items-center justify-center gap-2 p-6 text-center text-sm" style={{ color: 'var(--cp-muted)' }}>
      <p>{t(updated ? 'loadFailure.updated' : 'loadFailure.failed')}</p>
      <div className="flex flex-wrap items-center justify-center gap-2">
        {onRetry && !updated && <button type="button" className="min-h-11 px-3 underline" style={{ color: 'var(--cp-text)' }} onClick={onRetry}>{t('common.retry')}</button>}
        <button type="button" className="min-h-11 px-3 underline" style={{ color: 'var(--cp-text)' }} onClick={() => void reloadPage()}>{t('loadFailure.reload')}</button>
        {onClose && <button type="button" className="min-h-11 px-3 underline" style={{ color: 'var(--cp-text)' }} onClick={onClose}>{t('common.close')}</button>}
      </div>
    </div>
  )
}

interface LoadBoundaryProps {
  children: ReactNode
  /** Asks for the content's module again (`renewableLazy`), before the content is shown again. */
  renew?: () => void
  /** For content without a window or page of its own to close. */
  onClose?: () => void
  /** Where the failure shows, when the content brings its own surface. */
  frame?: (failure: ReactNode) => ReactNode
}

export class LoadBoundary extends Component<LoadBoundaryProps, { failed: boolean }> {
  state = { failed: false }
  static getDerivedStateFromError() { return { failed: true } }
  componentDidCatch(error: Error, info: ErrorInfo) { console.error('[desktop] content failed', error, info.componentStack) }

  retry = () => {
    // a style sheet that did not load stays in the document, and the module loader takes it for a loaded one
    for (const link of document.querySelectorAll<HTMLLinkElement>('link[rel="stylesheet"]')) if (!link.sheet) link.remove()
    this.props.renew?.()
    this.setState({ failed: false })
  }

  render() {
    if (!this.state.failed) return this.props.children
    const failure = <LoadFailure onRetry={this.retry} onClose={this.props.onClose} />
    return this.props.frame ? this.props.frame(failure) : failure
  }
}
