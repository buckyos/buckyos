import clsx from 'clsx'
import { Plus, ScanSearch } from 'lucide-react'
import type { ReactNode } from 'react'
import { useI18n } from '../../../i18n/provider'
import type { ReadingQuery, ThreadSummary, TopicView } from '../datamodel/types'
import { filterOptions } from '../feedViews'

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="px-3 pb-3">
      <h2 className="px-3 pb-1 pt-3 text-[12px] font-medium" style={{ color: 'var(--cp-muted)' }}>{title}</h2>
      <div className="flex flex-col">{children}</div>
    </section>
  )
}

function Item({ selected, icon, count, title, onClick, testId, children }: { selected?: boolean; icon?: ReactNode; count?: number; title?: string; onClick: () => void; testId: string; children: ReactNode }) {
  return (
    <button
      type="button"
      className={clsx('flex min-h-11 w-full items-center gap-3 rounded-[10px] px-3 text-left text-[15px] leading-[22px]', selected ? 'font-semibold' : '')}
      style={selected ? { background: 'var(--hs-press-bg)', color: 'var(--cp-text)' } : { color: 'var(--hs-text-2)' }}
      aria-pressed={selected}
      title={title}
      onClick={onClick}
      data-testid={testId}
    >
      {icon ? <span className="flex shrink-0" style={{ color: 'var(--cp-muted)' }}>{icon}</span> : null}
      <span className="min-w-0 flex-1 truncate">{children}</span>
      {count ? <span className="hs-chip-count">{count}</span> : null}
    </button>
  )
}

/**
 * Phone: what the reading column shows, in a drawer the title row's list button opens (the feed keeps the whole
 * screen below the row): the kind of item, the AI Threads with a new one, the topics.
 */
export function FeedDrawer({ query, onQueryChange, topics, threads, onOpenThread, onNewThread, onClose }: {
  query: ReadingQuery
  onQueryChange: (patch: Partial<ReadingQuery>) => void
  topics: TopicView[]
  threads: ThreadSummary[]
  onOpenThread: (id: string) => void
  onNewThread: () => void
  onClose: () => void
}) {
  const { t } = useI18n()
  const ordered = [...topics.filter(topic => topic.subscribed), ...topics.filter(topic => !topic.subscribed)]
  const choose = (patch: Partial<ReadingQuery>) => {
    onQueryChange(patch)
    onClose()
  }
  return (
    // Under the title row, whose list button closes it again; a tap beside it or Back does too.
    <div className="absolute inset-0 z-[45] flex" style={{ background: 'color-mix(in srgb, var(--cp-shadow) 32%, transparent)' }} onClick={onClose} data-testid="hs-feed-drawer">
      <nav
        className="desktop-scrollbar flex h-full w-[280px] max-w-[85vw] flex-col overflow-y-auto"
        style={{
          background: 'var(--hs-column)',
          boxShadow: 'var(--cp-panel-shadow)',
          paddingTop: 'calc(var(--buckyos-inset-top, 0px) + 4px)',
          paddingBottom: 'calc(var(--buckyos-inset-bottom, 0px) + 8px)',
        }}
        aria-label={t('homestation.filter.label', 'Feed view')}
        onClick={event => event.stopPropagation()}
      >
        <Section title={t('homestation.filter.label', 'Feed view')}>
          {filterOptions.map(option => (
            <Item key={option.id} selected={query.filter === option.id} onClick={() => choose({ filter: option.id })} testId={`hs-filter-${option.id}`}>
              {t(option.labelKey, option.fallback)}
            </Item>
          ))}
        </Section>
        <Section title={t('homestation.threads.title', 'AI Thread')}>
          {threads.map(thread => (
            <Item key={thread.id} icon={<ScanSearch size={18} />} count={thread.counts.items} title={thread.query} onClick={() => { onClose(); onOpenThread(thread.id) }} testId={`hs-thread-chip-${thread.id}`}>
              {thread.name}
            </Item>
          ))}
          <Item icon={<Plus size={18} />} onClick={() => { onClose(); onNewThread() }} testId="hs-thread-new">
            {t('homestation.threads.add', 'AI Thread')}
          </Item>
        </Section>
        {ordered.length ? (
          <Section title={t('homestation.topics.title', 'Topics')}>
            {ordered.map(topic => (
              <Item
                key={topic.id}
                selected={query.topicId === topic.id}
                count={topic.recentCount}
                title={t('homestation.topics.scope', 'Counts: your feed · last 7 days')}
                onClick={() => choose({ topicId: query.topicId === topic.id ? null : topic.id })}
                testId={`hs-topic-${topic.id}`}
              >
                {topic.name}
              </Item>
            ))}
          </Section>
        ) : null}
      </nav>
    </div>
  )
}
