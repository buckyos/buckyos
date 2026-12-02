/**
 * NFSP → UiError normalization (UI_DATAMODEL.md §8.5). Backend codes map to
 * stable UI categories; raw paths, refs and server messages are filtered —
 * only the code survives into `details` as a diagnostic.
 */

import { NfspError } from '../../../../api/nfsp_client'
import type { UiError } from '../state'
import { mountUiError } from '../mounts'

interface ErrorShape {
  messageKey: string
  fallback: string
  retryable: boolean
}

const BY_CODE: Record<string, ErrorShape> = {
  ARCHIVE_CORRUPT: {
    messageKey: 'archive.corrupt',
    fallback: 'The archive is damaged.',
    retryable: false,
  },
  PASSWORD_REQUIRED: {
    messageKey: 'archive.password.title',
    fallback: 'Password required',
    retryable: false,
  },
  PASSWORD_INVALID: {
    messageKey: 'archive.password.invalid',
    fallback: 'The password is not right.',
    retryable: false,
  },
  NOT_FOUND: {
    messageKey: 'filebrowser.error.notFound',
    fallback: 'This item no longer exists',
    retryable: true,
  },
  STALE: {
    messageKey: 'filebrowser.error.stale',
    fallback: 'This item moved or changed — refresh to re-resolve',
    retryable: true,
  },
  PERMISSION_DENIED: {
    messageKey: 'filebrowser.error.permissionDenied',
    fallback: 'You do not have access to this item',
    retryable: false,
  },
  NAMESPACE_CONFLICT: {
    messageKey: 'filebrowser.operation.CONFLICT',
    fallback: 'This name already exists here',
    retryable: false,
  },
  REVISION_MISMATCH: {
    messageKey: 'filebrowser.error.conflict',
    fallback: 'The folder changed while you were working — refresh and retry',
    retryable: true,
  },
  TARGET_MISMATCH: {
    messageKey: 'filebrowser.error.conflict',
    fallback: 'The item changed while you were working — refresh and retry',
    retryable: true,
  },
  SEQ_OUT_OF_WINDOW: {
    messageKey: 'filebrowser.error.session',
    fallback: 'The session was interrupted — please retry',
    retryable: true,
  },
  NOT_EMPTY: {
    messageKey: 'filebrowser.error.notEmpty',
    fallback: 'The folder is not empty',
    retryable: false,
  },
  NOT_A_CONTAINER: {
    messageKey: 'filebrowser.error.notAContainer',
    fallback: 'This item cannot be opened as a folder',
    retryable: false,
  },
  NEED_PULL: {
    messageKey: 'filebrowser.error.needUpload',
    fallback: 'The content still needs to be uploaded',
    retryable: true,
  },
  UNSUPPORTED: {
    messageKey: 'filebrowser.error.unsupported',
    fallback: 'This operation is not supported by the server',
    retryable: false,
  },
  SUDO_REQUIRED: {
    messageKey: 'filebrowser.host.sudoRequired',
    fallback: 'Unlock this computer to see its folders',
    retryable: true,
  },
  INVALID_ARGUMENT: {
    messageKey: 'filebrowser.error.invalidRequest',
    fallback: 'The server rejected this request',
    retryable: false,
  },
  TOO_LARGE: {
    messageKey: 'filebrowser.error.uploadTooLarge',
    fallback: 'Too many files to upload at once. Upload the folder in smaller parts.',
    retryable: false,
  },
}

/** NDM store errors (import, finalize) carry the server code as `errorCode`, in snake case. */
const NDM_CODES: Record<string, string> = { too_many_objects: 'TOO_LARGE', payload_too_large: 'TOO_LARGE' }

/** Normalize any thrown value from the NFSP client stack into a UiError. */
export function nfspToUiError(err: unknown): UiError {
  if (isUiErrorLike(err)) return err
  if (err instanceof NfspError && err.details.reason === 'unauthenticated') {
    return { code: 'UNAUTHENTICATED', messageKey: 'filebrowser.error.unauthenticated', fallback: 'Your session has ended — sign in again', retryable: true, details: { code: err.code } }
  }
  const code = backendCodeOf(err)
  if (code !== null) {
    const reason = err instanceof NfspError ? err.details.reason : undefined
    const mount = mountUiError(reason, code)
    if (mount) return mount
    const shape = BY_CODE[code] ?? {
      messageKey: 'filebrowser.error.backend',
      fallback: 'The file service reported an error',
      retryable: true,
    }
    return { code, ...shape, details: typeof reason === 'string' ? { code, reason } : { code } }
  }
  // fetch/network-level failure: retryable connection state.
  return {
    code: 'NETWORK',
    messageKey: 'filebrowser.error.network',
    fallback: 'Cannot reach the file service',
    retryable: true,
  }
}

/** NfspError instances and `{code, message}` literals both carry a backend code. */
function backendCodeOf(err: unknown): string | null {
  if (err instanceof NfspError) return err.code
  if (err instanceof Error && err.name === 'NdmStoreApiError') {
    const code = (err as Error & { errorCode?: string }).errorCode
    return code ? NDM_CODES[code] ?? code.toUpperCase() : 'BACKEND'
  }
  if (
    typeof err === 'object' &&
    err !== null &&
    'code' in err &&
    typeof (err as { code: unknown }).code === 'string'
  ) {
    return (err as { code: string }).code
  }
  return null
}

function isUiErrorLike(value: unknown): value is UiError {
  return (
    typeof value === 'object' &&
    value !== null &&
    'code' in value &&
    'messageKey' in value &&
    'fallback' in value &&
    'retryable' in value
  )
}

/**
 * Reader-path variant: FileItemList carries `Error` objects, so wrap the
 * normalized fallback into an Error while keeping the code prefix out of
 * user-visible copy (components render via toUiError → fallback).
 */
export function nfspToError(err: unknown): Error {
  const ui = nfspToUiError(err)
  const wrapped = new Error(ui.fallback)
  wrapped.name = ui.code
  return wrapped
}
