/* A Block as the content of a front-end macro's dialog: an HTML control the user chose or made. It gets the dialog's
 * fields and values (`aiws.on('dialog', …)`) and answers with the values, or null to cancel. For this it runs as an
 * instance of its own that only collects: it reads what its Block binds, and it cannot write, start anything or open
 * other windows. The host checks the answer and asks again, with the errors, until it fits. */

import { useEffect, useRef, useState } from 'react'
import type { Json, UiDialogSpec } from '../../api/types'
import { describeError } from '../../api/session'
import { perWorkspace } from '../../state/emitter'
import { useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { useBlockContext } from '../blocks/useBlockContext'
import { makeBridge } from '../extensions/bridge'
import { HtmlRuntime, type HostBridge } from '../extensions/htmlRuntime'
import { usePhone } from '../shell/shellContext'
import { answerOf, recordId } from './contract'
import type { UiRecord } from './reader'

/** The code this person let run as a dialog, for as long as the page is open: changed code asks again. */
const allowedOf = perWorkspace(() => new Set<string>())

function collecting(full: HostBridge, refusal: string): HostBridge {
  const refuse = () => Promise.reject(new Error(refusal))
  const allowed: Partial<HostBridge> = { input: full.input, asset: full.asset, watch: full.watch, mediaUrl: full.mediaUrl, context: () => ({ ...(full.context() as Record<string, Json>), role: 'dialog' }), notify: () => undefined }
  return new Proxy(allowed as HostBridge, { get: (target, key) => Object.hasOwn(target, key) ? target[key as keyof HostBridge] : typeof full[key as keyof HostBridge] === 'function' ? refuse : undefined })
}

export function BlockDialog({ cellId, name, spec, initial, choices, working, onAnswer, onCancel }: {
  cellId: string; name: string; spec: UiDialogSpec; initial: Record<string, Json>; choices: Record<string, UiRecord[]>; working: boolean; onAnswer: (values: Record<string, Json>) => void; onCancel: () => void
}) {
  const store = useStore()
  const phone = usePhone()
  const { t } = useAiwsText()
  const { context, resolution, error } = useBlockContext({ cellId, mode: 'view', view: 'canvas' })
  const definition = context?.documentDefinition
  const html = resolution?.ok && definition?.kind === 'html' ? definition.html : undefined
  const htmlKey = html ? JSON.stringify(html) : ''
  const [, setAllowed] = useState(0)
  const [failure, setFailure] = useState<string | null>(null)
  const host = useRef<HTMLDivElement>(null)
  const answer = useRef({ onAnswer, onCancel })
  useEffect(() => { answer.current = { onAnswer, onCancel } })
  const run = Boolean(htmlKey) && (Boolean(definition?.trusted) || allowedOf(store).has(htmlKey))
  useEffect(() => {
    const cell = store.outline.get(cellId)
    if (!run || !host.current || !context || !cell) return
    const ending = new AbortController()
    const bridge = makeBridge(store, { cell, payload: context.payload, keyRevs: context.keyRevs, source: context.source, mode: 'view', interactive: false, alive: () => !ending.signal.aborted })
    const runtime = new HtmlRuntime(JSON.parse(htmlKey) as { html: string }, collecting(bridge, t('aiworkspace.uimacro.dialog.collectOnly')))
    const fail = (e: unknown) => { if (!ending.signal.aborted) setFailure(e instanceof Error ? describeError(e) : String(e)) }
    runtime.onCrash = (message) => fail(new Error(message))
    const ask = async () => {
      await runtime.mount(host.current!, undefined, phone)
      let values = initial
      let errors: Record<string, string> = {}
      for (;;) {
        const given = await runtime.request('dialog', { name, title: spec.title ?? null, fields: spec.fields, values, choices, errors } as unknown as Json, Infinity, ending.signal)
        if (ending.signal.aborted) return
        if (given === null || given === undefined) { answer.current.onCancel(); return }
        if (typeof given !== 'object' || Array.isArray(given)) throw new Error(t('aiworkspace.uimacro.dialog.answer'))
        const extra = Object.keys(given).find((key) => !spec.fields.some((field) => field.name === key))
        if (extra) throw new Error(t('aiworkspace.uimacro.error.noField', { dialog: spec.title ?? name, field: extra }))
        const asked: Record<string, Json | undefined> = { ...given }
        for (const field of spec.fields) {
          if (field.readonly || (field.type === 'record' && !choices[field.name])) asked[field.name] = initial[field.name]
          else if (field.type === 'record') asked[field.name] = choices[field.name].find((one) => one.record_id === recordId('record', given[field.name] ?? '')) as Json | undefined
        }
        const checked = answerOf(spec.fields, asked, t('aiworkspace.uimacro.value.empty'))
        if (Object.keys(checked.problems).length === 0) { answer.current.onAnswer(checked.values); return }
        values = checked.values
        errors = checked.problems
      }
    }
    void ask().catch(fail)
    return () => { ending.abort(new DOMException('closed', 'AbortError')); runtime.dispose() }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- one instance per question; the window is keyed by its round
  }, [store, cellId, htmlKey, run])
  if (error || (resolution && !resolution.ok) || (context && !html)) return <div className="aiws-error" role="alert">{t('aiworkspace.uimacro.dialog.unusable')}</div>
  if (failure) return <div className="aiws-error" role="alert" data-testid="aiws-ui-dialog-failed">{t('aiworkspace.extension.html.failed', { error: failure })}</div>
  if (!context) return <div className="aiws-muted">{t('aiworkspace.blocks.loading')}</div>
  if (!run) {
    return (
      <div className="aiws-html-untrusted" role="alertdialog">
        <p>{t('aiworkspace.extension.html.untrusted')}</p>
        <button type="button" data-testid="aiws-ui-dialog-run" onClick={() => { allowedOf(store).add(htmlKey); setAllowed((n) => n + 1) }}>{t('aiworkspace.extension.html.runUntrusted')}</button>
      </div>
    )
  }
  return <div ref={host} className="aiws-ui-block" data-testid="aiws-ui-block" data-cell={cellId} inert={working} style={{ height: Math.max(200, context.size.h) }} />
}
