import type { ListRule, RecommendedTopic, RuleDraft, RuleHit, RuleTestResult, RuleWhen, Thread, ThreadCounts, ThreadDetail, ThreadDraft, ThreadDraftSource, ThreadFollow, ThreadPage, ThreadSummary } from '../datamodel/types'
import type { ObjId } from '../protocol/feed'
import { topicSources, topicTitle } from '../thread/recommended'
import type { MockDb } from './data'

const DAY = 86_400_000
const PAGE_SIZE = 8

/** The recommended list (K15) as `threads.recommended` serves it. */
const RECOMMENDED: RecommendedTopic[] = [
  {
    id: 'tech',
    title: { en: 'Technology', 'zh-CN': '科技', ja: 'テクノロジー' },
    lang: 'en',
    keywords: { en: ['AI', 'software', 'startup', 'programming', 'open source'], 'zh-CN': ['人工智能', '软件', '创业', '编程', '开源'], ja: ['AI', 'ソフトウェア', 'スタートアップ', 'プログラミング', 'オープンソース'] },
    sources: ['news-ycombinator-com'],
  },
  {
    id: 'japan',
    title: { en: 'Japan news', 'zh-CN': '日本新闻', ja: '日本のニュース' },
    lang: 'ja',
    keywords: { en: ['Japan', 'Tokyo'], 'zh-CN': ['日本', '东京'], ja: ['日本', '東京', '政府'] },
    sources: ['news-yahoo-co-jp', 'news-web-nhk'],
  },
]
const SOURCE_TITLES: Record<string, string> = { 'news-ycombinator-com': 'Hacker News', 'news-yahoo-co-jp': 'Yahoo!ニュース', 'news-web-nhk': 'NHKニュース' }
const sourcesOf = (topic: RecommendedTopic): ThreadDraftSource[] => topicSources(topic).map(source => ({ ...source, title: SOURCE_TITLES[source.id] ?? source.title }))
const allKeywords = (topic: RecommendedTopic) => [...new Set(Array.isArray(topic.keywords) ? topic.keywords : Object.values(topic.keywords).flat())]

const STOP_WORDS = new Set(['about', 'and', 'any', 'from', 'into', 'keep', 'like', 'more', 'news', 'that', 'the', 'their', 'this', 'track', 'want', 'what', 'with', 'follow', 'stories', 'articles', 'everything'])
const SYNONYMS: Record<string, string[]> = { chip: ['semiconductor'], chips: ['semiconductor'], semiconductor: ['chip'], japan: ['Tokyo'], ai: ['machine learning'] }

interface ThreadItem {
  objId: ObjId
  at: number
  why: string
  rule: string
}

interface MockThread {
  thread: Thread
  items: ThreadItem[]
  negatives: Set<ObjId>
}

