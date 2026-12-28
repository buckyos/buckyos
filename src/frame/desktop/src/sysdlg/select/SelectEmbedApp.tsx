import { useEffect, useSyncExternalStore } from 'react'
import { SelectEmbedHost, type SelectEmbedInit } from 'buckyos/app-frame'
import { acceptEmbedder } from '../../components/conversation/embed/origin'
import { I18nProvider, useI18n } from '../../i18n/provider'
import { PrototypeThemeProvider } from '../../theme/provider'
import { matchSupportedLocale } from '../../models/ui'
import type { SystemDialogCaller } from '../caller'
import { EmbedDialogFrame, EmbedOnlyNotice, embedCaller } from '../embed'
import { SelectDialog } from './SelectDialog'
import { parseSelectDialogParams, type SelectDialogInput } from './schemas'

// One request per document: the App creates the page for a single pick and removes it afterwards.
let view: { init: SelectEmbedInit; input: SelectDialogInput; caller: SystemDialogCaller } | null = null
const listeners = new Set<() => void>()
const host = new SelectEmbedHost({
  accept: acceptEmbedder,
  onInit: init => {
    // The embedding App is untrusted input: its parameters go through the same schema as every other caller's.
    let input: SelectDialogInput
    try { input = parseSelectDialogParams(init.params) }
    catch { host.error('invalid_params'); return }
    const show = (caller: SystemDialogCaller) => { view = { init, input, caller }; listeners.forEach(fn => fn()) }
    const site = new URL(host.parentOrigin!).host
    if (!input.grant) return show({ id: site, name: site })
    void embedCaller(host.parentOrigin!).then(caller => { if (caller.app) show(caller); else host.error('unsupported') })
  },
})
const subscribe = (fn: () => void) => { listeners.add(fn); return () => { listeners.delete(fn) } }

function Panel({ input, caller }: { input: SelectDialogInput; caller: SystemDialogCaller }) {
  const { t } = useI18n()
  const compact = useSyncExternalStore(
    fn => { const query = window.matchMedia('(max-width: 640px)'); query.addEventListener('change', fn); return () => query.removeEventListener('change', fn) },
    () => window.matchMedia('(max-width: 640px)').matches)
  return (
    <EmbedDialogFrame name="select" title={input.title ?? t(`sysdlg.select.title.${input.mode}`)} caller={caller} compact={compact} onClose={() => host.result({ action: 'cancelled' })}>
      <SelectDialog input={input} caller={caller} compact={compact} onDone={result => host.result(result)} />
    </EmbedDialogFrame>
  )
}

/**
 * The system file picker alone, for a standalone App tab to frame over itself (`buckyos.sysdlg-embed`): no Desktop
 * shell. It browses with this origin's own session; the App only receives what the user confirmed.
 */
export function SelectEmbedApp() {
  const current = useSyncExternalStore(subscribe, () => view)
  // The App's page shows through around the dialog.
  useEffect(() => { document.documentElement.style.background = 'transparent'; document.body.style.background = 'transparent' }, [])
  if (!host.parentOrigin) return <I18nProvider><EmbedOnlyNotice /></I18nProvider>
  if (!current) return null
  return (
    <PrototypeThemeProvider mode={current.init.theme}>
      <I18nProvider locale={matchSupportedLocale(current.init.locale) ?? 'en'}>
        <Panel input={current.input} caller={current.caller} />
      </I18nProvider>
    </PrototypeThemeProvider>
  )
}
