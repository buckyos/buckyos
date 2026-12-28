/**
 * A share handed over from the system share dialog (`sysdlg/share`): pick who
 * gets it, send it as data_obj attachments (or the link text, for folders
 * and large files) with the words that came with it, and report the outcome
 * to nfs-server.
 */

import { useEffect, useRef } from 'react'
import { useWindowDialog } from '../../desktop/windows/dialogs'
import { useI18n } from '../../i18n/provider'
import { reportShareDelivery, shareService, toShareError, type ShareError, type ShareHandoff } from '../../api/shares'
import { hubButtonClass } from '../../components/conversation/DialogFocus'
import { shareErrorMessage } from '../../sysdlg/shareFormat'
import { ForwardMessageForm } from './ForwardDialog'
import { ndn } from 'buckyos'
import type { MessageObject } from '../../components/conversation/model/msgobj'
import type { MessageHubContext } from './types'

function shareMessage(context: MessageHubContext, share: ShareHandoff): MessageObject {
  const objects = share.mode === 'attachment' ? share.images ?? (share.obj_id ? [{ obj_id: share.obj_id, name: share.name }] : []) : []
  const refs = objects.map(({ obj_id, name }) => ({ role: 'input' as const, target: { type: 'data_obj' as const, obj_id, uri_hint: `cyfs://${obj_id}` }, label: name }))
  const text = [share.caption, ...(refs.length ? [] : [share.title ?? share.name, share.url])].filter(Boolean).join('\n')
  return {
    from: context.viewerDid,
    to: [],
    kind: 'chat',
    created_at_ms: Date.now(),
    nonce: ndn.randomMsgNonce(),
    content: { format: 'text/plain', content: text, ...(refs.length ? { refs } : {}) },
  }
}

export function ShareIntake({ context, shareId, confirmationFor }: { context: MessageHubContext; shareId: string; confirmationFor: (sessionId: string) => string | undefined }) {
  const { t } = useI18n()
  const dialog = useWindowDialog()
  const opened = useRef(false)
  useEffect(() => {
    if (opened.current) return
    opened.current = true
    const refuse = (text: string) => dialog.open({
      title: t('share.dialog.title'),
      size: 'sm',
      renderBody: (controls) => (
        <div className="space-y-3" data-testid="share-intake-refused">
          <p role="alert" className="text-sm">{text}</p>
          <div className="flex justify-end"><button type="button" className={hubButtonClass} onClick={() => controls.close()}>{t('common.close', 'Close')}</button></div>
        </div>
      ),
    })
    const pick = async (share: ShareHandoff) => {
      const message = shareMessage(context, share)
      let settled = false
      await dialog.open({
        title: t('share.handoff.messagehub.banner', 'Choose who to send {{name}} to', { name: share.images && share.title ? share.title : share.name }),
        size: 'sm',
        dismissible: false,
        renderBody: (controls) => (
          <ForwardMessageForm
            context={context}
            message={message}
            confirmationFor={confirmationFor}
            onCancel={() => {
              settled = true
              reportShareDelivery(shareId, 'canceled')
              controls.close()
            }}
            onDone={(entity, sessionId) => {
              settled = true
              reportShareDelivery(shareId, 'confirmed', { businessRef: { entity_id: entity.id, session_id: sessionId } })
              controls.close()
            }}
          />
        ),
      })
      if (!settled) reportShareDelivery(shareId, 'unknown')
    }
    void shareService().then((service) => service.handedOff(shareId)).then(
      (share) => (share?.open ? pick(share) : refuse(t('share.received.expired'))),
      (error: unknown) => {
        const failure: ShareError = toShareError(error)
        return refuse(failure.code === 'NOT_FOUND' ? t('share.received.expired') : shareErrorMessage(t, failure))
      },
    )
  }, [context, shareId, confirmationFor, dialog, t])
  return null
}
