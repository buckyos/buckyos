/* eslint-disable react-refresh/only-export-components */
/** What the system dialog pages an App frames over itself (`buckyos.sysdlg-embed`) have in common. */
import type { ReactNode } from 'react'
import { X } from 'lucide-react'
import { installedAppAt } from '../app/standalone/host'
import { useI18n } from '../i18n/provider'
import { appTitleNow } from '../presentation/appText'
import type { SystemDialogCaller } from './caller'
import '../components/preview/files.css'

/** The App of the framing page, by the site it is served from: the page's word for it would prove nothing. */
export async function embedCaller(origin: string): Promise<SystemDialogCaller> {
  const site = new URL(origin).host
  const app = await installedAppAt(origin).catch(() => undefined)
  return { id: app?.appInstanceId ?? site, name: app ? appTitleNow(app) : site, app: app?.appInstanceId }
}

export function EmbedOnlyNotice() {
  const { t } = useI18n()
  return <p role="alert" className="p-6 text-sm">{t('sysdlg.select.embedOnly')}</p>
}

export function EmbedDialogFrame({ name, title, caller, compact, width = 'max-w-3xl', onClose, children }: {
  name: 'select' | 'share'
  title: string
  caller: SystemDialogCaller
  compact: boolean
  width?: string
  onClose: () => void
  children: ReactNode
}) {
  const { t } = useI18n()
  return (
    <div className={`flex h-[100dvh] w-full justify-center p-3 sm:p-4 ${compact ? 'items-end' : 'items-center'}`} data-testid={`${name}-embed`}>
      <section role="dialog" aria-modal="true" aria-label={title}
        className={`files-ui flex max-h-full w-full ${width} flex-col overflow-hidden rounded-[16px] border border-[color:var(--cp-border)] bg-[color:var(--cp-surface-opaque,var(--cp-surface))] shadow-[var(--cp-panel-shadow)]`}>
        <header className="relative border-b border-[color:var(--files-hairline)] px-5 pb-4 pt-5 pr-14">
          <button type="button" data-testid={`${name}-close`} aria-label={t('common.close', 'Close')} onClick={onClose}
            className="files-icon-btn absolute right-3 top-3">
            <X size={16} />
          </button>
          <h2 className="text-lg font-medium text-[color:var(--cp-text)]">{title}</h2>
          <p className="mt-1 text-[13px] leading-5 text-[color:var(--cp-muted)]">{t('sysdlg.select.requestedBy', 'Requested by {{name}}', { name: caller.name ?? '' })}</p>
        </header>
        <div className="min-h-0 flex-1 overflow-y-auto px-5 py-5">{children}</div>
      </section>
    </div>
  )
}
