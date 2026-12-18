/* ── Agent templates: install another, and the library with who uses what (U7) ── */

import { useState } from 'react'
import { Alert, Button } from '@mui/material'
import { PackagePlus, RefreshCw, Trash2, Upload } from 'lucide-react'
import { LoadingOrb } from '../../components/LoadingOrb'
import { useI18n } from '../../i18n/provider'
import { useSudoByPassword } from '../../components/sudo'
import { useOpenPikgInstaller } from '../../sysdlg/app_installer/open'
import { deleteAgentTemplate, type AgentTemplate } from '../../api/user_mgr'
import type { TemplatesState } from './hooks'
import { errorMessage } from './model'
import { StatusPill } from './ui'

function templateName(template: AgentTemplate) {
  return template.show_name || template.name
}

/** Opens the system installer dialog for an Agent template package; resolves with what was installed. */
function useInstallAgentTemplate() {
  const open = useOpenPikgInstaller()
  return async () => {
    const result = await open({ pick: true, expectKind: 'agent_template' })
    return result.action === 'installed' ? result : null
  }
}

export function InstallTemplateButton({ onInstalled }: { onInstalled: (notice: string, templateId?: string) => void }) {
  const { t } = useI18n()
  const install = useInstallAgentTemplate()
  const [busy, setBusy] = useState(false)
  return (
    <div className="space-y-1.5" data-testid="agent-setup-install-template">
      <Button
        size="small"
        variant="outlined"
        disabled={busy}
        startIcon={busy ? <LoadingOrb size={13} decorative /> : <PackagePlus size={14} />}
        onClick={async () => {
          setBusy(true)
          try {
            const installed = await install()
            if (installed) {
              onInstalled(
                t('agentTemplates.installed', undefined, { name: installed.app_id, version: installed.version }),
                installed.detail ?? `installed:${installed.app_id}`,
              )
            }
          } finally {
            setBusy(false)
          }
        }}
      >
        {t('agentTemplates.install')}
      </Button>
      <p className="text-[12px] leading-5 text-[color:var(--cp-muted)]">{t('agentTemplates.installHint')}</p>
    </div>
  )
}