/** AI Threads and their rules over the mock Inbox (K6–K8): mechanical matching, the Agent's verdicts, negatives; `followed` hands the seeded Thread to the Agent (C3). */
export function createThreadMock(db: MockDb, options: { keywordOnly: boolean; seedThread: boolean; followed?: boolean }) {
  const threads: MockThread[] = []
  const rules: ListRule[] = []
  // `<rule id>@<rev>` → the Agent's scan verdict per object.
  const verdicts = new Map<string, Map<ObjId, { hit: boolean; why: string }>>()
  let counter = 0
  const now = () => Date.now()

  const inboxSource = (objId: ObjId) => db.inbox.find(item => item.objId === objId)?.source

  function sourceOf(objId: ObjId): { id: string; title: string } | undefined {
    const spider = inboxSource(objId)
    if (spider) return spider
    const publisher = db.objects.get(objId)?.object.publisher
    const source = db.sources.find(entry => entry.did === publisher)
    return source ? { id: source.id, title: source.name } : undefined
  }

  /** Everything HomeStation holds besides the user's own posts: the Inbox and what is already in the feed. */
  function pool(): ObjId[] {
    const ids = new Set<ObjId>([...db.inbox.map(item => item.objId), ...db.candidates.map(entry => entry.objId), ...db.reading.map(entry => entry.objId)])
    return [...ids].filter(objId => !db.replaced.has(objId))
  }

  /** `when` on title, summary, text, tags, source and publisher (K6); returns the reason or null. */
  function matchWhen(objId: ObjId, when: RuleWhen): string | null {
    const object = db.objects.get(objId)?.object
    if (!object) return null
    const days = Math.min(Math.max(when.within_days ?? 30, 1), 365)
    if (object.iat * 1000 < now() - days * DAY) return null
    const source = sourceOf(objId)
    if (when.sources?.length && !(source && when.sources.includes(source.id))) return null
    if (when.publishers?.length && !when.publishers.includes(object.publisher)) return null
    const tags = (object.tags ?? []).map(tag => tag.toLowerCase())
    if (when.tags_all?.length && !when.tags_all.every(tag => tags.includes(tag.toLowerCase()))) return null
    if (when.tags_any?.length && !when.tags_any.some(tag => tags.includes(tag.toLowerCase()))) return null
    const content = object.content
    const haystack = [content?.title, content?.summary, content?.text?.slice(0, 4000), ...(object.tags ?? [])].filter(Boolean).join('\n').toLowerCase()
    if (when.exclude_keywords?.some(word => word.trim() && haystack.includes(word.trim().toLowerCase()))) return null
    if (when.keywords_any?.length) {
      const hit = when.keywords_any.find(word => word.trim() && haystack.includes(word.trim().toLowerCase()))
      if (!hit) return null
      return `Keyword “${hit}”`
    }
    return source ? `From ${source.title}` : 'Matches the rule'
  }

  const verdictKey = (rule: Pick<ListRule, 'id' | 'rev'>) => `${rule.id}@${rule.rev}`

  function evaluate(rule: RuleDraft & { rev?: number }, negatives?: Set<ObjId>) {
    const hits: RuleHit[] = []
    let needScan = 0
    for (const objId of pool()) {
      if (negatives?.has(objId)) continue
      const mechanical = matchWhen(objId, rule.when)
      if (!mechanical) continue
      let why = mechanical
      let pending = false
      if (rule.scan) {
        const verdict = rule.id ? verdicts.get(verdictKey({ id: rule.id, rev: rule.rev ?? 1 }))?.get(objId) : undefined
        if (verdict && !verdict.hit) continue
        if (verdict) why = verdict.why
        else {
          pending = true
          needScan += 1
        }
      }
      const object = db.objects.get(objId)!.object
      hits.push({ obj_id: objId, title: object.content?.title ?? object.content?.text?.slice(0, 80) ?? objId, source: sourceOf(objId)?.title ?? '', why, ...(pending ? { pending } : {}) })
    }
    hits.sort((left, right) => db.objects.get(right.obj_id)!.object.iat - db.objects.get(left.obj_id)!.object.iat)
    return { hits, needScan }
  }

  function backfill(rule: ListRule): number {
    const target = threads.find(entry => entry.thread.id === rule.list)
    if (!target) return 0
    let added = 0
    for (const hit of evaluate(rule, target.negatives).hits) {
      if (hit.pending || target.items.some(item => item.objId === hit.obj_id)) continue
      target.items.push({ objId: hit.obj_id, at: now(), why: hit.why, rule: rule.id })
      added += 1
    }
    target.items.sort((left, right) => db.objects.get(right.objId)!.object.iat - db.objects.get(left.objId)!.object.iat)
    return added
  }

  function counts(entry: MockThread): ThreadCounts {
    const waiting = new Set<ObjId>()
    for (const rule of rules.filter(candidate => candidate.list === entry.thread.id && candidate.scan)) {
      for (const objId of pool()) {
        if (entry.negatives.has(objId) || entry.items.some(item => item.objId === objId)) continue
        if (matchWhen(objId, rule.when) && !verdicts.get(verdictKey(rule))?.has(objId)) waiting.add(objId)
      }
    }
    return { items: entry.items.length, pending_scan: waiting.size }
  }

  const summary = (entry: MockThread): ThreadSummary => ({ ...entry.thread, counts: counts(entry), keyword_only: options.keywordOnly })

  function putRule(input: RuleDraft & { list: string }, by: ListRule['by']): { rule: ListRule; backfilled: number } {
    const scan = options.keywordOnly ? null : input.scan ?? null
    const existing = input.id ? rules.find(rule => rule.id === input.id) : undefined
    let rule: ListRule
    if (existing) {
      const changed = JSON.stringify(existing.when) !== JSON.stringify(input.when) || JSON.stringify(existing.scan ?? null) !== JSON.stringify(scan)
      rule = { ...existing, when: input.when, scan, rev: existing.rev + (changed ? 1 : 0), updated_at: now() }
      rules.splice(rules.indexOf(existing), 1, rule)
    } else {
      counter += 1
      rule = { id: input.id ?? `r-${counter.toString(36)}`, list: input.list, when: input.when, scan, by, rev: 1, updated_at: now() }
      rules.push(rule)
    }
    return { rule, backfilled: backfill(rule) }
  }

  function draftFor(query: string, lang: string): ThreadDraft {
    const words = query.split(/[^\p{L}\p{N}]+/u).filter(word => (word.length >= 3 || /\p{Script=Han}|\p{Script=Hiragana}|\p{Script=Katakana}/u.test(word)) && !STOP_WORDS.has(word.toLowerCase()))
    const keywords = [...new Set([...words, ...words.flatMap(word => SYNONYMS[word.toLowerCase()] ?? [])])].slice(0, 8)
    const lower = query.toLowerCase()
    const topic = RECOMMENDED.find(entry => allKeywords(entry).some(word => lower.includes(word.toLowerCase())) || lower.includes(topicTitle(entry, lang).toLowerCase()))
    const sources: ThreadDraftSource[] = topic ? sourcesOf(topic) : []
    const name = query.split(/[,:;，：；。]/)[0].trim().slice(0, 40) || query.slice(0, 40)
    return {
      name,
      query,
      keywords,
      exclude_keywords: [],
      sources,
      criterion: options.keywordOnly ? null : `Items that are really about: ${query}`,
      model: !options.keywordOnly,
      preview: { hits: [], total: 0, need_scan: 0 },
    }
  }

  function withPreview(draft: ThreadDraft): ThreadDraft {
    const { hits, needScan } = evaluate({ when: { keywords_any: draft.keywords, exclude_keywords: draft.exclude_keywords, sources: draft.sources.map(source => source.id) }, scan: draft.criterion ? { criterion: draft.criterion } : null })
    return { ...draft, preview: { hits: hits.slice(0, 50), total: hits.length, need_scan: needScan } }
  }

  if (options.seedThread) {
    const id = 'th-japan-chips'
    const created = now() - 2 * DAY
    threads.push({ thread: { id, name: 'Japan’s chip industry', query: 'Japan’s semiconductor industry: Rapidus, TSMC in Kumamoto, chip subsidies and export rules', created_at: created, updated_at: created, follow: null }, items: [], negatives: new Set() })
    const when: RuleWhen = { keywords_any: ['Rapidus', 'TSMC', 'semiconductor', 'chip', 'Kumamoto'], sources: ['news-yahoo-co-jp', 'news-web-nhk'] }
    if (options.keywordOnly) {
      putRule({ id: 'r-chips', list: id, when }, 'wizard')
    } else {
      const byObject = (alias: string) => db.inbox.find(item => db.objects.get(item.objId)?.object.link?.endsWith(`/${alias}`))?.objId
      const seen = new Map<ObjId, { hit: boolean; why: string }>()
      const verdict = (alias: string, hit: boolean, why: string) => {
        const objId = byObject(alias)
        if (objId) seen.set(objId, { hit, why })
      }
      verdict('tsmc-kumamoto-subsidy', true, 'On the subsidy for TSMC’s second fab in Kumamoto.')
      verdict('rapidus-pilot-line', true, 'Rapidus production news.')
      verdict('rapidus-yield-v2', true, 'Rapidus production plans.')
      verdict('kumamoto-ramen', false, 'A restaurant story; Kumamoto is only the place.')
      verdicts.set('r-chips@1', seen)
      // The Agent later added a keyword rule of its own; the wizard's rule waits for scan verdicts.
      putRule({ id: 'r-chips-rapidus', list: id, when: { keywords_any: ['Rapidus'] } }, 'agent')
      putRule({ id: 'r-chips', list: id, when, scan: { criterion: 'Reports about Japan’s semiconductor industry: fabs, chip makers, subsidies and export rules.' } }, 'wizard')
    }
    if (options.followed) {
      const issued = now() - 3 * 3_600_000
      threads[0].thread.follow = {
        mode: 'issue',
        template: 'morning',
        kind: 'reading',
        schedule: { cron: '0 7 * * *', timezone: Intl.DateTimeFormat().resolvedOptions().timeZone },
        prefs: 'Fabs and subsidies first; skip stock tips.',
        paper: { workspace_id: 'ws-paper-reading', folder: '/surfaces/japan-chips/' },
        last: { at: issued, key: 'morning-0700', canvas_id: 'c-japan-chips-0700', url: 'https://alice.example.zone/aiws/paper-reading/japan-chips?id=c-japan-chips-0700', title: 'Japan’s chips this morning' },
        since: created,
      }
    }
  }

  return {
    listThreads(): ThreadSummary[] {
      return [...threads].sort((left, right) => right.thread.created_at - left.thread.created_at).map(summary)
    },
    getThread(id: string): ThreadDetail | null {
      const entry = threads.find(candidate => candidate.thread.id === id)
      if (!entry) return null
      return { thread: { ...entry.thread }, rules: rules.filter(rule => rule.list === id).map(rule => ({ ...rule })), counts: counts(entry), keyword_only: options.keywordOnly }
    },
    listThread(id: string, cursor?: string | null): ThreadPage {
      const entry = threads.find(candidate => candidate.thread.id === id)
      const items = entry?.items ?? []
      let start = 0
      if (cursor) {
        const index = items.findIndex(item => item.objId === cursor)
        start = index >= 0 ? index + 1 : items.length
      }
      const slice = items.slice(start, start + PAGE_SIZE)
      const meta: ThreadPage['meta'] = {}
      for (const item of slice) {
        const correctedFrom = db.inbox.find(inbox => inbox.objId === item.objId)?.correctedFrom
        meta[item.objId] = { why: item.why, rule: item.rule, admitted_at: item.at, ...(correctedFrom ? { corrected_from: correctedFrom } : {}), ...(sourceOf(item.objId) ? { source: sourceOf(item.objId)!.title } : {}) }
      }
      return { objIds: slice.map(item => item.objId), nextCursor: start + PAGE_SIZE < items.length && slice.length ? slice[slice.length - 1].objId : null, hiddenByRules: 0, hiddenByMute: 0, total: items.length, meta }
    },
    recommendedTopics(): RecommendedTopic[] {
      return RECOMMENDED
    },
    draftThread(input: ({ query: string } | { topic: string }) & { lang?: string }): ThreadDraft {
      const lang = input.lang || 'en'
      if ('topic' in input) {
        const topic = RECOMMENDED.find(entry => entry.id === input.topic)
        if (!topic) throw new Error('unknown_topic')
        const title = topicTitle(topic, lang)
        return withPreview({
          name: title,
          query: title,
          keywords: allKeywords(topic),
          exclude_keywords: [],
          sources: sourcesOf(topic),
          criterion: options.keywordOnly ? null : `News and articles about ${title}.`,
          model: false,
          preview: { hits: [], total: 0, need_scan: 0 },
        })
      }
      return withPreview(draftFor(input.query.trim(), lang))
    },
    testRule(rule: RuleDraft): RuleTestResult {
      const existing = rule.id ? rules.find(candidate => candidate.id === rule.id) : undefined
      const negatives = threads.find(entry => entry.thread.id === rule.list)?.negatives
      const { hits, needScan } = evaluate({ ...rule, ...(existing && JSON.stringify(existing.when) === JSON.stringify(rule.when) ? { rev: existing.rev } : { id: undefined }) }, negatives)
      return { hits: hits.slice(0, 50), total: hits.length, need_scan: needScan }
    },
    createThread(input: { query: string; name?: string; rule: RuleDraft }) {
      counter += 1
      const id = `th-${counter.toString(36)}${Math.floor(now() % 1e6).toString(36)}`
      const thread: Thread = { id, name: input.name?.trim() || input.query.slice(0, 40), query: input.query, created_at: now(), updated_at: now(), follow: null }
      threads.push({ thread, items: [], negatives: new Set() })
      const { rule, backfilled } = putRule({ when: input.rule.when, scan: input.rule.scan, list: id }, 'wizard')
      return { thread: { ...thread }, rule, backfilled }
    },
    updateThread(id: string, patch: { name?: string; query?: string }) {
      const entry = threads.find(candidate => candidate.thread.id === id)
      if (!entry) throw new Error('unknown_thread')
      entry.thread = { ...entry.thread, ...(patch.name?.trim() ? { name: patch.name.trim() } : {}), ...(patch.query?.trim() ? { query: patch.query.trim() } : {}), updated_at: now() }
    },
    putRule(rule: RuleDraft & { list: string }) {
      return putRule(rule, 'wizard')
    },
    deleteThread(id: string) {
      const index = threads.findIndex(entry => entry.thread.id === id)
      if (index >= 0) threads.splice(index, 1)
      for (let index = rules.length - 1; index >= 0; index -= 1) if (rules[index].list === id) rules.splice(index, 1)
    },
    setFollow(id: string, follow: Omit<ThreadFollow, 'since'> | null): Thread {
      const entry = threads.find(candidate => candidate.thread.id === id)
      if (!entry) throw new Error('homestation.threads.notFound')
      const since = entry.thread.follow?.since ?? now()
      entry.thread = { ...entry.thread, follow: follow ? { ...follow, since } : null, updated_at: now() }
      return { ...entry.thread }
    },
    /** The Threads whose list holds the item. */
    threadsOf(objId: ObjId): { id: string; name: string }[] {
      return threads.filter(entry => entry.items.some(item => item.objId === objId)).map(entry => ({ id: entry.thread.id, name: entry.thread.name }))
    },
    removeThreadItem(id: string, objId: ObjId) {
      const entry = threads.find(candidate => candidate.thread.id === id)
      if (!entry) return
      entry.items = entry.items.filter(item => item.objId !== objId)
      entry.negatives.add(objId)
    },
  }
}
