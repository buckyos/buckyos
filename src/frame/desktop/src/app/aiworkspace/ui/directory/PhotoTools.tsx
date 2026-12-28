import { useState, type ReactNode } from 'react'
import { MapPin, Pin } from 'lucide-react'
import { useAiwsText } from '../../useAiwsText'
import { useStore } from '../../state/hooks'
import type { AssetReader } from '../media/previewGrant'
import type { PhotoLink, PhotoRow, Rating } from './model'
import type { Photo, PhotoConfig, Picked } from './photos'
import { photoLabels, targetOf, tilt } from './photos'
import { DirDialog, Thumb } from './parts'
import { submitDirectory } from './ops'

export function Badge({rating,raters}:{rating?:Rating;raters:number}) {
  const { t } = useAiwsText()
  return <span className="aiws-photo-score" data-testid="aiws-photo-score">{rating?.avg == null ? t('aiworkspace.directory.photo.unrated') :
    <>★ {rating.avg.toFixed(1)}{raters>1 && ' · ' + rating.count}</>}</span>
}

export function PhotoLinks({ entries, all, places, items, tables, id, close, time }: {
  entries:Photo[]; all:Photo[]; places:PhotoRow[]; items:PhotoRow[]; tables:Record<string,string>; id:string; close:()=>void; time:boolean
}) {
  const {t} = useAiwsText()
  const store = useStore()
  const label = (k:string) => t(photoLabels[k])
  const first = entries[0].member
  const [patch,setPatch] = useState<Record<string,string>>({})
  const [scope,setScope] = useState('selection')
  const [error,setError] = useState('')
  const [busy,setBusy] = useState(false)
  const save = async () => {
    setBusy(true)
    try {
      const targets = scope === 'selection' ? entries : all.filter(({member:m}) => scope === 'sameCamera'
        ? !!first.camera?.model && m.camera?.model === first.camera.model && m.camera.make === first.camera.make
        : !!first.added_by && m.added_by === first.added_by)
      await submitDirectory(store,'photo-links:'+id,label(time?'time':'location'),targets.map(({key,member}) => {
        const link:PhotoLink = { ...member.link }
        for (const k of ['place','item'] as const) if (k in patch) {
          if (patch[k]) link[k] = {entity_id:tables[k+'s'],selector:{kind:'table_record',record_id:patch[k]}}
          else delete link[k]
        }
        if ('shift_s' in patch) { if (patch.shift_s) link.shift_s = Number(patch.shift_s); else delete link.shift_s }
        if ('date' in patch) { if (patch.date) link.date = patch.date; else delete link.date }
        if (patch.lat || patch.lon) {
          if (!patch.lat || !patch.lon) throw new Error('GPS')
          link.geo = {lat:Number(patch.lat),lon:Number(patch.lon)}
        } else if ('lat' in patch || 'lon' in patch) delete link.geo
        return {op:'dir.link',entity_id:id,name:key,link:Object.keys(link).length ? link : null,expect:{rev:member.rev ?? 0}}
      }))
      close()
    } catch (e) { setBusy(false); setError(String(e)) }
  }
  const choice = (k:'place'|'item',rows:PhotoRow[]) => tables[k+'s'] && <label>{label(k)}
    <select value={patch[k] ?? first.link?.[k]?.selector.record_id ?? ''} onChange={(e) => setPatch({...patch,[k]:e.target.value})}>
      <option value="">{label('auto')}</option>
      {rows.map((r) => <option key={r.record_id} value={r.record_id}>{r.values.title ?? r.record_id}</option>)}
    </select></label>
  return <DirDialog label={label(time?'time':'location')} testId="aiws-photo-links" onClose={close}
    actions={<button className="is-primary" disabled={busy} onClick={() => void save()}>{label('save')}</button>}>
    <div className="aiws-photo-fields">
      {time ? <>
        <select value={scope} onChange={(e) => setScope(e.target.value)}>
          <option value="selection">{label('selection')}</option>
          {first.camera?.model && <option value="sameCamera">{label('sameCamera')} · {first.camera.model}</option>}
          {first.added_by && <option value="sameUploader">{label('sameUploader')} · {first.added_by}</option>}
        </select>
        <label>{label('shift')}<input type="number" defaultValue={first.link?.shift_s ?? 0} onChange={(e) => setPatch({...patch,shift_s:e.target.value})}/></label>
        <label>{label('date')}<input type="date" defaultValue={first.link?.date} onChange={(e) => setPatch({...patch,date:e.target.value})}/></label>
      </> : <>
        {choice('place',places)}{choice('item',items)}
        <label><MapPin size={16}/> GPS
          {(['lat','lon'] as const).map((k) => <input key={k} type="number" step="any" placeholder={k} aria-label={k} defaultValue={first.link?.geo?.[k]}
            onChange={(e) => setPatch({lat:String(first.link?.geo?.lat ?? ''),lon:String(first.link?.geo?.lon ?? ''),...patch,[k]:e.target.value})}/>)}
        </label>
      </>}
      {error && <div role="alert">{error}</div>}
    </div>
  </DirDialog>
}

