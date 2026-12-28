import { useEffect, useSyncExternalStore } from 'react'
import { SelectEmbedHost, type SelectEmbedInit } from 'buckyos/app-frame'
import { acceptEmbedder } from '../../components/conversation/embed/origin'
import { I18nProvider, useI18n } from '../../i18n/provider'
import { matchSupportedLocale } from '../../models/ui'
import { PrototypeThemeProvider } from '../../theme/provider'
import type { SystemDialogCaller } from '../caller'
import { EmbedDialogFrame, EmbedOnlyNotice, embedCaller } from '../embed'
import { ShareDialog, type ShareDialogParams, type ShareDialogResult } from '../ShareDialog'
import { appShareResult, readAppShareParams } from './app'

// The protocol is the file picker's (`buckyos.sysdlg-embed`): one request per document, the result crosses back once.
let view: { init: SelectEmbedInit; params: ShareDialogParams; caller: SystemDialogCaller } | null = null
let made: ShareDialogResult | undefined
const listeners = new Set<() => void>()
const host = new SelectEmbedHost({
  accept: acceptEmbedder,
  onInit: init => {
    const params = readAppShareParams(init.params)
    if (!params) { host.error('invalid_params'); return }
    void embedCaller(host.parentOrigin!).then(caller => {
      view = { init, params, caller }
      listeners.forEach(fn => fn())
    })
  },
})
const subscribe = (fn: () => void) => { listeners.add(fn); return () => { listeners.delete(fn) } }
const answer = (result?: ShareDialogResult) => host.result(appShareResult(result))

function Panel({ params, caller }: { params: ShareDialogParams; caller: SystemDialogCaller }) {
  const { t } = useI18n()
  return (
    <EmbedDialogFrame name="share" title={t('share.dialog.title', 'Share')} caller={caller} compact={false} width="max-w-md" onClose={() => answer(made)}>
      <ShareDialog params={params} caller={caller} shell={false} onMade={result => { made = result }} onDone={result => answer(result.action === 'close' ? made : result)} />
    </EmbedDialogFrame>
  )
}

/**
 * The system share dialog alone, for a standalone App tab to frame over itself: no Desktop shell, this origin's own
 * session. The App learns that a link was made or the content was handed over, never to whom.
 */
export function ShareEmbedApp() {
  const current = useSyncExternalStore(subscribe, () => view)
  useEffect(() => { document.documentElement.style.background = 'transparent'; document.body.style.background = 'transparent' }, [])
  if (!host.parentOrigin) return <I18nProvider><EmbedOnlyNotice /></I18nProvider>
  if (!current) return null
  return (
    <PrototypeThemeProvider mode={current.init.theme}>
      <I18nProvider locale={matchSupportedLocale(current.init.locale) ?? 'en'}>
        <Panel params={current.params} caller={current.caller} />
      </I18nProvider>
    </PrototypeThemeProvider>
  )
}
