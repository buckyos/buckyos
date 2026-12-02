import { Alert, Button, Dialog, DialogActions, DialogContent, DialogTitle, Switch } from '@mui/material'
import { Plus } from 'lucide-react'
import { useCallback, useEffect, useState, type ReactNode } from 'react'
import {
  fetchPublishers,
  fetchSources,
  isConfigFeedConflict,
  savePublishers,
  saveSources,
  withEntry,
  type ConfigFeedOrigin,
  type EffectivePublisher,
  type EffectiveSource,
  type PublisherTrust,
  type PublishersView,
  type SourceConfig,
  type SourcesView,
} from '../../../api/config_feed'
import { useI18n } from '../../../i18n/provider'
import { PublisherDialog } from '../components/config-feed/PublisherDialog'
import { SourceDialog } from '../components/config-feed/SourceDialog'
import { ANY_DOMAIN, PIKG_DOMAIN, intervalText, notTrusted, saveErrorText, trustFor, trustSummary, type Translate } from '../components/config-feed/model'
import { ListCard, Section, SectionNote, StatusBadge } from '../components/shared/Section'
import { useViewerIsAdmin } from '../hooks/use-viewer-is-admin'

const sameDid = (left: PublisherTrust, right: PublisherTrust) => left.did === right.did
const sameUrl = (left: SourceConfig, right: SourceConfig) => left.url === right.url

function OriginBadge({ origin, isDefault, t }: { origin: ConfigFeedOrigin; isDefault: boolean; t: Translate }) {
  if (origin === 'local_test') return <StatusBadge status="warn" label={t('settings.configFeed.origin.local_test', 'Local test')} />
  if (origin === 'system') {
    return <StatusBadge status="info" label={isDefault ? t('settings.configFeed.origin.modified', 'Changed by administrator') : t('settings.configFeed.origin.added', 'Added by administrator')} />
  }
  return <StatusBadge status="neutral" label={t('settings.configFeed.origin.default', 'Default')} />
}

function RowActions({ children }: { children: ReactNode }) {
  return <div className="mt-2 flex flex-wrap items-center gap-1">{children}</div>
}

/** One confirmation for deleting an entry the administrator added. */
function ConfirmDelete({ name, detail, onCancel, onConfirm }: {
  name: string | null
  detail: string
  onCancel: () => void
  onConfirm: () => Promise<string | null>
}) {
  const { t } = useI18n()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  return (
    <Dialog open={name !== null} onClose={busy ? undefined : onCancel} fullWidth maxWidth="xs" data-testid="config-feed-confirm-delete">
      <DialogTitle className="break-all">{t('settings.configFeed.confirmDelete', 'Delete {{name}}?', { name: name ?? '' })}</DialogTitle>
      <DialogContent>
        <p className="text-sm leading-6" style={{ color: 'var(--cp-muted)' }}>{detail}</p>
        {error ? <Alert severity="error" className="mt-2">{error}</Alert> : null}
      </DialogContent>
      <DialogActions>
        <Button variant="text" disabled={busy} onClick={onCancel}>{t('settings.configFeed.cancel', 'Cancel')}</Button>
        <Button
          color="error"
          variant="contained"
          disabled={busy}
          onClick={async () => {
            setBusy(true)
            const failure = await onConfirm()
            setBusy(false)
            setError(failure)
          }}
        >
          {t('settings.configFeed.delete', 'Delete')}
        </Button>
      </DialogActions>
    </Dialog>
  )
}

