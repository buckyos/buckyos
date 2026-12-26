import { useI18n } from '../../i18n/provider'
import { readableZoneFolder } from './pick'
import { localized } from './ui'
import type { WireAppDoc, WireInstallParams } from './wire'

/** The folders an App asks for and which one it gets: what is in the App (`path`) is not where the files are. */
export function FolderList({ tips, params }: { tips: NonNullable<WireAppDoc['service_config_tips']>; params: WireInstallParams }) {
  const { t, locale } = useI18n()
  const folders = (['external', 'data', 'local_cache'] as const).flatMap(kind =>
    Object.entries(tips[`${kind}_mount_points`] ?? {}).map(([path, tip]) => ({ kind, path, tip, target: params[`${kind}_mount_points`]?.[path]?.target_path })))
  if (!folders.length) return <p className="text-sm text-[var(--cp-muted)]">{t('appInstaller.folders.none', 'It asks for no folder.')}</p>
  return (
    <ul className="space-y-2 text-sm" data-testid="app-installer-folders">
      {folders.map(({ kind, path, tip, target }) => (
        <li key={`${kind}:${path}`} className="break-all">
          {kind === 'local_cache' ? t('app22.mount.local_cache')
            : target ? readableZoneFolder(target)
              : t('appInstaller.folders.unset', 'No folder yet: you choose one on the next page')}
          {tip?.access ? ` · ${t(`app22.access.${tip.access}`, tip.access)}` : ''}
          <span className="block text-xs text-[var(--cp-muted)]">{t('appInstaller.folders.seenAs', 'The App sees it as {{path}}', { path })}</span>
          {localized(tip?.reason, locale) ? <span className="block text-xs text-[var(--cp-muted)]">{localized(tip?.reason, locale)}</span> : null}
        </li>
      ))}
    </ul>
  )
}
