import { Loader2, Plus, RotateCw } from 'lucide-react'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { useMobileBackHandler } from '../../../desktop/windows/MobileNavContext'
import { useI18n } from '../../../i18n/provider'
import type { ListRule, RuleTestResult, ThreadDraft, ThreadDraftSource } from '../datamodel/types'
import { useHsNav, type HsPage } from '../navContext'
import { useHomeStationStore } from '../store/context'
import { ColumnBody, ErrorState, ListSkeleton, PageHeader } from '../ui/primitives'
import { useToast } from '../ui/toastContext'
import { followDraft, followInput, type FollowDraft } from './follow'
import { FollowFields } from './FollowSection'
import { useRecommendedTopics, whenOf } from './model'
import { topicTitle } from './recommended'

const PREVIEW_SHOWN = 6
const PREVIEW_DEBOUNCE_MS = 400

interface Choice<T> {
  value: T
  on: boolean
}

const choices = <T,>(values: T[]): Choice<T>[] => values.map(value => ({ value, on: true }))
const picked = <T,>(list: Choice<T>[]) => list.filter(choice => choice.on).map(choice => choice.value)

function ChoiceChips<T>({ list, label, onToggle, testId, render }: { list: Choice<T>[]; label: string; onToggle: (index: number) => void; testId: string; render: (value: T) => string }) {
  return (
    <div className="flex flex-wrap gap-2" role="group" aria-label={label} data-testid={testId}>
      {list.map((choice, index) => (
        <button key={render(choice.value)} type="button" className="hs-chip" aria-pressed={choice.on} onClick={() => onToggle(index)} data-testid={`${testId}-chip`}>
          {render(choice.value)}
        </button>
      ))}
    </div>
  )
}

function Preview({ result, testing }: { result: RuleTestResult | null; testing: boolean }) {
  const { t } = useI18n()
  return (
    <section className="mt-6" aria-live="polite" data-testid="hs-wizard-preview">
      <div className="flex items-center gap-2">
        <h3 className="hs-section-title">{t('homestation.threads.previewTitle', 'What it finds now')}</h3>
        {testing ? <Loader2 size={14} className="animate-spin" style={{ color: 'var(--cp-muted)' }} aria-label={t('homestation.threads.previewTesting', 'Looking…')} /> : null}
      </div>
      {!result ? null : result.total === 0 ? (
        <p className="hs-section-note" data-testid="hs-wizard-preview-empty">{t('homestation.threads.previewNone', 'Nothing in what you already have. New items that match will go to the Thread.')}</p>
      ) : (
        <>
          <p className="hs-section-note" data-testid="hs-wizard-preview-count">
            {result.need_scan
              ? t('homestation.threads.previewScan', 'It finds {{n}} items now; your Agent checks {{m}} of them and keeps only those that fit.', { n: result.total, m: result.need_scan })
              : t('homestation.threads.previewFound', 'It finds these {{n}} items now.', { n: result.total })}
          </p>
          <ul className="mt-2">
            {result.hits.slice(0, PREVIEW_SHOWN).map(hit => (
              <li key={hit.obj_id} className="py-2" style={{ borderBottom: '1px solid var(--hs-line)' }} data-testid="hs-wizard-hit">
                <p className="line-clamp-2 text-[15px] leading-[22px]">{hit.title}</p>
                <p className="truncate text-[13px] leading-5" style={{ color: 'var(--cp-muted)' }}>{[hit.source, hit.why, hit.pending ? t('homestation.threads.hitPending', 'waits for your Agent') : ''].filter(Boolean).join(' · ')}</p>
              </li>
            ))}
          </ul>
          {result.total > PREVIEW_SHOWN ? <p className="mt-2 text-[13px] leading-5" style={{ color: 'var(--cp-muted)' }}>{t('homestation.threads.previewMore', 'and {{n}} more', { n: result.total - Math.min(PREVIEW_SHOWN, result.hits.length) })}</p> : null}
        </>
      )}
    </section>
  )
}

