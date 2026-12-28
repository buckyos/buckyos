import { Plus, RotateCw, ScanSearch } from 'lucide-react'
import { LoadingOrb } from '../../components/LoadingOrb'
import { useI18n } from '../../i18n/provider'
import type { ReadingQuery, ThreadSummary, TopicView } from './datamodel/types'
import { filterOptions, readingModeOptions } from './feedViews'
import type { ReadingMode } from './types'

interface FilterBarProps {
  query: ReadingQuery
  readingMode: ReadingMode
  topics: TopicView[]
  onQueryChange: (patch: Partial<ReadingQuery>) => void
  onReadingModeChange: (mode: ReadingMode) => void
  /** AI Threads, as chips before the Topics: each opens its own page (SR6). */
  threads?: ThreadSummary[]
  onOpenThread?: (id: string) => void
  onNewThread?: () => void
  /** Checks for new items now; automatic checks come once a minute. */
  onRefresh?: () => void
  refreshing?: boolean
}

/**
 * Desktop: the view switch on top of the reading column: what kind of item, which topic, and how to read it. A phone
 * has the reading mode in the title row and the rest in the drawer of its list button (`FeedDrawer`).
 */
export function FilterBar({ query, readingMode, topics, onQueryChange, onReadingModeChange, threads = [], onOpenThread, onNewThread, onRefresh, refreshing = false }: FilterBarProps) {
  const { t } = useI18n()
  const ordered = [...topics.filter(topic => topic.subscribed), ...topics.filter(topic => !topic.subscribed)]
  return (
    <>
      <div className="hs-tabs items-stretch" role="toolbar" aria-label={t('homestation.filter.label', 'Feed view')}>
        <div className="hs-scroll-x flex min-w-0 flex-1 overflow-x-auto px-3">
          {filterOptions.map(option => (
            <button
              key={option.id}
              type="button"
              className="hs-tab"
              aria-pressed={query.filter === option.id}
              data-testid={`hs-filter-${option.id}`}
              onClick={() => onQueryChange({ filter: option.id })}
            >
              {t(option.labelKey, option.fallback)}
            </button>
          ))}
        </div>
        {onRefresh ? (
          <div className="flex flex-shrink-0 items-center pl-2">
            <button
              type="button"
              className="hs-icon-btn"
              style={{ minWidth: 32, height: 32, padding: 0 }}
              aria-label={t('homestation.refresh.action', 'Check for new items')}
              title={t('homestation.refresh.action', 'Check for new items')}
              aria-busy={refreshing || undefined}
              disabled={refreshing}
              data-testid="hs-refresh"
              onClick={onRefresh}
            >
              {refreshing ? <LoadingOrb size={18} decorative /> : <RotateCw size={18} />}
            </button>
          </div>
        ) : null}
        <div className="flex flex-shrink-0 items-center gap-1 pl-2 pr-4" role="radiogroup" aria-label={t('homestation.mode.label', 'Reading mode')}>
          {readingModeOptions.map(mode => (
            <button
              key={mode.id}
              type="button"
              role="radio"
              aria-checked={readingMode === mode.id}
              aria-label={t(mode.labelKey, mode.fallback)}
              title={t(mode.labelKey, mode.fallback)}
              className="hs-icon-btn"
              style={{ minWidth: 32, height: 32, padding: 0, ...(readingMode === mode.id ? { color: 'var(--cp-text)', background: 'var(--hs-press-bg)' } : null) }}
              data-testid={`hs-mode-${mode.id}`}
              onClick={() => onReadingModeChange(mode.id)}
            >
              {mode.icon(18)}
            </button>
          ))}
        </div>
      </div>
      {ordered.length || threads.length || onNewThread ? (
        <div
          className="hs-scroll-x flex gap-2 overflow-x-auto px-6 py-3"
          role="group"
          aria-label={t('homestation.topics.title', 'Topics')}
          style={{ borderBottom: '1px solid var(--hs-line)' }}
          data-testid="hs-topic-row"
        >
          {threads.map(thread => (
            <button
              key={thread.id}
              type="button"
              className="hs-chip"
              title={thread.query}
              onClick={() => onOpenThread?.(thread.id)}
              data-testid={`hs-thread-chip-${thread.id}`}
            >
              <ScanSearch size={14} />
              {thread.name}
              {thread.counts.items ? <span className="hs-chip-count">{thread.counts.items}</span> : null}
            </button>
          ))}
          {ordered.map(topic => (
            <button
              key={topic.id}
              type="button"
              className="hs-chip"
              aria-pressed={query.topicId === topic.id}
              data-testid={`hs-topic-${topic.id}`}
              title={t('homestation.topics.scope', 'Counts: your feed · last 7 days')}
              onClick={() => onQueryChange({ topicId: query.topicId === topic.id ? null : topic.id })}
            >
              {topic.name}
              {topic.recentCount ? <span className="hs-chip-count">{topic.recentCount}</span> : null}
            </button>
          ))}
          {onNewThread ? (
            <button type="button" className="hs-chip" onClick={onNewThread} data-testid="hs-thread-new">
              <Plus size={14} />
              {t('homestation.threads.add', 'AI Thread')}
            </button>
          ) : null}
        </div>
      ) : null}
    </>
  )
}