function PublishersSection({ view, onStore }: {
  view: PublishersView
  onStore: (next: PublisherTrust[]) => Promise<string | null>
}) {
  const { t } = useI18n()
  const stored = view.stored?.publishers ?? []
  const [dialog, setDialog] = useState<{ editing: EffectivePublisher | null } | null>(null)
  const [deleting, setDeleting] = useState<EffectivePublisher | null>(null)
  const [opening, setOpening] = useState(0)
  const [busyDid, setBusyDid] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const open = (editing: EffectivePublisher | null) => {
    setOpening((value) => value + 1)
    setDialog({ editing })
  }
  const run = async (did: string, next: PublisherTrust[]) => {
    setBusyDid(did)
    setError(null)
    setError(await onStore(next))
    setBusyDid(null)
  }

  return (
    <Section
      title={t('settings.configFeed.publishers', 'Publishers')}
      description={`${t('settings.configFeed.publishersHint', 'Like trusted certificate authorities: a publisher’s releases are used only while its trust is 0 or higher. Higher trust overrides lower; with equal trust the newer release wins.')} ${t('settings.configFeed.packagesHint', 'The same table decides whose package signatures are trusted: the domain pikg.')}`}
      testId="config-feed-publishers"
      actions={(
        <Button size="small" variant="outlined" startIcon={<Plus size={14} />} onClick={() => open(null)} data-testid="config-feed-publisher-add">
          {t('settings.configFeed.add', 'Add')}
        </Button>
      )}
    >
      <div className="space-y-2">
        {error ? <Alert severity="error" onClose={() => setError(null)}>{error}</Alert> : null}
        {view.warnings.map((warning) => <Alert key={warning} severity="warning">{warning}</Alert>)}
        {view.publishers.map((publisher) => {
          const busy = busyDid === publisher.did
          const editable = publisher.origin !== 'local_test'
          return (
            <ListCard key={publisher.did} testId={`config-feed-publisher-${publisher.did}`}>
              <div className="break-all font-mono text-sm" dir="ltr" style={{ color: 'var(--cp-text)' }}>{publisher.did}</div>
              <div className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-1">
                <OriginBadge origin={publisher.origin} isDefault={publisher.is_default} t={t} />
                {notTrusted(publisher.trust) && <StatusBadge status="fail" label={t('settings.configFeed.notTrusted', 'Not trusted')} />}
                {trustFor(publisher.trust, PIKG_DOMAIN) > 0 && publisher.keys.length > 0 && (
                  <StatusBadge status="pass" label={t('settings.configFeed.packagesTrusted', 'Trusted package signer')} />
                )}
              </div>
              <p className="mt-1 text-sm" style={{ color: 'var(--cp-muted)' }}>{trustSummary(t, publisher.trust)}</p>
              <p className="text-sm" style={{ color: publisher.keys.length ? 'var(--cp-muted)' : 'var(--cp-warning)' }}>
                {publisher.keys.length
                  ? t('settings.configFeed.keyCount', '{{count}} signing keys', { count: publisher.keys.length })
                  : t('settings.configFeed.noKeys', 'No signing key: its releases cannot be verified')}
              </p>
              {editable && (
                <RowActions>
                  <Button size="small" variant="text" disabled={busy} onClick={() => open(publisher)} aria-label={t('settings.configFeed.editNamed', 'Edit {{name}}', { name: publisher.did })}>
                    {t('settings.configFeed.edit', 'Edit')}
                  </Button>
                  {!notTrusted(publisher.trust) && (
                    <Button
                      size="small"
                      variant="text"
                      color="warning"
                      disabled={busy}
                      data-testid={`config-feed-stop-${publisher.did}`}
                      onClick={() => void run(publisher.did, withEntry(stored, { did: publisher.did, keys: publisher.keys, trust: { [ANY_DOMAIN]: -1 } }, sameDid))}
                    >
                      {t('settings.configFeed.stopTrust', 'Stop trusting')}
                    </Button>
                  )}
                  {publisher.origin === 'system' && publisher.is_default && (
                    <Button size="small" variant="text" disabled={busy} data-testid={`config-feed-restore-${publisher.did}`} onClick={() => void run(publisher.did, stored.filter((entry) => entry.did !== publisher.did))}>
                      {t('settings.configFeed.restoreDefault', 'Restore default')}
                    </Button>
                  )}
                  {publisher.origin === 'system' && !publisher.is_default && (
                    <Button size="small" variant="text" color="error" disabled={busy} onClick={() => { setOpening((value) => value + 1); setDeleting(publisher) }} aria-label={t('settings.configFeed.deleteNamed', 'Delete {{name}}', { name: publisher.did })}>
                      {t('settings.configFeed.delete', 'Delete')}
                    </Button>
                  )}
                </RowActions>
              )}
            </ListCard>
          )
        })}
      </div>

      <PublisherDialog
        key={`publisher-${opening}`}
        open={!!dialog}
        editing={dialog?.editing ?? null}
        takenDids={view.publishers.map((publisher) => publisher.did)}
        maxTrust={view.max_trust}
        onClose={() => setDialog(null)}
        onSave={async (entry) => {
          const failure = await onStore(withEntry(stored, entry, sameDid))
          if (!failure) setDialog(null)
          return failure
        }}
      />
      <ConfirmDelete
        key={`delete-publisher-${opening}`}
        name={deleting?.did ?? null}
        detail={t('settings.configFeed.confirmDeletePublisher', 'Its releases are no longer used after the next pull.')}
        onCancel={() => setDeleting(null)}
        onConfirm={async () => {
          const did = deleting?.did
          const failure = await onStore(stored.filter((entry) => entry.did !== did))
          if (!failure) setDeleting(null)
          return failure
        }}
      />
    </Section>
  )
}