/** “Follow up” of a new Thread: off, or how the Agent's pictorial of it comes out (`threads.set_follow` once it exists). */
function WizardFollow({ on, onToggle, draft, onChange, invalid, keywordOnly }: { on: boolean; onToggle: (on: boolean) => void; draft: FollowDraft; onChange: (draft: FollowDraft) => void; invalid: boolean; keywordOnly: boolean }) {
  const { t } = useI18n()
  return (
    <section className="mt-6" data-testid="hs-wizard-follow" data-state={keywordOnly ? 'no-agent' : on ? 'on' : 'off'}>
      <label className="flex items-start gap-2 text-[15px] leading-[22px]">
        <input type="checkbox" className="mt-[5px] h-4 w-4 flex-shrink-0" checked={on && !keywordOnly} disabled={keywordOnly} onChange={event => onToggle(event.target.checked)} data-testid="hs-wizard-follow-toggle" />
        <span>
          {t('homestation.follow.wizardToggle', 'Hand it to your Agent to follow up')}
          <span className="block text-[13px] leading-5" style={{ color: 'var(--cp-muted)' }}>
            {keywordOnly ? t('homestation.follow.needAgent', 'Following up needs an Agent. Add one in Users & Agents first.') : t('homestation.follow.hint', 'Your Agent turns what this Thread finds into a pictorial in AI Workspace.')}
          </span>
        </span>
      </label>
      {on && !keywordOnly ? <div className="mt-4 pl-6"><FollowFields draft={draft} current={null} invalid={invalid} onChange={onChange} /></div> : null}
    </section>
  )
}

/**
 * The AI Thread wizard (SR6, §3.7): one sentence → recommended keywords and sources (each can be turned off)
 * with a live preview from `rules.test` → `threads.create`. A Thread's new sentence goes through it again (`threadId`).
 * A new Thread can be handed to the Agent here too; `follow` opens that part (BK4).
 */
