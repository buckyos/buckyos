import type { ReactNode } from 'react'
import { Plus } from 'lucide-react'
import { useI18n } from '../../../../i18n/provider'
import { ProviderCard } from './ProviderCard'
import type { ProviderView } from '../../../../api/aicc_mgr'

interface ProviderListProps {
  providers: ProviderView[]
  selectedId: string | null
  onSelect: (id: string) => void
  onAdd: () => void
  footer?: ReactNode
}

export function ProviderList({ providers, selectedId, onSelect, onAdd, footer }: ProviderListProps) {
  const { t } = useI18n()

  return (
    <div className="flex flex-col gap-0.5">
      {providers.map((p) => (
        <ProviderCard
          key={p.config.id}
          provider={p}
          selected={selectedId === p.config.id}
          onClick={() => onSelect(p.config.id)}
        />
      ))}
      <button
        type="button"
        onClick={onAdd}
        className="mt-1 flex min-h-10 items-center gap-3 rounded-lg px-3 text-sm transition-colors hover:bg-[color:var(--aic-hover)]"
        style={{ color: 'var(--cp-muted)' }}
      >
        <Plus size={16} strokeWidth={1.5} />
        {t('aiCenter.providers.addProvider', 'Add Provider')}
      </button>
      {footer && (
        <div className="mt-4">
          {footer}
        </div>
      )}
    </div>
  )
}
