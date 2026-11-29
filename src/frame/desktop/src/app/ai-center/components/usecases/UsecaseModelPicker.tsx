import { useId, useMemo, useRef, useState } from 'react'
import { Autocomplete, TextField, type PopperProps } from '@mui/material'
import { useI18n } from '../../../../i18n/provider'
import { FALLBACK_LLM, modelChoices, usecaseModelParts, type ReasoningLevel, type UsecaseModelChoice, type UsecaseRow } from '../../datamodel/usecases'
import { vendorNames } from '../../datamodel/model-catalog'
import { useLocalModels, useProviders, useUsecaseRequirements } from '../../hooks/use-aicc-store'
import { fieldStyle } from '../policy/policy-labels'
import { useModelPriceText } from './usecase-labels'

type Option = UsecaseModelChoice | 'follow' | 'missing'

const levelNames: Record<ReasoningLevel, string> = {
  native: 'Model default', none: 'Off', minimal: 'Minimal', low: 'Low', medium: 'Medium',
  high: 'High', xhigh: 'Very high', max: 'Maximum', thinking: 'On',
}
const muted = { color: 'var(--cp-muted)' }

function InlineOptions({ open, children }: PopperProps) {
  if (!open) return null
  return <div role="presentation" className="mt-1">{typeof children === 'function' ? children({ placement: 'bottom' }) : children}</div>
}

