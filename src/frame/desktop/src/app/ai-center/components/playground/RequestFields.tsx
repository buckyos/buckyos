import { useEffect, useId, useRef, useState } from 'react'
import { Plus, Trash2 } from 'lucide-react'
import { useI18n } from '../../../../i18n/provider'
import { fieldDefault, fieldsDefault, record, type JsonObject, type PlaygroundField } from '../../datamodel/playground'

import { checkboxClass, controlClass, monoStyle, nestClass, nestStyle, rowClass } from './styles'
import { importPlaygroundResource } from '../../api/resourceImport'

const MAX_FILE_BYTES = 20 * 1024 * 1024

function JsonInput({ value, onChange, label }: { value: unknown; onChange: (value: unknown) => void; label: string }) {
  const [draft, setDraft] = useState<string | null>(null)
  const [invalid, setInvalid] = useState(false)
  const { t } = useI18n()
  return <div className="flex min-w-0 flex-col gap-1">
    <textarea aria-label={label} className={controlClass} style={monoStyle} rows={5} value={draft ?? JSON.stringify(value, null, 2)} onChange={(event) => {
      setDraft(event.target.value)
      try { onChange(JSON.parse(event.target.value)); setInvalid(false) } catch { setInvalid(true) }
      event.target.setCustomValidity((() => { try { JSON.parse(event.target.value); return '' } catch { return t('aiCenter.playground.invalidJson') } })())
    }} />
    {invalid && <p role="alert" className="aic-ink-error text-xs">{t('aiCenter.playground.invalidJson')}</p>}
  </div>
}

function ResourceInput({ field, value, onChange, label }: { field: PlaygroundField; value: unknown; onChange: (value: unknown) => void; label: string }) {
  const { t } = useI18n()
  const ref = record(value)
  const [upload, setUpload] = useState(false)
  const [reading, setReading] = useState(false)
  const [error, setError] = useState('')
  const generation = useRef(0)
  const abort = useRef<AbortController | null>(null)
  const [selectedFile, setSelectedFile] = useState<File | null>(null)
  const fileInput = useRef<HTMLInputElement | null>(null)
  const [percent, setPercent] = useState(0)
  const latestOnChange = useRef(onChange)
  useEffect(() => { latestOnChange.current = onChange }, [onChange])
  useEffect(() => () => { generation.current++; abort.current?.abort() }, [])
  const mode = upload ? 'file' : String(ref.kind ?? 'url')
  const mimes = field.accept?.startsWith('audio') ? ['audio/mpeg', 'audio/wav', 'audio/ogg', 'audio/flac'] : field.accept?.startsWith('video') ? ['video/mp4', 'video/webm'] : ['image/png', 'image/jpeg', 'image/webp', 'application/pdf', 'text/plain']
  const importFile = async (file: File, input?: HTMLInputElement) => {
    abort.current?.abort()
    input?.setCustomValidity('')
    const controller = new AbortController()
    abort.current = controller
    setSelectedFile(file)
    const current = ++generation.current
    setError(''); setReading(true); setPercent(0)
    onChange({ kind: 'named_object', obj_id: '' })
    try {
      if (file.size === 0 || file.size > MAX_FILE_BYTES) throw new Error(t('aiCenter.playground.fileSize'))
      const objectId = await importPlaygroundResource(file, controller.signal, next => { if (current === generation.current) setPercent(next) })
      if (current === generation.current) { latestOnChange.current({ kind: 'named_object', obj_id: objectId }); input?.setCustomValidity('') }
    } catch (error) {
      if (current === generation.current) { const message = error instanceof Error ? error.message : String(error); setError(message); input?.setCustomValidity(message) }
    } finally { if (current === generation.current) setReading(false) }
  }
  return <div className="flex min-w-0 flex-col gap-2">
    <select aria-label={`${label} ${t('aiCenter.playground.inputMode')}`} className={controlClass} value={mode} onChange={(event) => {
      generation.current++; abort.current?.abort(); setReading(false); setError(''); setUpload(event.target.value === 'file')
      onChange(event.target.value === 'url' ? { kind: 'url', url: '' } : event.target.value === 'named_object' ? { kind: 'named_object', obj_id: '' } : { kind: 'base64', mime: mimes[0], data_base64: '' })
    }}>
      <option value="url">URL</option><option value="base64">Base64</option><option value="file">{t('aiCenter.playground.upload')}</option><option value="named_object">{t('aiCenter.playground.namedObject')}</option>
    </select>
    {mode === 'url' && <input aria-label={`${label} URL`} type="url" className={controlClass} placeholder="https://" value={String(ref.url ?? '')} onChange={(event) => onChange({ ...ref, url: event.target.value })} />}
    {mode === 'named_object' && <input aria-label={`${label} Object ID`} className={controlClass} style={monoStyle} value={String(ref.obj_id ?? '')} onChange={(event) => onChange({ ...ref, obj_id: event.target.value })} />}
    {mode === 'base64' && <select aria-label={`${label} MIME`} className={controlClass} value={String(ref.mime ?? mimes[0])} onChange={(event) => onChange({ ...ref, mime: event.target.value })}>
      {[...new Set([...mimes, ...(ref.mime ? [String(ref.mime)] : [])])].map((mime) => <option key={mime}>{mime}</option>)}
    </select>}
    {mode === 'base64' && <textarea aria-label={`${label} Base64`} className={controlClass} style={monoStyle} rows={3} value={String(ref.data_base64 ?? '')} onChange={(event) => {
      const raw = event.target.value.trim()
      const data = /^data:([^;,]+);base64,([\s\S]*)$/.exec(raw)
      onChange({ kind: 'base64', mime: data?.[1] ?? ref.mime, data_base64: (data?.[2] ?? raw).replace(/\s/g, '') })
    }} />}
    {mode === 'file' && <>
      <input ref={fileInput} aria-label={`${label} ${t('aiCenter.playground.upload')}`} type="file" accept={field.accept} className={`${controlClass} !py-1 file:mr-3 file:min-h-7 file:rounded-md file:border-0 file:bg-[color:var(--cp-surface-2)] file:px-2.5 file:text-[13px] file:text-[color:var(--cp-text)]`} onChange={async (event) => {
        const input = event.currentTarget
        const file = input.files?.[0]
        if (!file) return
        input.setCustomValidity('')
        await importFile(file, input)
      }} />
      <p className="text-xs" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.playground.fileHint')}</p>
    </>}
    {reading && <p role="status" className="flex flex-wrap items-center gap-2 text-[13px]" style={{ color: 'var(--cp-muted)' }}><span className="aic-num">{t('aiCenter.playground.reading')} {percent}%</span> <button type="button" className="aic-btn aic-btn-ghost" data-size="sm" onClick={() => abort.current?.abort()}>{t('common.cancel')}</button></p>}
    {error && selectedFile && mode === 'file' && <button type="button" className="aic-btn self-start" data-size="sm" onClick={() => void importFile(selectedFile, fileInput.current ?? undefined)}>{t('common.retry')}</button>}
    {mode === 'file' && !reading && ref.kind === 'named_object' && typeof ref.obj_id === 'string' && ref.obj_id && <p className="aic-id text-xs" style={{ color: 'var(--cp-muted)' }}>{String(ref.obj_id)}</p>}
    {error && <p role="alert" className="aic-ink-error text-xs">{error}</p>}
  </div>
}