function TemplateRow({ template, onChanged }: { template: AgentTemplate; onChanged: (notice: string) => void }) {
  const { t, locale } = useI18n()
  const requestSudo = useSudoByPassword()
  const install = useInstallAgentTemplate()
  const [confirming, setConfirming] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const name = templateName(template)
  const users = template.used_by ?? []
  const installed = template.source === 'installed'
  const level = template.pikg?.security_level

  const remove = async () => {
    setBusy(true)
    setError(null)
    try {
      const grant = await requestSudo({
        appid: 'control-panel',
        aud: 'agent.template.delete',
        title: t('agentTemplates.deleteSudoTitle'),
        reason: t('agentTemplates.deleteSudoReason', undefined, { name }),
        confirmLabel: t('agentTemplates.delete'),
      })
      if (!grant) return
      const { data, error: failure } = await deleteAgentTemplate(template.template_id, { sessionToken: grant.sessionToken })
      if (!data) {
        setError(t('agentTemplates.deleteFailed', undefined, { detail: errorMessage(failure) }))
        return
      }
      setConfirming(false)
      onChanged(t('agentTemplates.deleted', undefined, { name }))
    } catch (failure) {
      setError(t('agentTemplates.deleteFailed', undefined, { detail: errorMessage(failure) }))
    } finally {
      setBusy(false)
    }
  }

  return (
    <li className="space-y-2 px-3 py-3" data-testid="agent-template-row" data-template-id={template.template_id}>
      <div className="flex flex-wrap items-center gap-2">
        <span className="min-w-0 break-words text-sm font-semibold text-[color:var(--cp-text)]">{name}</span>
        <StatusPill tone={installed ? 'accent' : 'muted'}>
          {t(installed ? 'agentSetup.template.sourceInstalled' : 'agentSetup.template.sourceBundled')}
        </StatusPill>
        {template.version ? <StatusPill tone="muted">{t('agentTemplates.version', undefined, { version: template.version })}</StatusPill> : null}
        {level ? <StatusPill tone={level === 'unsigned' || level === 'stranger' ? 'warning' : 'muted'}>{t(`agentTemplates.level.${level}`)}</StatusPill> : null}
      </div>
      <p className="break-all text-[12px] leading-5 text-[color:var(--cp-muted)]">
        {template.template_id}
        {template.installed_at ? ` · ${t('agentTemplates.installedAt', undefined, { date: new Date(template.installed_at * 1000).toLocaleDateString(locale) })}` : ''}
        {template.pikg?.signer_did ? ` · ${t('agentTemplates.signer', undefined, { signer: template.pikg.signer_did })}` : ''}
      </p>
      {template.error ? <Alert severity="warning">{t('agentTemplates.broken', undefined, { detail: template.error })}</Alert> : null}
      <div className="text-[12px] leading-5 text-[color:var(--cp-text)]" data-testid="agent-template-users">
        {users.length === 0 ? (
          <span className="text-[color:var(--cp-muted)]">{t('agentTemplates.unused')}</span>
        ) : (
          <>
            <span className="text-[color:var(--cp-muted)]">{t('agentTemplates.usedBy')}: </span>
            {users.map((user, index) => (
              <span key={user.agent_id}>
                {index > 0 ? ', ' : ''}
                {user.display_name} ({user.follows_template ? t('agentTemplates.follows') : t('agentTemplates.pinnedAt', undefined, { version: user.version })}
                {user.update_available ? ` · ${t('agentTemplates.updateWaiting')}` : ''})
              </span>
            ))}
          </>
        )}
      </div>
      {installed ? (
        <div className="flex flex-wrap gap-2">
          <Button
            size="small"
            variant="text"
            startIcon={<Upload size={14} />}
            onClick={async () => {
              const result = await install()
              if (result) onChanged(t('agentTemplates.installed', undefined, { name: result.app_id, version: result.version }))
            }}
          >
            {t('agentTemplates.update')}
          </Button>
          {template.deletable ? (
            <Button size="small" variant="text" color="error" startIcon={<Trash2 size={14} />} disabled={busy} onClick={() => setConfirming(true)}>
              {t('agentTemplates.delete')}
            </Button>
          ) : null}
        </div>
      ) : null}
      {installed && !template.deletable && users.length > 0 ? (
        <p className="text-[12px] leading-5 text-[color:var(--cp-muted)]">
          {t('agentTemplates.deleteInUse', undefined, { names: users.map((user) => user.display_name).join(', ') })}
        </p>
      ) : null}
      {confirming ? (
        <div className="space-y-2 rounded-[12px] border px-3 py-2" style={{ borderColor: 'color-mix(in srgb, var(--cp-danger) 28%, var(--cp-border))' }}>
          <p className="text-[13px] text-[color:var(--cp-text)]">{t('agentTemplates.deleteConfirm', undefined, { name })}</p>
          <div className="flex flex-wrap gap-2">
            <Button size="small" variant="text" disabled={busy} onClick={() => setConfirming(false)}>{t('common.cancel')}</Button>
            <Button
              size="small"
              color="error"
              disabled={busy}
              startIcon={busy ? <LoadingOrb size={13} decorative /> : <Trash2 size={14} />}
              onClick={() => void remove()}
              data-testid="agent-template-delete-confirm"
            >
              {t('agentTemplates.delete')}
            </Button>
          </div>
        </div>
      ) : null}
      {error ? <Alert severity="error">{error}</Alert> : null}
    </li>
  )
}

/** Every template the caller can build an Agent from, with its source, version and the Agents that use it. */
export function AgentTemplateList({ templates, onReload, showInstall = true }: { templates: TemplatesState; onReload: () => void; showInstall?: boolean }) {
  const { t } = useI18n()
  const [notice, setNotice] = useState<string | null>(null)
  const changed = (message: string) => {
    setNotice(message)
    onReload()
  }
  return (
    <div className="space-y-3" data-testid="agent-template-list">
      {showInstall ? <InstallTemplateButton onInstalled={changed} /> : null}
      {notice ? <Alert severity="success" onClose={() => setNotice(null)}>{notice}</Alert> : null}
      {templates.status === 'loading' ? (
        <p role="status" className="flex items-center gap-2 text-sm text-[color:var(--cp-muted)]">
          <LoadingOrb size={14} decorative />
          {t('agentSetup.template.loading')}
        </p>
      ) : templates.status === 'error' ? (
        <Alert severity="error" action={<Button size="small" variant="text" startIcon={<RefreshCw size={13} />} onClick={onReload}>{t('common.retry')}</Button>}>
          {t('agentSetup.template.loadFailed', undefined, { detail: templates.error.detail })}
        </Alert>
      ) : templates.templates.length === 0 ? (
        <p className="text-sm text-[color:var(--cp-muted)]">{t('agentTemplates.list.empty')}</p>
      ) : (
        <ul className="divide-y divide-[var(--cp-border)] rounded-[14px] border border-[var(--cp-border)]">
          {templates.templates.map((template) => (
            <TemplateRow key={template.template_id} template={template} onChanged={changed} />
          ))}
        </ul>
      )}
      <p className="text-[12px] leading-5 text-[color:var(--cp-muted)]">{t('agentTemplates.builtIn')}</p>
    </div>
  )
}