function SourcesSection({ view, onStore }: {
  view: SourcesView
  onStore: (next: SourceConfig[]) => Promise<string | null>
}) {
  const { t, locale } = useI18n()
  const stored = view.stored?.sources ?? []
  const [dialog, setDialog] = useState<{ editing: EffectiveSource | null } | null>(null)
  const [deleting, setDeleting] = useState<EffectiveSource | null>(null)
  const [opening, setOpening] = useState(0)
  const [switching, setSwitching] = useState<{ url: string; enabled: boolean } | null>(null)
  const [busyUrl, setBusyUrl] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const open = (editing: EffectiveSource | null) => {
    setOpening((value) => value + 1)
    setDialog({ editing })
  }
  const config = ({ url, enabled, interval_secs, channel }: EffectiveSource): SourceConfig => ({ url, enabled, interval_secs, channel })
  const toggle = async (source: EffectiveSource, enabled: boolean) => {
    setSwitching({ url: source.url, enabled })
    setError(null)
    setError(await onStore(withEntry(stored, { ...config(source), enabled }, sameUrl)))
    setSwitching(null)
  }
  const restore = async (source: EffectiveSource) => {
    setBusyUrl(source.url)
    setError(null)
    setError(await onStore(stored.filter((entry) => entry.url !== source.url)))
    setBusyUrl(null)
  }

  return (
    <Section
      title={t('settings.configFeed.sources', 'Subscription addresses')}
      description={t('settings.configFeed.sourcesHint', 'Where configuration is downloaded from. An address carries no trust of its own, so mirrors work too.')}
      testId="config-feed-sources"
      actions={(
        <Button size="small" variant="outlined" startIcon={<Plus size={14} />} onClick={() => open(null)} data-testid="config-feed-source-add">
          {t('settings.configFeed.add', 'Add')}
        </Button>
      )}
    >
      <div className="space-y-2">
        {error ? <Alert severity="error" onClose={() => setError(null)}>{error}</Alert> : null}
        {view.sources.length === 0 ? (
          <SectionNote>{t('settings.configFeed.noSources', 'No subscription address. The built-in configuration stays in use.')}</SectionNote>
        ) : view.sources.map((source) => {
          const editable = source.origin !== 'local_test'
          const busy = busyUrl === source.url || switching !== null
          const enabled = switching?.url === source.url ? switching.enabled : source.enabled
          return (
            <ListCard key={source.url} testId={`config-feed-source-${source.url}`}>
              <div className="flex items-start gap-2">
                <div className="min-w-0 flex-1">
                  <div className="break-all font-mono text-sm" dir="ltr" style={{ color: 'var(--cp-text)' }}>{source.url}</div>
                  <div className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-1">
                    <OriginBadge origin={source.origin} isDefault={source.is_default} t={t} />
                    {!source.enabled && <StatusBadge status="neutral" label={t('settings.configFeed.sourceOff', 'Off')} />}
                  </div>
                  <p className="mt-1 text-sm" style={{ color: 'var(--cp-muted)' }}>
                    {`${t('settings.configFeed.channel', 'Channel')} ${source.channel} · ${t('settings.configFeed.every', 'every {{interval}}', { interval: intervalText(t, source.interval_secs, locale) })}`}
                  </p>
                </div>
                {editable && (
                  <Switch
                    checked={enabled}
                    disabled={busy}
                    onChange={(event) => void toggle(source, event.target.checked)}
                    slotProps={{ input: { 'aria-label': t('settings.configFeed.enableNamed', 'Download from {{name}}', { name: source.url }) } }}
                  />
                )}
              </div>
              {editable && (
                <RowActions>
                  <Button size="small" variant="text" disabled={busy} onClick={() => open(source)} aria-label={t('settings.configFeed.editNamed', 'Edit {{name}}', { name: source.url })}>
                    {t('settings.configFeed.edit', 'Edit')}
                  </Button>
                  {source.origin === 'system' && source.is_default && (
                    <Button size="small" variant="text" disabled={busy} onClick={() => void restore(source)}>
                      {t('settings.configFeed.restoreDefault', 'Restore default')}
                    </Button>
                  )}
                  {source.origin === 'system' && !source.is_default && (
                    <Button size="small" variant="text" color="error" disabled={busy} onClick={() => { setOpening((value) => value + 1); setDeleting(source) }} aria-label={t('settings.configFeed.deleteNamed', 'Delete {{name}}', { name: source.url })}>
                      {t('settings.configFeed.delete', 'Delete')}
                    </Button>
                  )}
                </RowActions>
              )}
            </ListCard>
          )
        })}
      </div>

      <SourceDialog
        key={`source-${opening}`}
        open={!!dialog}
        editing={dialog?.editing ? config(dialog.editing) : null}
        takenUrls={view.sources.map((source) => source.url)}
        limits={view.limits}
        onClose={() => setDialog(null)}
        onSave={async (source) => {
          const failure = await onStore(withEntry(stored, source, sameUrl))
          if (!failure) setDialog(null)
          return failure
        }}
      />
      <ConfirmDelete
        key={`delete-source-${opening}`}
        name={deleting?.url ?? null}
        detail={t('settings.configFeed.confirmDeleteSource', 'Configuration is no longer downloaded from this address.')}
        onCancel={() => setDeleting(null)}
        onConfirm={async () => {
          const url = deleting?.url
          const failure = await onStore(stored.filter((entry) => entry.url !== url))
          if (!failure) setDeleting(null)
          return failure
        }}
      />
    </Section>
  )
}

