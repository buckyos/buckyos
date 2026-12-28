import { useState } from 'react'
import { useI18n } from '../../../../i18n/provider'
import { formatBytes } from '../../../settings/components/shared/format'
import {
  contextMemoryMb, parseContext, slotWindow,
  type LmCatalogEntry, type LmDeployOption, type LmModelEntry, type ModelRunDefaults,
} from '../../datamodel/local-models'
import { localContextPreview, type LocalUsecaseFit, type ModelCardView } from '../../datamodel/model-catalog'
import { useUsecaseName } from '../usecases/usecase-labels'
import { mbBytes } from './local-format'

const muted = { color: 'var(--cp-muted)' }

export function LocalContext({ card, model, variant, option, onSave, saving }: {
  card?: ModelCardView
  model?: LmModelEntry
  variant?: Pick<LmCatalogEntry, 'mode' | 'defaults' | 'fits'>
  option?: Pick<LmDeployOption, 'need_mb' | 'unsupported_features'> | null
  onSave?: (config: ModelRunDefaults) => void
  saving?: boolean
}) {
  const { t, locale } = useI18n()
  const name = useUsecaseName()
  const requirements = card?.usecaseRequirements ?? {}
  const [ctx, setCtx] = useState<string>()
  const [parallel, setParallel] = useState<string>()
  const initial = model?.settings ?? variant?.defaults
  if ((model?.mode ?? variant?.mode) !== 'chat') return null
  if (!initial?.ctx_size || !initial.parallel) return <p className="mt-1 text-xs" style={muted}>{t('aiCenter.local.context.unknown')}</p>

  const total = ctx ?? String(initial.ctx_size)
  const slots = parallel ?? String(initial.parallel)
  const config = onSave ? parseContext(total, slots) : initial
  const changed = config && (config.ctx_size !== initial.ctx_size || config.parallel !== initial.parallel)
  const preview = config && localContextPreview(card, config, model ? model.unsupported_features : option?.unsupported_features, requirements)
  const memory = model && config && config.ctx_size !== initial.ctx_size
    ? model.mem_mb?.base ? contextMemoryMb(model.mem_mb, config.ctx_size) : undefined
    : model?.need_mb ?? option?.need_mb ?? variant?.fits[0]?.need_mb
  const number = (value: number) => value.toLocaleString(locale)
  const target = preview?.visionTarget
  const featured = card?.metadata.capabilities?.vision === true ? preview?.vision : undefined
  const others = preview?.uses.filter((use) => use !== featured) ?? []
  const line = (use: LocalUsecaseFit) => {
    const text = use.fit === 'short'
      ? t('aiCenter.local.context.short', undefined, { required: number(use.required), gap: number(use.gap) })
      : use.fit === 'unsupported' && requirements[use.path].vision && !preview?.imageInput
      ? t('aiCenter.local.context.noVision')
      : t(`aiCenter.local.context.${use.fit}`)
    return <div key={use.path} className="flex flex-wrap items-baseline gap-x-2" data-usecase={use.path} data-fit={use.fit}>
      <span className="inline-flex flex-wrap items-center gap-x-1.5">
        <span className="h-1.5 w-1.5 shrink-0 rounded-full" style={{ background: use.fit === 'fits' ? 'var(--cp-success)' : use.fit === 'short' ? 'var(--cp-warning)' : 'var(--cp-muted)' }} />
        {name(use.path)} <span className="aic-id" style={muted}>{use.path}</span>
      </span>
      <span style={use.fit === 'short' ? undefined : muted}>{text}</span>
    </div>
  }

  return <div className="mt-1 flex min-w-0 flex-col gap-1 text-xs leading-5" data-testid="local-context"
    data-window={preview?.window} data-memory-mb={memory}>
    {onSave && <div className="flex flex-wrap items-end gap-3">
      <label className="flex flex-col gap-1">
        <span style={muted}>{t('aiCenter.local.context.total')}</span>
        <input className="aic-field aic-q-touch w-36" data-testid="local-context-size" inputMode="numeric" value={total}
          aria-invalid={!config} disabled={saving} onChange={(event) => setCtx(event.target.value)} />
      </label>
      <label className="flex flex-col gap-1">
        <span style={muted}>{t('aiCenter.local.context.slots')}</span>
        <input className="aic-field aic-q-touch w-24" data-testid="local-parallel" inputMode="numeric" value={slots}
          aria-invalid={!config} disabled={saving} onChange={(event) => setParallel(event.target.value)} />
      </label>
    </div>}
    {onSave && <p style={muted}>{t('aiCenter.local.context.hint')}</p>}
    {config && preview ? <>
      <div aria-live="polite">
        <div className="flex flex-wrap items-baseline gap-x-2" style={muted}>
          {!model && <span>{t('aiCenter.local.context.default')}</span>}
          <span className="aic-num font-medium" style={{ color: 'var(--cp-text)' }}>{t('aiCenter.local.context.window', undefined, { count: number(preview.window) })}</span>
          <span>{t('aiCenter.local.context.split', undefined, { total: number(config.ctx_size), slots: number(config.parallel) })}</span>
          {preview.window < slotWindow(config) && <span>{t('aiCenter.local.context.limit')}</span>}
          {model && <span>{memory ? t('aiCenter.local.context.memory', undefined, { size: formatBytes(mbBytes(memory), locale) }) : t('aiCenter.local.context.unknownMemory')}</span>}
        </div>
        {featured && line(featured)}
        {!preview.uses.length && <p style={muted}>{t('aiCenter.local.context.unknown')}</p>}
      </div>
      {onSave && target && <button type="button" className="aic-link min-h-8 self-start text-start" disabled={saving}
        data-testid="local-context-vision" onClick={() => setCtx(String(target))}>
        {t('aiCenter.local.context.adapt', undefined, { total: number(target) })}
      </button>}
      {others.length > 0 && <details>
        <summary className="min-h-8 cursor-pointer py-1.5" style={muted}>{t('aiCenter.local.context.more')}</summary>
        <p className="mb-1" style={muted}>{t('aiCenter.local.context.preview')}</p>
        {others.map(line)}
      </details>}
      {onSave && changed && <div className="flex flex-wrap items-center gap-2">
        <button type="button" className="aic-btn aic-q-touch" data-size="sm" data-testid="local-context-save" disabled={saving}
          onClick={() => onSave(config)}>{t('aiCenter.local.context.save')}</button>
        <span style={muted}>{t('aiCenter.local.context.reload')}</span>
      </div>}
    </> : <p className="aic-ink-error" role="alert">{t('aiCenter.local.context.invalid')}</p>}
  </div>
}
