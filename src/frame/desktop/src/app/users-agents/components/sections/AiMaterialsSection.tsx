/* ── AI materials: "My voice" (local-model-phase2-todo §4.12.4) ── */

import { useState } from 'react'
import useSWR from 'swr'
import { Alert, Button, Dialog, DialogActions, DialogContent, DialogContentText, DialogTitle } from '@mui/material'
import { AudioLines, Library, Plus, Trash2 } from 'lucide-react'
import { LoadingOrb } from '../../../../components/LoadingOrb'
import { useI18n } from '../../../../i18n/provider'
import { desktopUIStore } from '../../../../models/DesktopUIDataModel'
import { useViewerIsAdmin } from '../../../settings/hooks/use-viewer-is-admin'
import { getLocalModelsApi, LocalModelsError } from '../../../ai-center/api/local-models'
import { LM_KEYS } from '../../../ai-center/hooks/use-local-models'
import { localTtsModels, type LmModelEntry } from '../../../ai-center/datamodel/local-models'
import { getVoiceApi } from '../../voice/api'
import type { VoiceInfo } from '../../datamodel/voice'
import { VoiceCreateDialog } from '../../voice/VoiceCreateDialog'

const VOICES_KEY = 'aicc:voices'
const message = (error: unknown) => (error instanceof Error ? error.message : String(error))
const muted = { color: 'var(--cp-muted)' }
const openModels = () => desktopUIStore.openAppWindow('ai-center', { launch: { requestId: crypto.randomUUID(), payload: { page: 'models' } } })

/**
 * The profile's "AI materials" group. Its only item is "My voice": the voices agents can speak in for this user, kept
 * by AICC. A voice is made on a local TTS model, so without one the item says who can deploy it.
 */
export function AiMaterialsSection() {
  const { t } = useI18n()
  return (
    <div
      className="rounded-[22px] px-5 py-4"
      style={{
        background: 'color-mix(in srgb, var(--cp-surface-2) 40%, var(--cp-surface))',
        border: '1px solid color-mix(in srgb, var(--cp-border) 50%, transparent)',
      }}
      data-testid="self-ai-materials"
    >
      <div className="mb-3 flex items-center gap-2">
        <Library size={16} style={{ color: 'var(--cp-accent)' }} />
        <h3 className="font-display text-sm font-semibold" style={{ color: 'var(--cp-text)' }}>{t('usersAgents.aiMaterials.title')}</h3>
      </div>
      <MyVoice />
    </div>
  )
}