export function ThreadWizard({ page }: { page: Extract<HsPage, { name: 'thread-wizard' }> }) {
  const { t, locale } = useI18n()
  const nav = useHsNav()
  const store = useHomeStationStore()
  const toast = useToast()
  const recommended = useRecommendedTopics()
  const editing = page.threadId
  const [step, setStep] = useState<'sentence' | 'review'>(page.topic ? 'review' : 'sentence')
  const [sentence, setSentence] = useState('')
  const [name, setName] = useState('')
  const [draft, setDraft] = useState<ThreadDraft | null>(null)
  const [drafting, setDrafting] = useState(!!page.topic)
  const [draftError, setDraftError] = useState(false)
  const [keywords, setKeywords] = useState<Choice<string>[]>([])
  const [excludes, setExcludes] = useState<Choice<string>[]>([])
  const [sources, setSources] = useState<Choice<ThreadDraftSource>[]>([])
  const [scan, setScan] = useState(false)
  const [extra, setExtra] = useState('')
  const [tested, setTested] = useState<{ key: string; result: RuleTestResult } | null>(null)
  const [busy, setBusy] = useState(false)
  const [existing, setExisting] = useState<ListRule | null>(null)
  const [loadingThread, setLoadingThread] = useState(!!editing)
  const lastDraft = useRef<{ query: string } | { topic: string } | null>(null)
  const [follow, setFollow] = useState(!!page.follow)
  const [followChoice, setFollowChoice] = useState(() => followDraft(null))
  const [followInvalid, setFollowInvalid] = useState(false)

  const loadDraft = useCallback((input: { query: string } | { topic: string }) => {
    lastDraft.current = input
    store.draftThread({ ...input, lang: locale }).then(next => {
      if (lastDraft.current !== input) return
      setDraft(next)
      setSentence(next.query)
      setName(current => (editing && current ? current : next.name))
      setKeywords(choices(next.keywords))
      setExcludes(choices(next.exclude_keywords))
      setSources(choices(next.sources))
      setScan(!!next.criterion)
    }, () => {
      if (lastDraft.current === input) setDraftError(true)
    }).finally(() => {
      if (lastDraft.current === input) setDrafting(false)
    })
  }, [editing, locale, store])

  const runDraft = (input: { query: string } | { topic: string }) => {
    setDrafting(true)
    setDraftError(false)
    setStep('review')
    loadDraft(input)
  }

  useEffect(() => {
    if (page.topic) loadDraft({ topic: page.topic })
  }, [page.topic, loadDraft])

  useEffect(() => {
    if (!editing) return
    let live = true
    store.getThread(editing).then(detail => {
      if (!live || !detail) return
      setSentence(detail.thread.query)
      setName(detail.thread.name)
      setExisting(detail.rules.find(rule => rule.by === 'wizard') ?? detail.rules[0] ?? null)
    }, () => undefined).finally(() => { if (live) setLoadingThread(false) })
    return () => { live = false }
  }, [editing, store])

  const pickedKeywords = picked(keywords)
  const pickedExcludes = picked(excludes)
  const pickedSources = picked(sources).map(source => source.id)
  const whenKey = JSON.stringify([pickedKeywords, pickedExcludes, pickedSources, existing?.when.within_days ?? null])
  const when = useMemo(() => {
    const [keywordList, excludeList, sourceList, withinDays] = JSON.parse(whenKey) as [string[], string[], string[], number | null]
    return whenOf(keywordList, excludeList, sourceList, withinDays ?? undefined)
  }, [whenKey])
  const hasCondition = pickedKeywords.length > 0 || pickedSources.length > 0

  const criterion = draft?.criterion ?? null
  const ruleScan = useMemo(() => (scan && criterion ? { criterion } : null), [scan, criterion])
  const testKey = JSON.stringify([editing ?? null, existing?.id ?? null, when, ruleScan])
  useEffect(() => {
    if (step !== 'review' || !draft || !hasCondition) return
    let live = true
    const timer = window.setTimeout(() => {
      // `list` is required; a Thread not created yet has none, and `feed` has no negatives to leave out.
      store.testRule({ ...(existing ? { id: existing.id } : {}), list: editing ?? 'feed', when, scan: ruleScan }).then(
        result => { if (live) setTested({ key: testKey, result }) },
        () => { if (live) setTested(current => (current ? { ...current, key: testKey } : null)) },
      )
    }, PREVIEW_DEBOUNCE_MS)
    return () => {
      live = false
      window.clearTimeout(timer)
    }
  }, [draft, editing, existing, hasCondition, ruleScan, step, store, testKey, when])
  const preview = tested?.result ?? null
  const testing = !!draft && hasCondition && tested?.key !== testKey

  const toggle = <T,>(set: React.Dispatch<React.SetStateAction<Choice<T>[]>>) => (index: number) => set(list => list.map((choice, at) => (at === index ? { ...choice, on: !choice.on } : choice)))

  const addKeyword = () => {
    const word = extra.trim()
    if (!word) return
    setKeywords(list => (list.some(choice => choice.value.toLowerCase() === word.toLowerCase()) ? list.map(choice => (choice.value.toLowerCase() === word.toLowerCase() ? { ...choice, on: true } : choice)) : [...list, { value: word, on: true }]))
    setExtra('')
  }

  const query = sentence.trim()
  const canConfirm = !!draft && !drafting && !busy && !!query && hasCondition

  const confirm = async () => {
    if (!canConfirm) return
    if (!editing && follow && criterion && !followInput(followChoice, null)) {
      setFollowInvalid(true)
      return
    }
    setBusy(true)
    try {
      if (editing) {
        await store.updateThread(editing, { name: name.trim() || undefined, query })
        await store.putRule({ ...(existing ? { id: existing.id } : {}), list: editing, when, scan: ruleScan })
        toast({ text: t('homestation.threads.saved', 'Thread updated. Items already in it stay.'), tone: 'success' })
        nav.back()
      } else {
        const created = await store.createThread({ query, ...(name.trim() ? { name: name.trim() } : {}), rule: { when, ...(ruleScan ? { scan: ruleScan } : {}) } })
        const handOver = follow && criterion ? followInput(followChoice, null) : null
        const followed = handOver ? await store.setThreadFollow(created.thread.id, handOver).then(() => true, () => false) : false
        if (handOver && !followed) toast({ text: t('homestation.follow.wizardFailed', 'Thread created, but it could not be handed to your Agent. Try “Follow up” on its page.'), tone: 'warning' })
        else toast({ text: followed ? t('homestation.follow.wizardCreated', 'Thread created with {{n}} items and handed to your Agent.', { n: created.backfilled }) : t('homestation.threads.created', 'Thread created with {{n}} items.', { n: created.backfilled }), tone: 'success' })
        nav.navigate({ name: 'thread', id: created.thread.id }, { reset: true })
      }
    } catch {
      toast({ text: t('homestation.threads.saveFailed', 'Could not save the Thread. Try again.'), tone: 'warning' })
      setBusy(false)
    }
  }

  // Back from the suggestions returns to the sentence; a wizard opened on a topic has no sentence step before it.
  const toSentence = useCallback(() => setStep('sentence'), [])
  const stepBack = step === 'review' && !page.topic ? toSentence : null
  useMobileBackHandler(stepBack)
  const title = editing ? t('homestation.threads.editSentence', 'Change the sentence') : t('homestation.threads.newTitle', 'New AI Thread')
  const sentenceChanged = !!draft && query !== draft.query.trim()

  return (
    <div className="flex h-full min-h-0 flex-col" data-testid="hs-thread-wizard" data-step={step}>
      <PageHeader title={title} onBack={stepBack ?? nav.back} backLabel={t('common.back', 'Back')} />
      <ColumnBody className={nav.isDesktop ? 'px-6 pt-5' : 'px-4 pt-4'}>
        {loadingThread ? <ListSkeleton rows={1} /> : step === 'sentence' ? (
          <form onSubmit={event => { event.preventDefault(); if (query) runDraft({ query }) }}>
            <label className="hs-section-title block" htmlFor="hs-wizard-sentence">{t('homestation.threads.sentenceLabel', 'In one sentence, what do you want to follow?')}</label>
            <textarea
              id="hs-wizard-sentence"
              className="hs-input mt-2 resize-none"
              rows={3}
              maxLength={300}
              autoFocus
              value={sentence}
              onChange={event => setSentence(event.target.value)}
              placeholder={t('homestation.threads.sentencePlaceholder', 'e.g. Japan’s chip industry: Rapidus, TSMC in Kumamoto, export rules')}
              data-testid="hs-wizard-sentence"
            />
            <p className="hs-section-note">{t('homestation.threads.sentenceNote', 'The wizard suggests keywords and sources from it. You can turn any of them off before the Thread is created.')}</p>
            {follow && !editing ? <p className="hs-section-note" data-testid="hs-wizard-follow-lead">{t('homestation.follow.wizardLead', 'Your Agent will turn what it finds into a pictorial in AI Workspace. You choose how it comes out in the next step.')}</p> : null}
            {!editing && recommended.data?.length ? (
              <div className="mt-6">
                <p className="text-[13px] leading-5" style={{ color: 'var(--cp-muted)' }}>{t('homestation.threads.orTopic', 'Or start from a recommended topic')}</p>
                <div className="mt-2 flex flex-wrap gap-2">
                  {recommended.data.map(topic => (
                    <button key={topic.id} type="button" className="hs-chip" onClick={() => runDraft({ topic: topic.id })} data-testid={`hs-wizard-topic-${topic.id}`}>{topicTitle(topic, locale)}</button>
                  ))}
                </div>
              </div>
            ) : null}
            <div className="hs-sticky-actions">
              <button type="submit" className="hs-btn is-primary is-block" disabled={!query} data-testid="hs-wizard-next">{t('homestation.threads.next', 'Suggest keywords and sources')}</button>
            </div>
          </form>
        ) : drafting && !draft ? <ListSkeleton rows={2} /> : draftError && !draft ? (
          <ErrorState onRetry={() => lastDraft.current && runDraft(lastDraft.current)} />
        ) : draft ? (
          <>
            <label className="hs-section-title block" htmlFor="hs-wizard-sentence">{t('homestation.threads.sentenceShort', 'Your sentence')}</label>
            <textarea id="hs-wizard-sentence" className="hs-input mt-2 resize-none" rows={2} maxLength={300} value={sentence} onChange={event => setSentence(event.target.value)} data-testid="hs-wizard-sentence" />
            {sentenceChanged ? (
              <button type="button" className="hs-link mt-2 text-[13px]" disabled={drafting || !query} onClick={() => runDraft({ query })} data-testid="hs-wizard-redraft">
                {drafting ? <Loader2 size={14} className="animate-spin" /> : <RotateCw size={14} />}
                {t('homestation.threads.redraft', 'Suggest again for the new sentence')}
              </button>
            ) : null}

            <label className="hs-section-title mt-6 block" htmlFor="hs-wizard-name">{t('homestation.threads.nameLabel', 'Name')}</label>
            <input id="hs-wizard-name" className="hs-input mt-2" maxLength={60} value={name} onChange={event => setName(event.target.value)} data-testid="hs-wizard-name" />

            <h3 className="hs-section-title mt-6">{t('homestation.threads.keywords', 'Keywords')}</h3>
            <p className="hs-section-note">{t('homestation.threads.keywordsNote', 'An item matches when any of them is in its title, summary, text or tags.')}</p>
            <div className="mt-2"><ChoiceChips list={keywords} label={t('homestation.threads.keywords', 'Keywords')} onToggle={toggle(setKeywords)} testId="hs-wizard-keywords" render={value => value} /></div>
            <div className="mt-2 flex items-center gap-2">
              <input className="hs-input" value={extra} maxLength={64} onChange={event => setExtra(event.target.value)} onKeyDown={event => { if (event.key === 'Enter') { event.preventDefault(); addKeyword() } }} placeholder={t('homestation.threads.addKeyword', 'Add a keyword')} aria-label={t('homestation.threads.addKeyword', 'Add a keyword')} data-testid="hs-wizard-keyword-input" />
              <button type="button" className="hs-btn" style={{ height: 40 }} disabled={!extra.trim()} onClick={addKeyword} aria-label={t('homestation.threads.addKeyword', 'Add a keyword')} data-testid="hs-wizard-keyword-add"><Plus size={16} /></button>
            </div>

            {excludes.length ? (
              <>
                <h3 className="hs-section-title mt-6">{t('homestation.threads.excludes', 'Leave out')}</h3>
                <div className="mt-2"><ChoiceChips list={excludes} label={t('homestation.threads.excludes', 'Leave out')} onToggle={toggle(setExcludes)} testId="hs-wizard-excludes" render={value => value} /></div>
              </>
            ) : null}

            {sources.length ? (
              <>
                <h3 className="hs-section-title mt-6">{t('homestation.threads.sources', 'Sources')}</h3>
                <p className="hs-section-note">{t('homestation.threads.sourcesNote', 'Only from the sources that are on. Turn them all off to take every source.')}</p>
                <div className="mt-2"><ChoiceChips list={sources} label={t('homestation.threads.sources', 'Sources')} onToggle={toggle(setSources)} testId="hs-wizard-sources" render={value => value.title} /></div>
              </>
            ) : null}

            {criterion ? (
              <label className="mt-6 flex items-start gap-2 text-[15px] leading-[22px]" data-testid="hs-wizard-scan">
                <input type="checkbox" className="mt-[5px] h-4 w-4 flex-shrink-0" checked={scan} onChange={event => setScan(event.target.checked)} data-testid="hs-wizard-scan-toggle" />
                <span>
                  {t('homestation.threads.scanLabel', 'Let your Agent check each item')}
                  <span className="block text-[13px] leading-5" style={{ color: 'var(--cp-muted)' }}>{criterion}</span>
                </span>
              </label>
            ) : (
              <p className="hs-note mt-6" data-testid="hs-wizard-keyword-only">{t('homestation.threads.keywordOnlyWizard', 'Keywords only: without an Agent, nothing checks the items one by one.')}</p>
            )}

            {!hasCondition ? <p className="hs-note is-warning mt-6" role="alert">{t('homestation.threads.needCondition', 'Keep at least one keyword or source.')}</p> : <Preview result={preview} testing={testing} />}

            {editing ? null : <WizardFollow on={follow} onToggle={setFollow} draft={followChoice} onChange={next => { setFollowChoice(next); setFollowInvalid(false) }} invalid={followInvalid} keywordOnly={!criterion} />}

            <div className="hs-sticky-actions">
              {hasCondition && preview ? (
                <p className="mb-2 flex items-center justify-center gap-2 text-[13px] leading-5 tabular-nums" style={{ color: 'var(--cp-muted)' }} data-testid="hs-wizard-footer-count">
                  {testing ? <Loader2 size={12} className="animate-spin" /> : null}
                  {t('homestation.threads.footerCount', 'Finds {{n}} now', { n: preview.total })}
                </p>
              ) : null}
              <button type="button" className="hs-btn is-primary is-block" disabled={!canConfirm} onClick={() => void confirm()} data-testid="hs-wizard-confirm">
                {busy ? <Loader2 size={16} className="animate-spin" /> : null}
                {editing ? t('homestation.threads.save', 'Save') : t('homestation.threads.create', 'Create Thread')}
              </button>
            </div>
          </>
        ) : null}
      </ColumnBody>
    </div>
  )
}