export function UsecaseModelPicker({ row, value, onChange, ownModel, disabled, followHint, onPendingChange }: {
  row: UsecaseRow
  value: string
  onChange: (value: string) => void
  ownModel?: string
  disabled: boolean
  followHint: string
  onPendingChange: (pending: boolean) => void
}) {
  const { t } = useI18n()
  const modelLabelId = useId()
  const priceText = useModelPriceText()
  const providers = useProviders()
  const local = useLocalModels()
  const requirements = useUsecaseRequirements()
  const choices = useMemo(() => modelChoices(
    [...providers.filter((provider) => provider.config.enabled).flatMap((provider) => provider.inventory.models), ...local],
    row.api_type, row.usecase === FALLBACK_LLM ? undefined : requirements[row.usecase],
  ), [providers, local, row.api_type, row.usecase, requirements])
  const group = choices.find((option) => option.variants.some(({ model }) => model.exact_model === value))
  const missing = usecaseModelParts(ownModel ?? value)
  const selected: Option = group ?? (value === 'follow' ? 'follow' : 'missing')
  const variant = group?.variants.find(({ model }) => model.exact_model === value)
  const [query, setQuery] = useState<string | null>(null)
  const [open, setOpen] = useState(false)
  const highlighted = useRef<Option | null>(null)
  const label = (option: Option) => {
    if (option === 'follow') return t('aiCenter.usecases.follow', 'Use default settings')
    if (option === 'missing') return `${missing.name}@${missing.provider}`
    return `${option.name}@${option.provider}`
  }
  const options: Option[] = ['follow', ...(selected === 'missing' ? ['missing' as const] : []), ...choices]
  const needle = query?.trim().toLowerCase() ?? ''
  const matches = (option: Option) => {
    if (label(option).toLowerCase().includes(needle)) return true
    return typeof option !== 'string' && (
      (vendorNames[option.driver] ?? option.driver).toLowerCase().includes(needle)
      || option.variants.some(({ model }) => model.exact_model.toLowerCase().includes(needle))
    )
  }
  const apply = (exact: string) => {
    onChange(exact)
    setQuery(null)
    setOpen(false)
    onPendingChange(false)
  }
  const choose = (option: Option) => {
    if (option === 'missing') return
    if (option === 'follow') return apply('follow')
    const exact = option.variants.find(({ model }) => model.exact_model.toLowerCase() === needle)?.model
    apply(exact?.exact_model ?? (option === group ? value : option.variants[0].model.exact_model))
  }
  const confirmText = (allowPartial: boolean) => {
    if (!needle) return
    const exact = choices.flatMap((option) => option.variants).filter(({ model }) => model.exact_model.toLowerCase() === needle)
    if (exact.length === 1) return apply(exact[0].model.exact_model)
    const byName = choices.filter((option) => option.name.toLowerCase() === needle || label(option).toLowerCase() === needle)
    if (byName.length === 1) return choose(byName[0])
    if (allowPartial && byName.length === 0) {
      const filtered = options.filter((option) => option !== 'missing' && matches(option))
      if (filtered.length === 1) choose(filtered[0])
    }
  }

  return (
    <div className="flex min-w-0 flex-col gap-2">
      <label id={modelLabelId} htmlFor={`${modelLabelId}-input`} className="text-sm font-medium">{t('aiCenter.usecases.modelName', 'Model name')}</label>
      <Autocomplete<Option, false, true>
        id={`${modelLabelId}-input`}
        data-testid="usecase-model-picker"
        size="small"
        disableClearable
        disablePortal
        disabled={disabled}
        clearOnBlur={false}
        open={open}
        onOpen={() => setOpen(true)}
        onClose={(_, reason) => {
          setOpen(false)
          if (reason === 'escape') { setQuery(null); onPendingChange(false) }
        }}
        value={selected}
        options={options}
        getOptionLabel={label}
        getOptionKey={(option) => typeof option === 'string' ? option : option.variants[0].model.exact_model}
        getOptionDisabled={(option) => option === 'missing'}
        inputValue={query ?? label(selected)}
        filterOptions={(all) => query === null ? all : all.filter(matches)}
        onInputChange={(_, input, reason) => {
          if (reason !== 'input') return
          setQuery(input)
          highlighted.current = null
          onPendingChange(input !== label(selected))
        }}
        onChange={(_, option) => choose(option)}
        onHighlightChange={(_, option, reason) => { highlighted.current = reason === 'keyboard' ? option : null }}
        onKeyDown={(event) => {
          if (query === null || event.nativeEvent.isComposing || event.nativeEvent.keyCode === 229) return
          if (event.key === 'Escape') { setQuery(null); onPendingChange(false) }
          if (event.key === 'Enter') {
            event.defaultMuiPrevented = true
            event.preventDefault()
            if (open && highlighted.current) choose(highlighted.current)
            else confirmText(true)
          }
        }}
        openText={t('common.open', 'Open')} closeText={t('common.close', 'Close')}
        noOptionsText={t('aiCenter.models.noMatches', 'No matching models')}
        renderInput={(params) => <TextField {...params} placeholder={t('aiCenter.usecases.searchModel', 'Search models')}
          inputProps={{ ...params.inputProps, 'aria-labelledby': modelLabelId, 'data-dialog-autofocus': disabled ? undefined : '' }}
          onBlur={() => { if (query !== null) confirmText(false) }} />}
        renderOption={({ key, ...props }, option) => (
          <li {...props} key={key} onClick={option === selected ? () => choose(option) : props.onClick} data-testid="usecase-model-option" data-value={typeof option === 'string' ? option : label(option)}>
            <span className="flex min-w-0 flex-col">
              <span className="break-all text-sm">{typeof option === 'string' ? label(option) : option.name}</span>
              {typeof option !== 'string' && <span className="break-all text-xs" style={muted}>{vendorNames[option.driver] ?? option.driver} · {option.provider}</span>}
            </span>
          </li>
        )}
        slots={{ popper: InlineOptions }}
        slotProps={{
          listbox: { sx: { maxHeight: 'min(13rem, 26dvh)', overscrollBehavior: 'contain' } },
          paper: { elevation: 0, sx: { bgcolor: 'var(--cp-surface)', color: 'var(--cp-text)', border: '1px solid var(--cp-border)' } },
        }}
        sx={{
          '& .MuiInputBase-root': { color: 'var(--cp-text)', bgcolor: 'var(--cp-surface)' },
          '& .MuiOutlinedInput-notchedOutline': { borderColor: 'var(--cp-border)' },
          '& .MuiAutocomplete-popupIndicator': { color: 'var(--cp-muted)' },
        }}
      />
      {query !== null && query !== label(selected) && <p className="text-xs" style={muted}>
        {t('aiCenter.usecases.confirmModelChoice', 'Select a model or press Enter to confirm a single match.')}
      </p>}
      {selected === 'follow' && <p className="text-xs" style={muted}>{followHint}</p>}
      {selected === 'missing' && <p className="text-xs" style={{ color: 'var(--cp-warning)' }}>
        <span className="break-all font-mono">{ownModel ?? value}</span>{' · '}
        {t('aiCenter.usecases.ownModelUnavailable', 'Your current choice cannot be used.')}
      </p>}
      {!choices.length && <p className="text-xs" style={muted}>{t('aiCenter.usecases.noChoices', 'No model you can use fits this usecase. Add a Provider that offers one.')}</p>}
      {group && group.variants.some((item) => item.level && item.level !== 'native') && (
        <label className="flex flex-col gap-1.5 text-sm font-medium">
          {t('aiCenter.usecases.reasoningLevel', 'Reasoning level')}
          <select data-testid="usecase-reasoning-level" value={value} disabled={disabled || group.variants.length < 2}
            onChange={(event) => apply(event.target.value)} className="min-h-10 rounded-lg px-3 text-sm font-normal" style={fieldStyle}>
            {group.variants.map(({ level, model }) => (
              <option key={model.exact_model} value={model.exact_model}>{level && t(`aiCenter.usecases.effort.${level}`, levelNames[level])}</option>
            ))}
          </select>
        </label>
      )}
      {variant && <p className="text-xs" style={muted}>{priceText(variant.model) ?? t('aiCenter.usecases.priceUnknown', 'Price unknown')}</p>}
    </div>
  )
}
