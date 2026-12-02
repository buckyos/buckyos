/* ── Agent templates of the Zone administrator's library (U7) ── */

import { useI18n } from '../../../../i18n/provider'
import { useAgentTemplates } from '../../../agent-setup/hooks'
import { AgentTemplateList } from '../../../agent-setup/AgentTemplateList'

export function AgentTemplatesPage() {
  const { t } = useI18n()
  const templates = useAgentTemplates()
  return (
    <div className="space-y-4" data-testid="agent-templates-page">
      <div>
        <h2 className="font-display text-lg font-semibold text-[color:var(--cp-text)]">{t('agentTemplates.list.title')}</h2>
        <p className="mt-1 text-[13px] leading-5 text-[color:var(--cp-muted)]">{t('agentTemplates.list.description')}</p>
      </div>
      <AgentTemplateList templates={templates.state} onReload={templates.reload} />
    </div>
  )
}