export function RequestFields({ fields, value, onChange, path = '' }: { fields: PlaygroundField[]; value: JsonObject; onChange: (value: JsonObject) => void; path?: string }) {
  return <div className="flex min-w-0 flex-col gap-1">{fields.map((field) => <RequestField key={field.key} field={field} value={value[field.key]} path={path ? `${path}.${field.key}` : field.key} onChange={(next) => {
    const copy = { ...value }
    if (next === undefined) delete copy[field.key]
    else copy[field.key] = next
    onChange(copy)
  }} />)}</div>
}

function RequestField({ field, value, onChange, path }: { field: PlaygroundField; value: unknown; onChange: (value: unknown) => void; path: string }) {
  const { t } = useI18n()
  const id = useId()
  if (field.required && value === undefined) value = fieldDefault(field)
  const label = t(`aiCenter.playground.field.${field.key}`, field.key || path)
  const present = value !== undefined && (value !== null || field.nullable)
  const nested = Boolean(field.key) && ['object', 'resource'].includes(field.kind)
  let editor: React.ReactNode
  if (field.nullable && value === null) editor = <JsonInput value={value} onChange={onChange} label={path} />
  else if (field.kind === 'resource') editor = <ResourceInput field={field} value={value} onChange={onChange} label={path} />
  else if (field.kind === 'json' || (field.kind === 'text' && typeof value === 'object' && value !== null)) editor = <JsonInput value={value} onChange={onChange} label={path} />
  else if (field.kind === 'object') editor = <RequestFields fields={field.fields ?? []} value={record(value)} onChange={onChange} path={path} />
  else if (field.kind === 'union') {
    const obj = record(value)
    const variant = String(obj[field.discriminator!])
    editor = <div className="flex min-w-0 flex-col gap-2">
      <select aria-label={`${path}.type`} className={controlClass} value={variant} onChange={(event) => onChange({ [field.discriminator!]: event.target.value, ...fieldsDefault(field.variants![event.target.value]) })}>
        {[...new Set([...Object.keys(field.variants!), variant])].map((key) => <option key={key}>{key}</option>)}
      </select>
      {field.variants && Object.hasOwn(field.variants, variant) ? <RequestFields key={variant} fields={field.variants[variant]} value={obj} onChange={onChange} path={path} /> : <JsonInput value={value} onChange={onChange} label={path} />}
    </div>
  } else if (field.kind === 'array') {
    editor = <ArrayInput field={field} value={value} onChange={onChange} path={path} label={label} />
  } else if (field.kind === 'checks') {
    const selected = Array.isArray(value) ? value as string[] : []
    editor = <div className="flex flex-wrap gap-x-4">{[...new Set([...(field.options ?? []), ...selected])].map((option) => <label key={option} className={rowClass}><input type="checkbox" className={checkboxClass} checked={selected.includes(option)} onChange={(event) => onChange(event.target.checked ? [...selected, option] : selected.filter((item) => item !== option))} />{option}</label>)}</div>
  } else if (field.kind === 'select') editor = <select id={id} aria-label={path} className={controlClass} value={String(value ?? '')} onChange={(event) => onChange(event.target.value)}>
    {[...new Set([...(field.options ?? []), ...(present ? [String(value)] : [])])].map((option) => <option key={option}>{option}</option>)}
  </select>
  else if (field.kind === 'boolean') editor = <label className={rowClass} style={{ color: 'var(--cp-muted)' }}><input id={id} aria-label={path} type="checkbox" className={checkboxClass} checked={value === true} onChange={(event) => onChange(event.target.checked)} />{t(value ? 'common.on' : 'common.off')}</label>
  else if (field.kind === 'number') editor = <input id={id} aria-label={path} type="number" className={`${controlClass} aic-num`} min={field.min} max={field.max} step={field.step} value={typeof value === 'number' ? value : ''} required={present} onChange={(event) => onChange(event.target.value === '' ? '' : Number(event.target.value))} />
  else editor = <textarea id={id} aria-label={path} className={controlClass} rows={field.key === 'id' || field.key.endsWith('_id') ? 1 : 3} value={String(value ?? '')} onChange={(event) => onChange(event.target.value)} />
  // An optional field's name turns it on while it is off, and focuses its editor once it is on.
  const toggleId = `${id}-on`
  const optional = !field.required && Boolean(field.key)
  return <div className="min-w-0">
    {field.key && <div className={rowClass} style={{ color: 'var(--cp-text)' }}>
      {optional && <input id={toggleId} type="checkbox" className={checkboxClass} aria-label={`${t('aiCenter.playground.enable')} ${path}`} checked={present} onChange={(event) => onChange(event.target.checked ? fieldDefault(field) : undefined)} />}
      <label htmlFor={optional && !present ? toggleId : id} className="min-w-0 [overflow-wrap:anywhere]">{label}{field.required ? <span style={{ color: 'var(--cp-muted)' }}> *</span> : ''}</label>
    </div>}
    {present && <div className={`min-w-0 ${field.key ? 'mb-2 mt-1' : ''} ${nested ? nestClass : optional ? 'pl-6' : ''}`} style={nested ? nestStyle : undefined}>{editor}</div>}
  </div>
}

