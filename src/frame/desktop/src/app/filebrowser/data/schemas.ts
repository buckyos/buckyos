/**
 * Input models and validation (UI_DATAMODEL.md §3).
 *
 * These schemas define UI constraints — they are not mechanical copies of
 * NFSP request objects. Forms use them as the react-hook-form source of
 * truth; error messages are i18n keys resolved by the rendering layer (see
 * `validationMessage` below for fallbacks).
 */

import { portableName } from 'buckyos'
import { z } from 'zod'
import { parseDeviceUrl } from './urls'

const utf8Length = (value: string) => new TextEncoder().encode(value).length

const RULE_MESSAGES: Partial<Record<portableName.Rule, string>> = {
  R2: 'filebrowser.validation.windowsCharacter',
  R3: 'filebrowser.validation.trailingDotOrSpace',
  R4: 'filebrowser.validation.deviceName',
  R5: 'filebrowser.validation.nameTooLong',
}

/**
 * Path-segment names: entries, folders, and Collection groups. Every host
 * must be able to store them (buckyos design/path_usage.md "文件名规则",
 * `portableName.check`), so a name the user types that breaks a rule is
 * refused with that rule. Surrounding spaces are trimmed and the name is put
 * in NFC (R6): neither is something the user can see to fix.
 */
export const entryNameSchema = z
  .string()
  .trim()
  .overwrite((value) => value.normalize('NFC'))
  .min(1, 'filebrowser.validation.nameRequired')
  .superRefine((value, context) => {
    if (!value) return
    for (const rule of portableName.check(value)) {
      const message = rule === 'R1'
        ? value === '.' || value === '..' ? 'filebrowser.validation.reservedName' : 'filebrowser.validation.invalidNameCharacter'
        : RULE_MESSAGES[rule]
      if (message) context.addIssue({ code: 'custom', message })
    }
  })

/**
 * Any path segment, which is all a computer folder (`device://`, the host's
 * own files) asks of a name: the portable-name rules apply to Zone folders
 * only. The 255 limit is bytes (matches the nfs-server name boundary), not JS
 * character count.
 */
export const pathSegmentSchema = z
  .string()
  .trim()
  .min(1, 'filebrowser.validation.nameRequired')
  .refine((value) => value !== '.' && value !== '..', {
    message: 'filebrowser.validation.reservedName',
  })
  .refine((value) => !value.includes('/') && !value.includes('\\') && !value.includes('\0'), {
    message: 'filebrowser.validation.invalidNameCharacter',
  })
  .refine((value) => utf8Length(value) <= 255, {
    message: 'filebrowser.validation.nameTooLong',
  })

/** The schema for a new name in this folder (a DFS path or a location URL). */
export function entryNameSchemaFor(folder: string) {
  return parseDeviceUrl(folder) ? pathSegmentSchema : entryNameSchema
}

/** A name changed on the way in so that every host can store it. */
export const renamedNameSchema = z.object({ from: z.string(), to: z.string() })
export type RenamedName = z.infer<typeof renamedNameSchema>

/** Collection titles are display text — no path-segment restrictions. */
export const collectionTitleSchema = z
  .string()
  .trim()
  .min(1, 'filebrowser.validation.collectionTitleRequired')
  .max(128, 'filebrowser.validation.collectionTitleTooLong')

export const searchInputSchema = z.object({
  query: z
    .string()
    .trim()
    .min(1, 'filebrowser.validation.searchRequired')
    .max(256, 'filebrowser.validation.searchTooLong'),
  scope: z.string().trim().min(1).optional(),
  kind: z.enum(['folder', 'image', 'document', 'video', 'audio', 'archive', 'code', 'other']).optional(),
  modifiedSince: z.iso.date().optional(),
})

export const locationInputSchema = z.object({
  raw: z
    .string()
    .trim()
    .min(1, 'filebrowser.validation.locationRequired')
    .max(2048, 'filebrowser.validation.locationTooLong'),
})

