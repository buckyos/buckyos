import { Button } from '@mui/material'
import { useEffect, useState } from 'react'
import { useI18n } from '../../../i18n/provider'
import { useSourceAppTitle } from '../../../transfer/names'
import { installFileBrowserData } from '../../filebrowser/data/install'
import { permissionSource, type AppGrantView } from '../../filebrowser/data/permissions'
import { toUiError, type UiError } from '../../filebrowser/data/state'
import { formatDateTime } from './shared/format'
import { ListCard, Section, SectionNote, StatusBadge } from './shared/Section'

function GrantCard({ grant, busy, onRevoke }: { grant: AppGrantView; busy: boolean; onRevoke: () => void }) {
  const { t, locale } = useI18n()
  const title = useSourceAppTitle(grant.app)
  return (
    <ListCard testId={`app-folder-access-${grant.app}`}>
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div className="min-w-0 flex-1">
          <p className="flex flex-wrap items-center gap-2 text-sm font-medium" style={{ color: 'var(--cp-text)' }}>
            {title}
            <StatusBadge status="neutral" label={grant.ops.includes('read') ? t('settings.appAccess.read', 'Read') : t('settings.appAccess.list', 'Names, sizes and dates only')} />
          </p>
          <p className="mt-1 break-all font-mono text-sm" style={{ color: 'var(--cp-text)' }}>{grant.path}</p>
          <p className="mt-1 text-xs" style={{ color: 'var(--cp-muted)' }}>
            {t('settings.appAccess.until', '{{app}} · until {{when}}', { app: grant.app, when: formatDateTime(grant.expiresAt, locale) })}
          </p>
        </div>
        <Button size="small" color="error" disabled={busy} onClick={onRevoke} data-testid={`app-folder-access-revoke-${grant.app}`}>{t('settings.appAccess.revoke', 'End access')}</Button>
      </div>
    </ListCard>
  )
}

/** Folders the user lets Apps read as themselves, also while the user is away; each can be taken back alone. */
export function AppFolderAccess() {
  const { t } = useI18n()
  const [grants, setGrants] = useState<AppGrantView[] | null>(null)
  const [error, setError] = useState<UiError | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  const [reload, setReload] = useState(0)

  useEffect(() => {
    installFileBrowserData()
    let alive = true
    permissionSource()?.listAppGrants()
      .then((list) => { if (alive) setGrants(list) })
      .catch((err: unknown) => { if (alive) setError(toUiError(err)) })
    return () => { alive = false }
  }, [reload])

  const revoke = async (grant: AppGrantView) => {
    setBusy(grant.id)
    setError(null)
    try {
      await permissionSource()?.revokeAppGrant(grant.id)
    } catch (err) {
      setError(toUiError(err))
    } finally {
      setBusy(null)
      setReload((n) => n + 1)
    }
  }

  return (
    <Section
      title={t('settings.appAccess.title', 'Folders apps can read')}
      description={t('settings.appAccess.description', 'You allowed these apps to read a folder by themselves, even when you are away. Ending access takes effect within a minute.')}
      testId="settings-app-folder-access"
    >
      {error && <SectionNote tone="danger">{t(error.messageKey, error.fallback)}</SectionNote>}
      {!grants && !error && <SectionNote>{t('settings.filePermissions.loading', 'Loading…')}</SectionNote>}
      {grants?.length === 0 && <SectionNote>{t('settings.appAccess.empty', 'No app has been given a folder.')}</SectionNote>}
      <div className="space-y-2">
        {grants?.map((grant) => <GrantCard key={grant.id} grant={grant} busy={busy === grant.id} onRevoke={() => void revoke(grant)} />)}
      </div>
    </Section>
  )
}