function ArrayInput({ field, value, onChange, path, label }: { field: PlaygroundField; value: unknown; onChange: (value: unknown) => void; path: string; label: string }) {
  const { t } = useI18n()
  const items = Array.isArray(value) ? value : []
  const nextKey = useRef(items.length)
  const [keys, setKeys] = useState(() => items.map((_, index) => index))
  return <div className="flex min-w-0 flex-col gap-3">{items.map((item, index) => <div key={keys[index]} className={`flex min-w-0 flex-col gap-1 ${nestClass}`} style={nestStyle}>
    <div className="flex items-center justify-between gap-2 text-xs" style={{ color: 'var(--cp-muted)' }}><span className="aic-num">{index + 1}</span><button type="button" className="aic-icon-btn !size-8 max-md:!size-10" data-variant="ghost" aria-label={`${t('aiCenter.playground.remove')} ${path}[${index}]`} onClick={() => {
      setKeys(keys.filter((_, i) => i !== index))
      onChange(items.filter((_, i) => i !== index))
    }}><Trash2 size={14} strokeWidth={1.5} /></button></div>
    <RequestField field={{ ...field.item!, required: true }} value={item} path={`${path}[${index}]`} onChange={(next) => onChange(items.map((old, i) => i === index ? next : old))} />
  </div>)}<button type="button" className="aic-btn self-start max-md:!min-h-10" data-size="sm" onClick={() => {
    setKeys([...keys, nextKey.current++])
    onChange([...items, fieldDefault(field.item!)])
  }}><Plus size={14} strokeWidth={1.5} style={{ color: 'var(--cp-muted)' }} />{t('aiCenter.playground.add')} {label}</button></div>
}