export function Highlights({missing,config,groups,reader,raters,edit,upload,onOpen,change,pin,remove,title,empty}:{
  missing: Picked[]; config: PhotoConfig; groups:[string,Photo[]][]; reader:AssetReader;raters:number;edit:boolean;upload:(group:string)=>ReactNode
  onOpen:(photo:Photo)=>void;change:(patch:Partial<PhotoConfig>)=>void;pin:(photo:Photo,patch?:Partial<Picked>)=>void;remove:(id:string)=>void
  title:(key:string,first:Photo)=>string;empty:ReactNode
}) {
  const {t} = useAiwsText()
  const label = (k:string) => t(photoLabels[k])
  const picks = config.picks ?? []
  const [adding,setAdding] = useState<string|null>(null)
  const [editing,setEditing] = useState<Photo|null>(null)
  const [note,setNote] = useState('')
  const [style,setStyle] = useState(false)
  const [frame,setFrame] = useState('')
  const frames = ['instant','dark','plain']
  const options = (keys:string[]) => keys.map((k) => <option key={k} value={k}>{label(k || 'default')}</option>)
  const selection = groups.find(([key]) => key === adding)?.[1] ?? []
  const rest = selection.filter((photo) => !picks.some((p) => p.object_id === photo.member.object_id))
  const active = picks.find((p) => p.object_id === editing?.member.object_id)
  return <div className={'aiws-wall is-' + (config.background ?? 'cork')} data-testid="aiws-wall">
    {edit && <button className="aiws-wall-style" type="button" onClick={() => setStyle(!style)}>{label('style')}</button>}
    {style && <div className="aiws-wall-tools">
      <label>{label('background')} <select value={config.background ?? 'cork'} onChange={(e) => change({background:e.target.value})}>{options(['cork','linen','slate'])}</select></label>
      <label>{label('frame')} <select value={config.frame ?? 'instant'} onChange={(e) => change({frame:e.target.value})}>{options(frames)}</select></label>
    </div>}
    {missing.map(p => <div key={p.object_id}>{t('aiworkspace.directory.photo.noMatch')} · {p.note || p.group}
      {edit && <button onClick={() => remove(p.object_id)}>{label('unpin')}</button>}</div>)}
    {!groups.length && empty}
    {groups.map(([key,photos]) => {
      const byId = new Map(photos.map((e) => [e.member.object_id,e]))
      const shown = picks.filter((p) => byId.has(p.object_id))
      const needed = targetOf(config) - picks.filter((p) => p.group === key).length
      return <section key={key} data-group={key}>
        <h3>{title(key,photos[0])}</h3>
        <div className="aiws-wall-grid">
          {shown.map((p) => {
            const photo = byId.get(p.object_id)!
            const m = photo.member
            const caption = config.caption === 'none' ? '' : config.caption === 'date' ? m.captured_date : config.caption === 'place' ? m.place_title :
              [m.day != null ? t('aiworkspace.directory.photo.dayN',{n:m.day}) : m.captured_date,m.place_title].filter(Boolean).join(' · ')
            return <article key={p.object_id} data-manual={p.manual} style={{transform:'rotate('+tilt(p.object_id)+'deg)'}} className={'aiws-wall-frame is-'+(p.frame || config.frame || 'instant')}>
              <button className="aiws-wall-photo" onClick={() => onOpen(photo)} aria-label={photo.name}><Thumb kind="file" reader={reader} member={m} name={photo.name}/></button>
              <Pin className="aiws-wall-pin" size={21} fill="currentColor"/>
              <div className="aiws-wall-caption"><span>{caption}</span><Badge rating={m.rating} raters={raters}/></div>
              {p.note && <div className="aiws-wall-note">{p.note}</div>}
              <div className="aiws-wall-actions">
                <small>{label(p.manual?'manual':'auto')}</small>
                {edit && !p.manual && <button onClick={() => pin(photo)}>{label('keep')}</button>}
                {edit && <button onClick={() => {setEditing(photo);setNote(p.note ?? '');setFrame(p.frame ?? '')}} aria-label={label('note')}>⋯</button>}
              </div>
            </article>
          })}
          {edit && <button className="aiws-wall-add" onClick={() => setAdding(key)}>+ {label('add')}</button>}
        </div>
        {needed>0 && <small className="aiws-wall-short">{t('aiworkspace.directory.photo.short',{n:needed})}</small>}
      </section>
    })}
    {adding != null && <DirDialog label={label('add')} testId="aiws-wall-picker" onClose={() => setAdding(null)} actions={<span onClick={() => setAdding(null)}>{upload(adding)}</span>}>
      <div className="aiws-wall-picker">{rest.map((e) => <button key={e.key} aria-label={e.name} onClick={() => {pin(e);setAdding(null)}}><Thumb kind="file" reader={reader} name={e.name} member={e.member}/></button>)}</div>
    </DirDialog>}
    {editing && active && <DirDialog label={label('note')} testId="aiws-wall-note" onClose={() => setEditing(null)}
      actions={<><button className="is-danger" onClick={() => {remove(active.object_id);setEditing(null)}}>{label('unpin')}</button>
        <button className="is-primary" onClick={() => {
          if (note.trim() || active.manual) pin(editing,{note:note.trim(),frame})
          else change({picks:picks.map((p) => p===active ? {...p,frame}:p)})
          setEditing(null)
        }}>{label('save')}</button></>}>
      <div className="aiws-photo-fields"><textarea maxLength={500} value={note} onChange={(e) => setNote(e.target.value)}/>
        <label>{label('frame')} <select value={frame} onChange={(e) => setFrame(e.target.value)}>{options(['',...frames])}</select></label></div>
    </DirDialog>}
  </div>
}