/**
 * Settings › Configuration subscription (administrators): the publisher trust table and the
 * subscription addresses every `config_feed` user shares, like a list of trusted certificate
 * authorities. Each change is saved at once and applies at the next pull.
 */
export function ConfigFeedPage() {
  const { t } = useI18n()
  const isAdmin = useViewerIsAdmin()
  const [publishers, setPublishers] = useState<PublishersView | null>(null)
  const [sources, setSources] = useState<SourcesView | null>(null)
  const [loadFailed, setLoadFailed] = useState(false)
  const [reloadSeq, setReloadSeq] = useState(0)

  useEffect(() => {
    if (!isAdmin) return
    let live = true
    void Promise.all([fetchPublishers(), fetchSources()]).then(([trust, list]) => {
      if (!live) return
      if (!trust.data || !list.data) {
        setLoadFailed(true)
        return
      }
      setLoadFailed(false)
      setPublishers(trust.data)
      setSources(list.data)
    })
    return () => { live = false }
  }, [isAdmin, reloadSeq])

  const storePublishers = useCallback(async (next: PublisherTrust[]) => {
    if (!publishers) return null
    const { data, error } = await savePublishers(next, publishers.version)
    if (data) {
      setPublishers(data)
      return null
    }
    if (isConfigFeedConflict(error)) {
      const fresh = await fetchPublishers()
      if (fresh.data) setPublishers(fresh.data)
    }
    return saveErrorText(t, error)
  }, [publishers, t])

  const storeSources = useCallback(async (next: SourceConfig[]) => {
    if (!sources) return null
    const { data, error } = await saveSources(next, sources.version)
    if (data) {
      setSources(data)
      return null
    }
    if (isConfigFeedConflict(error)) {
      const fresh = await fetchSources()
      if (fresh.data) setSources(fresh.data)
    }
    return saveErrorText(t, error)
  }, [sources, t])

  if (isAdmin === false) {
    return (
      <div className="space-y-4" data-testid="settings-config-feed-page">
        <Section title={t('settings.nav.configFeed', 'Configuration subscription')}>
          <SectionNote>{t('settings.configFeed.adminOnly', 'Only Zone administrators can change these settings.')}</SectionNote>
        </Section>
      </div>
    )
  }

  const localTest = publishers?.local_test ?? sources?.local_test
  const localTestPresent = !!publishers?.local_test.present || !!sources?.local_test.present

  return (
    <div className="space-y-4" data-testid="settings-config-feed-page">
      <div className="space-y-1 px-1">
        <p className="text-sm leading-6" style={{ color: 'var(--cp-text)' }}>
          {t('settings.configFeed.intro', 'System services such as AI Center update part of their configuration from subscription addresses. Only content signed by a trusted publisher is used.')}
        </p>
        <p className="text-sm leading-6" style={{ color: 'var(--cp-muted)' }} data-testid="config-feed-effect-hint">
          {t('settings.configFeed.effectHint', 'Trust changes take effect at the next pull, or at once with “Check now” in AI Center.')}
        </p>
      </div>

      {loadFailed ? (
        <Section title={t('settings.nav.configFeed', 'Configuration subscription')}>
          <div className="flex flex-wrap items-center gap-2">
            <SectionNote tone="danger">{t('settings.configFeed.loadFailed', 'The subscription settings could not be loaded.')}</SectionNote>
            <Button size="small" variant="outlined" onClick={() => setReloadSeq((seq) => seq + 1)}>
              {t('settings.configFeed.retry', 'Retry')}
            </Button>
          </div>
        </Section>
      ) : !publishers || !sources ? (
        <SectionNote>{t('common.loading', 'Loading...')}</SectionNote>
      ) : (
        <>
          {localTest?.error ? (
            <Alert severity="warning">{t('settings.configFeed.localTestError', 'The local test file {{path}} could not be read: {{error}}', { path: localTest.path, error: localTest.error })}</Alert>
          ) : localTestPresent && localTest ? (
            <Alert severity="info">{t('settings.configFeed.localTestNote', 'Entries marked “Local test” come from {{path}} on this node and override the settings here. Delete that file to go back.', { path: localTest.path })}</Alert>
          ) : null}
          <PublishersSection view={publishers} onStore={storePublishers} />
          <SourcesSection view={sources} onStore={storeSources} />
        </>
      )}
    </div>
  )
}
