import { createElement, useCallback, useEffect, useEffectEvent, useId, useMemo, useRef, useState } from 'react'
import { cardRoles, type CardFields } from '@controls/cards'
import { cardInput, cardProgram, rendererRoles, validateCardNode, type CardArtifact, type CardNode, type CardProgram } from '@controls/cardRenderer'
import type { BlockDefRead, FieldDef, QueryRow } from '../../api/types'
import { useEntity, useLoad, useStore, useVersion } from '../../state/hooks'
import { useAclRev } from '../permissions/aclData'
import type { CardRequest, CardResult } from './card.worker'
import { cardStyles } from './cardStyles'

export type RenderedCard = { node: CardNode; roles: Record<string, FieldDef>; scope: string }
type Answer = { artifact?: CardArtifact; results?: CardResult[]; error?: string; ready?: boolean }
type Task = { request: CardRequest; done: (answer: Answer) => void }

function cardRunner() {
  const worker = new Worker(new URL('./card.worker.ts', import.meta.url), { type: 'module', name: 'aiws-card' })
  let running: Task | undefined
  let pending: Task | undefined
  let ready = false
  let failed = ''
  let cold = true
  let timer = setTimeout(() => fail('Worker startup timed out'), 8000)
  function stop() {
    clearTimeout(timer)
    worker.terminate()
  }
  function fail(error: string) {
    failed = error
    stop()
    running?.done({ error })
    pending?.done({ error })
    running = pending = undefined
  }
  function pump() {
    if (!ready || running || !pending) return
    running = pending
    pending = undefined
    timer = setTimeout(() => fail('render.jsx · timed out'), cold ? 8000 : 1500)
    worker.postMessage(running.request)
  }
  worker.onerror = () => fail('Card worker unavailable')
  worker.onmessageerror = () => fail('Invalid worker message')
  worker.onmessage = ({ data }: MessageEvent<Answer>) => {
    clearTimeout(timer)
    if (data.ready) ready = true
    else {
      cold = false
      running?.done(data)
      running = undefined
    }
    pump()
  }
  return {
    stop,
    get failed() { return !!failed },
    run(task: Task) {
      if (failed) task.done({ error: failed })
      else { pending = task; pump() }
    },
  }
}

function useRendererDefinition(id?: string) {
  const store = useStore()
  const entity = useEntity(id ?? '')
  const acl = useAclRev()
  const version = useVersion('e:' + (id ?? ''))
  const readable = entity && !entity.deleted && entity.type_id === 'buckyos.block-def' && entity.capabilities.includes('read')
  const key = JSON.stringify([store.session.workspaceId, id, acl, version, entity?.content_rev])
  const load = useCallback(async () => {
    if (!id || !readable) return null
    const def = await store.readBatched<BlockDefRead>(id)
    if (def.deleted || !def.capabilities.includes('read') || def.type_id !== 'buckyos.block-def') throw new Error('Card unavailable')
    return { key, program: cardProgram(def.content.payload) }
  }, [store, key, id, readable])
  const { data, error } = useLoad(load)
  return { program: readable && data?.key === key && !error ? data.program : undefined, key,
    error: !id ? null : !readable ? 'Card unavailable' : error }
}

type Batch = { artifact?: CardArtifact; key: string; entries: Map<string, CardResult>; error?: string }

export function useCardRenderer(card: CardFields<FieldDef> | null, visible: readonly FieldDef[], rows: readonly QueryRow[],
  folded?: (row: QueryRow) => boolean, preview?: CardProgram) {
  const ref = card?.mode === 'summary' ? card.renderer : undefined
  const def = useRendererDefinition(preview ? undefined : ref?.entity_id)
  const program = ref ? preview ?? def.program : undefined
  const scope = 'r' + useId().replace(/[^a-zA-Z0-9_-]/g, '')
  const compiled = useMemo(() => {
    if (!program) return
    try {
      return { css: cardStyles(program.css, scope), names: [...cardRoles, ...Object.keys(program.roles)] }
    } catch (e) { return { error: String(e) } }
  }, [program, scope])
  let roles: Record<string, FieldDef> | undefined
  let error = compiled?.error ?? def.error
  if (program && card && !error) {
    try { roles = rendererRoles(card, visible, program.roles) } catch (e) { error = String(e) }
  }
  const active = !!roles && !!compiled?.names
  const key = active ? JSON.stringify([def.key, ref, preview, Object.entries(roles!).map(([k, f]) => [k, f.field_id, f.type])]) : ''
  const ids: string[] = []
  const inputs: string[] = []
  if (roles) for (const row of rows) {
    const input = JSON.stringify(cardInput(roles, row, !!folded?.(row)))
    inputs.push(input.length > 65536 ? '' : input)
    ids.push(JSON.stringify([row.record_id, row.rev, inputs.at(-1)]))
  }
  const request = ids.join('\n')
  const runner = useRef<ReturnType<typeof cardRunner> | null>(null)
  const [batch, setBatch] = useState<Batch>()
  const snapshot = useEffectEvent(() => ({ ids, inputs, previous: batch?.key === key ? batch : undefined }))
  useEffect(() => () => {
    runner.current?.stop()
    runner.current = null
  }, [def.key, active])
  useEffect(() => {
    if (!program || !compiled?.names || !key) return
    let alive = true
    const names = compiled.names
    const { ids, inputs, previous } = snapshot()
    const entries = new Map<string, CardResult>()
    const missing: string[] = []
    const values: string[] = []
    ids.forEach((id, i) => {
      const cached = previous?.entries.get(id)
      if (cached) entries.set(id, cached)
      else { missing.push(id); values.push(inputs[i]) }
    })
    if (previous && !missing.length) return
    const done = ({ results, error, artifact }: Answer) => {
      if (!alive) return
      missing.forEach((id, index) => {
        const result = results?.[index]
        try {
          if (!result || 'error' in result) entries.set(id, { error: result?.error ?? error ?? 'Invalid result' })
          else entries.set(id, { node: validateCardNode(result.node, names) })
        } catch (e) { entries.set(id, { error: String(e) }) }
      })
      setBatch({ key, entries, error, artifact })
    }
    const timer = setTimeout(() => {
      try {
        if (!runner.current || (preview && runner.current.failed)) runner.current = cardRunner()
        runner.current.run({ request: { source: program.source, artifact: program.artifact, preview: !!preview, roles: names, inputs: values }, done })
      } catch (e) { done({ error: String(e) }) }
    }, preview ? 120 : 0)
    return () => { alive = false; clearTimeout(timer) }
  }, [program, compiled, key, request, preview])
  const rendered = new Map<string, RenderedCard>()
  let pending = !!ref && !error && (!active || batch?.key !== key)
  if (roles && batch?.key === key) {
    error ??= batch.error ?? null
    for (const [i, id] of ids.entries()) {
      const result = batch.entries.get(id)
      if (!result) pending = true
      else if ('error' in result) error ??= result.error
      else if (typeof result.node === 'string' || result.node.tag !== 'DefaultCard') rendered.set(rows[i].record_id, { node: result.node, roles, scope })
    }
  }
  const styles = compiled?.css && rendered.size ? createElement('style', null, compiled.css) : null
  return { rendered, styles, error, pending, program, artifact: batch?.key === key ? batch.artifact : undefined }
}
