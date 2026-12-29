import { useCallback, useState, useSyncExternalStore } from 'react'
import { X } from 'lucide-react'
import { describeError } from '../../api/session'
import type { DelegatedMacro, Json, WorkspaceCommands } from '../../api/types'
import { useLoad, useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { useLabels } from '../permissions/labels'
import { subjectProblem } from '../permissions/logic'
import { SubjectPicker } from '../permissions/SubjectPicker'
import { WishDialog } from './confirm'
import { Commands } from './CommandRunDialog'
import { AgentSelect } from './CommandGrantsDialog'
import { publication } from './commandGrants'
import { commandDialogsOf, macroChanged, openGrants, openPublish, tryDelegated } from './commandRuns'
import './commandRuns.css'

function PublishForm({ wishId, macro, data }: { wishId: string; macro: DelegatedMacro; data: WorkspaceCommands }) {
  const store = useStore()
  const { t } = useAiwsText()
  const labels = useLabels()
  const { commands, missing, agents } = publication(data, macro)
  const [choice, setChoice] = useState(macro.release?.agent_id ?? (data.agents.length === 1 ? data.agents[0].agent_id : ''))
  const [runners, setRunners] = useState<string[]>(macro.runners ?? [])
  const [adding, setAdding] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const agent = commands.length ? agents[0] : choice
  const ready = macro.draft && macro.draft_digest && agents.length <= 1 && !missing.size && data.agents.some((item) => item.agent_id === agent)
  const body = { agent, revision: data.revision, draft_digest: macro.draft_digest }
  const publish = async () => {
    setBusy(true)
    setError(null)
    try {
      await store.session.delegatedMacro('macro.publish', { wish_id: wishId, ...body, open: true, subjects: runners } as unknown as Record<string, Json>)
      macroChanged(store)
      openPublish(store, null)
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }
  const add = (subject: string) => { setRunners((before) => (before.includes(subject) ? before : [...before, subject])); setAdding('') }
  const problem = adding ? subjectProblem(adding, labels.groups) : null
  return (
    <WishDialog title={t('aiworkspace.devicerun.publishTitle', { name: macro.title ?? '' })} kind="device-publish" onClose={() => openPublish(store, null)} wide actions={<>
      <button type="button" onClick={() => openPublish(store, null)}>{t('aiworkspace.common.cancel')}</button>
      <button type="button" data-testid="aiws-device-trial" disabled={busy || !ready} onClick={() => tryDelegated(store, wishId, body)}>{t('aiworkspace.devicerun.tryOut')}</button>
      <button type="button" className="is-primary" data-testid="aiws-device-publish" disabled={busy || !ready} onClick={() => { void publish() }}>{t(busy ? 'aiworkspace.devicerun.publishing' : 'aiworkspace.devicerun.publish')}</button>
    </>}>
      <div className="aiws-muted">{t('aiworkspace.devicerun.publishHint')}</div>
      {commands.length > 0 ? (
        <div className="aiws-wd-section">
          {agents.length > 0 && <span>{t('aiworkspace.devicerun.byAgent', { agent: agents.join(', ') })}</span>}
          {agents.length > 1 && <span className="aiws-warning">{t('aiworkspace.devicerun.sameAgent')}</span>}
          <Commands commands={commands} missing={missing} agent={agents.length === 1 ? agent : undefined} />
          <div><button type="button" data-testid="aiws-open-grants" onClick={() => openGrants(store, true)}>{t('aiworkspace.devicerun.settings')}</button></div>
        </div>
      ) : <AgentSelect agents={data.agents} value={choice} change={setChoice} />}
      <div className="aiws-wd-section">
        <b>{t('aiworkspace.devicerun.whoRuns')}</b>
        <div className="aiws-muted">{t('aiworkspace.devicerun.whoRunsHint')}</div>
        {runners.length > 0 && (
          <ul className="aiws-dr-people">
            {runners.map((subject) => (
              <li key={subject} className="aiws-chip" data-testid="aiws-device-runner" data-subject={subject}>
                {labels.subject(subject)}
                <button type="button" className="aiws-tool aiws-tool-small" aria-label={t('aiworkspace.devicerun.removeRunner', { name: labels.subject(subject) })} title={t('aiworkspace.devicerun.removeRunner', { name: labels.subject(subject) })} onClick={() => setRunners((before) => before.filter((x) => x !== subject))}><X size={14} /></button>
              </li>
            ))}
          </ul>
        )}
        <div className="aiws-inline-form">
          <SubjectPicker value={adding} onChange={setAdding} labels={labels} fixed={false} testId="aiws-device-add-runner" />
          <button type="button" data-testid="aiws-device-add-runner-ok" disabled={!adding || Boolean(problem)} onClick={() => add(adding)}>{t('aiworkspace.devicerun.addRunner')}</button>
        </div>
      </div>
      {error && <div className="aiws-error" role="alert" data-testid="aiws-device-publish-error">{error}</div>}
    </WishDialog>
  )
}

export function CommandPublishDialog({ wishId }: { wishId: string }) {
  const store = useStore()
  const { t } = useAiwsText()
  const dialogs = commandDialogsOf(store)
  const changes = useSyncExternalStore(dialogs.emitter.subscribe, () => dialogs.changes)
  const load = useCallback(async () => {
    const data = await store.session.delegatedMacro('macro.commands', {})
    const macro = data.macros.find((item) => item.wish_id === wishId)
    if (!macro?.draft) throw new Error(t('aiworkspace.devicerun.unavailable'))
    return { macro, data }
  }, [store, wishId, t])
  const read = useLoad(load, changes)
  if (read.data && !read.error) return <PublishForm wishId={wishId} {...read.data} />
  return (
    <WishDialog title={t('aiworkspace.devicerun.publishTitle', { name: store.outline.get(wishId)?.title ?? '' })} kind="device-publish" onClose={() => openPublish(store, null)}>
      {read.error ? <div className="aiws-error" role="alert">{read.error}</div> : <div className="aiws-muted">{t('aiworkspace.devicerun.preparing')}</div>}
    </WishDialog>
  )
}
