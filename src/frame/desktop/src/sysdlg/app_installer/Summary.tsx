import { Package } from 'lucide-react'
import { useI18n } from '../../i18n/provider'
import { TrustPanel } from './TrustPanel'
import { formatBytes, localized, Notice, Row } from './ui'
import { kindLabelKey, landingKind, modelOwnIssue, packageBlockers, type InspectedPackage } from './session'
import type { PikgLandingKind } from './wire'

/**
 * What every confirmation page starts with: the package, where it lands and the version change, the security and risk
 * levels, the standards it declares, and why it cannot be installed when it cannot.
 */
export function PackageSummary({ pkg, expectKind, mayInstall }: { pkg: InspectedPackage; expectKind?: PikgLandingKind; mayInstall: boolean }) {
  const { t, locale } = useI18n()
  const { inspection } = pkg
  const doc = inspection.plan.app_doc
  const kind = landingKind(inspection)
  const landing = inspection.landing
  const summary = localized(doc.presentation?.summary, locale) ?? localized(doc.presentation?.description, locale)
  const title = localized(doc.presentation?.title, locale) ?? doc.show_name
  const blockers = packageBlockers(inspection)
  const upgradeFrom = inspection.status.upgrade_from
  const installed = landing?.installed ?? (upgradeFrom ? { version: upgradeFrom.version, app_doc_object_id: upgradeFrom.object_id } : null)
  const decision = landing?.version_decision ?? (upgradeFrom ? 'upgrade' : null)
  const rejection = landing?.version_rejection
  const warnings = (inspection.status.warnings ?? []).filter(warning => !modelOwnIssue(inspection, warning))
  return (
    <div className="space-y-4">
      <header className="flex items-start gap-3">
        <span className="flex size-12 shrink-0 items-center justify-center rounded-xl bg-[var(--cp-surface-2)] text-[var(--cp-accent)]"><Package size={22} aria-hidden /></span>
        <div className="min-w-0">
          <h2 className="break-words text-xl font-semibold" data-testid="app-installer-package-name">{title}</h2>
          <p className="mt-1 text-sm" data-testid="app-installer-package-kind" data-kind={kind}>
            v{inspection.plan.app.version} · {t(kindLabelKey(inspection))}
            {inspection.size || pkg.staged ? ` · ${formatBytes(inspection.size?.bytes ?? pkg.staged?.size, locale)}` : ''}
          </p>
          {summary ? <p className="mt-2 text-sm leading-6 text-[var(--cp-muted)]">{summary}</p> : null}
        </div>
      </header>
      {expectKind && expectKind !== kind ? (
        <Notice tone="warn" testId="app-installer-kind-mismatch">
          {t('appInstaller.kindMismatch', 'This package is a {{actual}}, not a {{expected}}.', { actual: t(kindLabelKey(inspection)), expected: t(`appInstaller.kind.${expectKind}`) })}
        </Notice>
      ) : null}
      {installed && decision === 'upgrade' ? (
        <Notice testId="app-installer-version-change" title={t('appInstaller.version.upgrade', 'Upgrade')}>
          {installed.version} → {inspection.plan.app.version}
          {inspection.status.interrupts_service ? <span className="mt-1 block" data-testid="app-installer-interrupts">{t('appInstaller.version.interrupts', 'The service stops while it is upgraded.')}</span> : null}
        </Notice>
      ) : decision === 'satisfied' ? (
        <Notice testId="app-installer-version-change" tone="ok" title={t('appInstaller.version.satisfied', 'This version is already installed')} />
      ) : decision === 'dev_overwrite' ? (
        <Notice testId="app-installer-version-change" tone="warn" title={t('appInstaller.version.devOverwrite', 'Same version, different content')}>
          {t('appInstaller.version.devOverwriteHint', 'A local development package replaces the installed copy of the same version; the record says so.')}
        </Notice>
      ) : decision === 'rollback_to_previous' ? (
        <Notice testId="app-installer-version-change" tone="warn" title={t('appInstaller.version.rollback', 'Back to the previous version')}>
          {installed?.version} → {inspection.plan.app.version}
        </Notice>
      ) : null}
      {blockers.length ? (
        <div data-testid="app-installer-blockers" className="space-y-2">
          {blockers.map(code => (
            <Notice key={code} tone="danger" title={t(`appInstaller.blocker.${code}`, code)}>
              {code === 'size_exceeded' && inspection.size ? t('appInstaller.blocker.sizeDetail', '{{size}} of at most {{limit}}', { size: formatBytes(inspection.size.bytes, locale), limit: formatBytes(inspection.size.limit_bytes, locale) }) : null}
              {code.startsWith('version_') && rejection ? (rejection.code === 'downgrade'
                ? `${rejection.installed} → ${rejection.offered}`
                : rejection.version) : code.startsWith('version_') && installed ? t('appInstaller.blocker.installedVersion', 'Installed: {{version}}', { version: installed.version }) : null}
            </Notice>
          ))}
        </div>
      ) : null}
      {!mayInstall ? (
        <Notice tone="warn" testId="app-installer-admin-required" title={t('appInstaller.adminRequired', 'An administrator needs to install this package')}>
          {t('appInstaller.adminRequiredHint', 'Only a Zone administrator can install packages for now. Send the package to an administrator, or ask one to sign in here.')}
        </Notice>
      ) : null}
      <TrustPanel inspection={inspection} />
      {inspection.standards?.length ? (
        <section data-testid="app-installer-standards" className="flex flex-wrap gap-2">
          {inspection.standards.map(standard => (
            <span key={`${standard.standard}:${standard.subject ?? ''}`} data-declared={standard.declared} className="max-w-full break-words rounded-full border border-[var(--cp-border)] px-3 py-1 text-xs">
              {t(`appInstaller.standard.${standard.standard}`, standard.standard)}
              {standard.subject ? ` · ${standard.subject}` : ''}
              {standard.declared ? '' : ` · ${t('appInstaller.standard.undeclared', 'not declared')}`}
              {standard.missing.length ? ` · ${t('appInstaller.standard.missing', 'missing {{items}}', { items: standard.missing.join(', ') })}` : ''}
            </span>
          ))}
        </section>
      ) : null}
      {warnings.length ? (
        <ul className="space-y-1 text-xs text-[var(--cp-muted)]">{warnings.map((warning, index) => <li key={index}>{warning}</li>)}</ul>
      ) : null}
      <details data-testid="app-installer-identity" className="rounded-xl border border-[var(--cp-border)] px-4">
        <summary className="min-h-11 cursor-pointer py-3 text-sm font-semibold">{t('app22.check.identity')}</summary>
        <dl className="pb-2">
          <Row label={t('app22.identity.appDid')}><code className="break-all text-xs">{inspection.plan.app.did}</code></Row>
          <Row label={t('app22.identity.appDocId')}><code className="break-all text-xs">{inspection.plan.app.object_id}</code></Row>
          {pkg.staged ? <Row label={t('appInstaller.identity.digest', 'Package digest')}><code className="break-all text-xs">{pkg.staged.pikg_digest}</code></Row> : null}
          <Row label={t('appInstaller.identity.file', 'File')}>{pkg.name}</Row>
          {doc.author ? <Row label={t('appInstaller.identity.declaredAuthor', 'Author named in the package')}><code className="break-all text-xs">{doc.author}</code></Row> : null}
        </dl>
        <p className="pb-3 text-xs leading-5 text-[var(--cp-muted)]">{t('appInstaller.identity.declaredHint', 'Names written inside a package are not checked; the signer above is.')}</p>
      </details>
    </div>
  )
}
