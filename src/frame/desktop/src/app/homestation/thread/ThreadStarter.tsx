import { PenLine, ScanSearch, X } from 'lucide-react'
import { useI18n } from '../../../i18n/provider'
import { useHsNav } from '../navContext'
import { useRecommendedTopics } from './model'
import { topicTitle } from './recommended'

/**
 * First run (SR6): the wizard starts from recommended topics. `empty` sits under an empty feed;
 * `banner` sits on top of the feed when the first Spider objects arrive and can be dismissed.
 */
export function ThreadStarter({ variant, spider = 0, onDismiss, isMobile }: { variant: 'empty' | 'banner'; spider?: number; onDismiss?: () => void; isMobile: boolean }) {
  const { t, locale } = useI18n()
  const nav = useHsNav()
  const recommended = useRecommendedTopics()
  const topics = recommended.data ?? []
  const edge = isMobile ? 'mx-4' : 'mx-6'
  return (
    <section className={`hs-embed ${edge} my-4`} data-testid="hs-thread-starter" data-variant={variant} aria-labelledby="hs-thread-starter-title">
      <div className="flex items-start gap-3">
        <ScanSearch size={20} className="mt-[1px] flex-shrink-0" style={{ color: 'var(--cp-muted)' }} />
        <div className="min-w-0 flex-1">
          <h3 id="hs-thread-starter-title" className="text-[15px] font-semibold leading-[22px]">
            {variant === 'banner'
              ? t('homestation.threads.starterArrived', 'Your Spider brought in {{n}} articles', { n: spider })
              : t('homestation.threads.starterTitle', 'Start with a topic')}
          </h3>
          <p className="mt-1 text-[13px] leading-5" style={{ color: 'var(--cp-muted)' }}>
            {t('homestation.threads.starterBody', 'Pick a topic and adjust the sentence. An AI Thread collects what matches it, now and as new items arrive.')}
          </p>
        </div>
        {onDismiss ? (
          <button type="button" className="hs-icon-btn -mr-2 -mt-1" aria-label={t('homestation.threads.starterDismiss', 'Not now')} onClick={onDismiss} data-testid="hs-thread-starter-dismiss">
            <X size={18} />
          </button>
        ) : null}
      </div>
      <div className="mt-3 flex flex-wrap gap-2" role="group" aria-label={t('homestation.threads.recommended', 'Recommended topics')}>
        {topics.map(topic => (
          <button key={topic.id} type="button" className="hs-chip" onClick={() => nav.navigate({ name: 'thread-wizard', topic: topic.id })} data-testid={`hs-thread-topic-${topic.id}`}>
            {topicTitle(topic, locale)}
          </button>
        ))}
        <button type="button" className="hs-chip" onClick={() => nav.navigate({ name: 'thread-wizard' })} data-testid="hs-thread-starter-own">
          <PenLine size={14} />
          {t('homestation.threads.writeOwn', 'Write my own')}
        </button>
      </div>
    </section>
  )
}
