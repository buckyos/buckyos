/* What a source is doing, in one line: the Agent's sources in the list of the reading and in a source's sheet, and HomeStation's own. */

import { formatMoment } from './format'
import type { DisplayState, Feed, SpiderSource, UpgradeStage } from './data'
import type { GardenAudience, HomeStationSource } from './services'

type Translate = (key: string, fallback?: string, variables?: Record<string, string | number>) => string

/** The tone of the dot beside a source. */
export const SOURCE_TONES: Record<DisplayState, string> = { ok: 'ok', preparing: 'busy', failed: 'failed', needs_login: 'attention', needs_upgrade: 'attention', paused: 'idle' }

/** What a source is doing, in one line; the time is the last check that passed. */
export function sourceText(t: Translate, locale: string, state: DisplayState, source: SpiderSource, feed: Feed | null): string {
  const checked = feed?.status.checked_at ?? null
  const variables = { time: checked === null ? '' : formatMoment(checked, locale), note: source.note ?? '' }
  const synced = checked === null ? '' : t('agentBrowser.site.synced', 'Synced {{time}}', variables)
  const withSync = (text: string) => (synced ? `${text} · ${synced}` : text)
  switch (state) {
    case 'ok':
      return synced || t('agentBrowser.site.notSynced', 'Not synced yet')
    case 'preparing':
      return t('agentBrowser.site.preparingSource', 'Being prepared: its first sync is under way.')
    case 'paused':
      return withSync(t('agentBrowser.site.paused', 'Paused'))
    case 'needs_login':
      return withSync(t('agentBrowser.site.needsLogin', 'Needs you to sign in on the original site'))
    case 'needs_upgrade':
      return withSync(t('agentBrowser.site.needsUpgrade', 'Not updated until you decide on the upgrade'))
    case 'failed':
      if (source.state === 'failed') return source.note ? t('agentBrowser.site.addFailed', 'Could not be added: {{note}}', variables) : t('agentBrowser.site.addFailedPlain', 'Could not be added')
      return withSync(t('agentBrowser.site.syncFailed', 'The last update failed'))
  }
}

export function stageText(t: Translate, stage: UpgradeStage): string {
  switch (stage) {
    case 'open':
      return t('agentBrowser.site.upgrade.stage.open', 'Waiting for your decision')
    case 'processing':
      return t('agentBrowser.site.upgrade.stage.processing', 'Accepted, in progress')
    case 'waiting_decision':
      return t('agentBrowser.site.upgrade.stage.waitingDecision', 'Waiting for your decision on a newer request')
    case 'waiting_upstream':
      return t('agentBrowser.site.upgrade.stage.waitingUpstream', 'Waiting for an upstream fix')
    case 'done':
      return t('agentBrowser.site.upgrade.stage.done', 'Done')
    case 'dismissed':
      return t('agentBrowser.site.upgrade.stage.dismissed', 'Not now')
  }
}

/** Who added a source, for one a goal of an Agent added (for a topic it follows); null for the others. */
export function addedText(t: Translate, source: SpiderSource): string | null {
  if (!source.added_by.startsWith('goal:')) return null
  return source.added_for ? t('agentBrowser.site.addedForTopic', 'Added by an Agent for {{topic}}', { topic: source.added_for }) : t('agentBrowser.site.addedByAgent', 'Added by an Agent')
}

/** The tone and line of a source HomeStation fetches by itself: paused, failing since the last success, or when it last fetched. */
export function homeStationText(t: Translate, locale: string, source: HomeStationSource): { tone: string; text: string } {
  if (source.paused) return { tone: 'idle', text: t('agentBrowser.site.paused', 'Paused') }
  if (source.lastError && source.lastError.at >= (source.lastSuccessAt ?? 0)) {
    return { tone: 'failed', text: t('agentBrowser.site.homestation.failing', 'Cannot fetch it: {{reason}}', { reason: source.lastError.reason }) }
  }
  if (source.lastSuccessAt !== null) return { tone: 'ok', text: t('agentBrowser.site.homestation.fetched', 'Fetched {{time}}', { time: formatMoment(source.lastSuccessAt, locale) }) }
  return { tone: 'busy', text: t('agentBrowser.site.homestation.notFetched', 'Not fetched yet') }
}

/** Articles of a source that were fetched and are not published yet, and why. */
export function pendingText(t: Translate, pending: NonNullable<Feed['status']['pending']>): string {
  const variables = { count: pending.count }
  switch (pending.reason) {
    case 'translate_budget':
      return t('agentBrowser.site.pending.translateBudget', '{{count}} new articles wait for translation: today’s budget is used up', variables)
    case 'translate_config':
      return t('agentBrowser.site.pending.translateConfig', '{{count}} new articles wait for translation: no model is available for it', variables)
    case 'images':
      return t('agentBrowser.site.pending.images', '{{count}} new articles wait for their pictures', variables)
    default:
      return t('agentBrowser.site.pending.time', '{{count}} new articles come with the next sync', variables)
  }
}

/** Who can open a garden: the name of its App availability preset, as the App's settings call it. */
export const audienceText = (t: Translate, audience: GardenAudience): string => t(`app22.availability.preset.${audience.preset}`)