function MyVoice() {
  const { t, locale } = useI18n()
  const isAdmin = useViewerIsAdmin()
  const voices = useSWR(VOICES_KEY, () => getVoiceApi().list(), { shouldRetryOnError: false, revalidateOnFocus: false })
  const models = useSWR(LM_KEYS.models, () => getLocalModelsApi().models(), { shouldRetryOnError: false, keepPreviousData: true })
  const [creating, setCreating] = useState(false)
  const [removing, setRemoving] = useState<VoiceInfo | null>(null)
  const tts: LmModelEntry[] = localTtsModels(models.data?.models ?? [])
  const serviceDown = models.error instanceof LocalModelsError && models.error.unavailable
  const list = voices.data ?? []
  const modelName = (exact: string) => tts.find((model) => model.exact_model === exact)?.show_name

  return (
    <section
      className="rounded-[14px] px-4 py-3"
      style={{ background: 'color-mix(in srgb, var(--cp-surface) 70%, transparent)', border: '1px solid color-mix(in srgb, var(--cp-border) 40%, transparent)' }}
      aria-labelledby="self-my-voice-title"
      data-testid="self-my-voice"
    >
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0 flex-1">
          <h4 id="self-my-voice-title" className="flex items-center gap-2 text-sm font-medium" style={{ color: 'var(--cp-text)' }}>
            <AudioLines size={14} style={{ color: 'var(--cp-muted)' }} />{t('usersAgents.voice.title')}
          </h4>
          <p className="mt-1 text-xs leading-5" style={muted}>{t('usersAgents.voice.description')}</p>
        </div>
        {tts.length > 0 ? (
          <Button size="small" variant="outlined" startIcon={<Plus size={14} />} onClick={() => setCreating(true)} data-testid="self-voice-add">
            {t('usersAgents.voice.add')}
          </Button>
        ) : null}
      </div>

      {models.data && tts.length === 0 ? (
        <Alert severity="info" className="mt-3" data-testid="self-voice-no-model"
          action={isAdmin ? <Button size="small" color="inherit" onClick={openModels} data-testid="self-voice-open-models">{t('usersAgents.voice.openModels')}</Button> : undefined}>
          {t('usersAgents.voice.noModel')}
        </Alert>
      ) : null}
      {serviceDown ? (
        <Alert severity="info" className="mt-3" data-testid="self-voice-service-down">
          {t(isAdmin ? 'usersAgents.voice.serviceDownAdmin' : 'usersAgents.voice.serviceDown')}
          <div className="mt-2 flex flex-wrap gap-2">
            <Button size="small" variant="outlined" color="inherit" onClick={() => void models.mutate()}>{t('common.retry')}</Button>
            {isAdmin ? <Button size="small" variant="outlined" color="inherit" onClick={openModels}>{t('usersAgents.voice.openModels')}</Button> : null}
          </div>
        </Alert>
      ) : models.error ? (
        <Alert severity="warning" className="mt-3" data-testid="self-voice-models-error"
          action={<Button size="small" color="inherit" onClick={() => void models.mutate()}>{t('common.retry')}</Button>}>
          {t('usersAgents.voice.modelsFailed', undefined, { reason: message(models.error) })}
        </Alert>
      ) : null}

      {voices.isLoading ? (
        <p role="status" className="mt-3 flex items-center gap-2 text-xs" style={muted}><LoadingOrb size={12} decorative />{t('usersAgents.voice.loading')}</p>
      ) : voices.error ? (
        <Alert severity="error" className="mt-3" data-testid="self-voice-list-error"
          action={<Button size="small" color="inherit" onClick={() => void voices.mutate()}>{t('common.retry')}</Button>}>
          {t('usersAgents.voice.listFailed', undefined, { reason: message(voices.error) })}
        </Alert>
      ) : list.length === 0 ? (
        <p className="mt-3 text-xs leading-5" style={muted} data-testid="self-voice-empty">{t('usersAgents.voice.empty')}</p>
      ) : (
        <ul className="mt-3 flex flex-col divide-y" style={{ borderColor: 'color-mix(in srgb, var(--cp-border) 50%, transparent)' }} data-testid="self-voice-list">
          {list.map((voice) => {
            const name = modelName(voice.exact_model)
            return (
              <li key={voice.voice_ref} className="flex items-center justify-between gap-3 py-2" style={{ borderColor: 'inherit' }} data-testid="self-voice" data-voice={voice.voice_ref}>
                <div className="min-w-0">
                  <p className="break-words text-sm" style={{ color: 'var(--cp-text)' }}>{voice.name?.trim() || t('usersAgents.voice.unnamed')}</p>
                  <p className="mt-0.5 break-words text-xs" style={muted}>
                    {name ?? voice.exact_model} · {new Date(voice.created_at_ms).toLocaleDateString(locale)}
                    {models.data && !name ? <span data-testid="self-voice-model-gone"> · {t('usersAgents.voice.modelGone')}</span> : null}
                  </p>
                </div>
                <Button size="small" color="error" variant="text" startIcon={<Trash2 size={14} />} onClick={() => setRemoving(voice)}
                  aria-label={t('usersAgents.voice.deleteLabel', undefined, { name: voice.name?.trim() || t('usersAgents.voice.unnamed') })}>
                  {t('usersAgents.voice.delete')}
                </Button>
              </li>
            )
          })}
        </ul>
      )}

      {creating ? (
        <VoiceCreateDialog models={tts} voices={list} onClose={() => setCreating(false)}
          onCreated={() => { setCreating(false); void voices.mutate() }} />
      ) : null}
      {removing ? <DeleteVoiceDialog voice={removing} onClose={() => setRemoving(null)} onDeleted={() => { setRemoving(null); void voices.mutate() }} /> : null}
    </section>
  )
}

function DeleteVoiceDialog({ voice, onClose, onDeleted }: { voice: VoiceInfo; onClose: () => void; onDeleted: () => void }) {
  const { t } = useI18n()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const name = voice.name?.trim() || t('usersAgents.voice.unnamed')

  const remove = async () => {
    setBusy(true)
    setError(null)
    try {
      await getVoiceApi().delete(voice.voice_ref)
      onDeleted()
    } catch (failed) {
      setError(t('usersAgents.voice.deleteFailed', undefined, { reason: message(failed) }))
      setBusy(false)
    }
  }

  return (
    <Dialog open onClose={busy ? undefined : onClose} fullWidth maxWidth="xs" aria-labelledby="self-voice-delete-title">
      <DialogTitle id="self-voice-delete-title">{t('usersAgents.voice.deleteTitle', undefined, { name })}</DialogTitle>
      <DialogContent>
        <DialogContentText>{t('usersAgents.voice.deleteBody')}</DialogContentText>
        {error ? <Alert severity="error" className="mt-3" data-testid="self-voice-delete-error">{error}</Alert> : null}
      </DialogContent>
      <DialogActions>
        <Button variant="text" disabled={busy} onClick={onClose}>{t('common.cancel')}</Button>
        <Button color="error" disabled={busy} onClick={() => void remove()} data-testid="self-voice-delete-confirm"
          aria-busy={busy}
          startIcon={busy ? <LoadingOrb size={13} decorative /> : undefined}>
          {t('usersAgents.voice.delete')}
        </Button>
      </DialogActions>
    </Dialog>
  )
}