export const listQuerySchema = z
  .object({
    sortKey: z.enum(['manual', 'name', 'size', 'modified', 'kind']),
    sortDir: z.enum(['asc', 'desc']),
    foldersFirst: z.boolean().default(true),
    offset: z.number().int().min(0),
    limit: z.number().int().min(1).max(200).default(200),
  })
  .superRefine((value, context) => {
    if (value.sortKey === 'manual' && value.sortDir !== 'asc') {
      context.addIssue({
        code: 'custom',
        path: ['sortDir'],
        message: 'filebrowser.validation.manualDirectionIgnored',
      })
    }
  })

export const createCollectionInputSchema = z.object({
  title: collectionTitleSchema,
})

export const collectionGroupInputSchema = z.object({
  name: entryNameSchema,
})

export const renameEntryInputSchema = z.object({
  name: entryNameSchema,
})

export const reorderCollectionInputSchema = z.object({
  itemKeys: z.array(z.string().min(1)).min(1),
  toIndex: z.number().int().min(0),
})

/**
 * Upload candidates carry metadata only. The browser `File` object is held
 * out-of-band keyed by `localId` — never serialized into shared state.
 */
export const uploadCandidateSchema = z.object({
  localId: z.string().min(1),
  name: pathSegmentSchema,
  sizeBytes: z.number().int().min(0),
  mimeType: z.string().max(255).optional(),
  relativePath: z.string().max(2048).optional(),
  renamed: z.array(renamedNameSchema).optional(),
})

export type SearchInput = z.infer<typeof searchInputSchema>
export type LocationInput = z.infer<typeof locationInputSchema>
export type CreateCollectionInput = z.infer<typeof createCollectionInputSchema>
export type CollectionGroupInput = z.infer<typeof collectionGroupInputSchema>
export type RenameEntryInput = z.infer<typeof renameEntryInputSchema>
export type UploadCandidateInput = z.infer<typeof uploadCandidateSchema>

/**
 * English fallbacks for the validation message keys above — renderers call
 * `t(issue.message, validationFallback[issue.message])`.
 */
export const validationFallback: Record<string, string> = {
  'filebrowser.validation.nameRequired': 'A name is required',
  'filebrowser.validation.reservedName': 'This name is reserved',
  'filebrowser.validation.invalidNameCharacter': 'Names cannot contain /, \\ or NUL',
  'filebrowser.validation.nameTooLong': 'Names are limited to 255 bytes',
  'filebrowser.validation.windowsCharacter': 'Names cannot contain < > : " ? * | or control characters',
  'filebrowser.validation.trailingDotOrSpace': 'Names cannot end with a period or a space',
  'filebrowser.validation.deviceName': 'CON, PRN, AUX, NUL, COM1–COM9 and LPT1–LPT9 are reserved names on Windows',
  'filebrowser.validation.collectionTitleRequired': 'A collection title is required',
  'filebrowser.validation.collectionTitleTooLong': 'Titles are limited to 128 characters',
  'filebrowser.validation.searchRequired': 'Enter something to search for',
  'filebrowser.validation.searchTooLong': 'Search is limited to 256 characters',
  'filebrowser.validation.locationRequired': 'Enter a location',
  'filebrowser.validation.locationTooLong': 'Locations are limited to 2048 characters',
  'filebrowser.validation.manualDirectionIgnored': 'Manual order has no direction',
}

export const entryOperationStateSchema = z.enum(['available', 'denied', 'unsupported', 'loading'])
export const entryOperationsSchema = z.object({
  rename: entryOperationStateSchema.optional(), move: entryOperationStateSchema.optional(),
  delete: entryOperationStateSchema.optional(), download: entryOperationStateSchema.optional(),
  share: entryOperationStateSchema.optional(), copy: entryOperationStateSchema.optional(),
})
export type EntryOperations = z.infer<typeof entryOperationsSchema>
