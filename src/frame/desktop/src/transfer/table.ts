/* A spreadsheet's copy (剪贴板规范 §2.3): Excel, LibreOffice and Numbers put a picture of the copied cells beside them. */
import { looksLikeHtmlTable } from '@table/html'
import { looksLikeTsv } from '@table/text'

export interface PastedData { html?: string; text?: string; files: readonly File[] }

/** Do the files of this paste only picture the table that comes with them? The table is then what was copied. */
export const picturesTable = ({ html, text, files }: PastedData): boolean =>
  files.length > 0 && files.every((file) => file.type.startsWith('image/')) && ((!!html && looksLikeHtmlTable(html)) || (!!text && looksLikeTsv(text)))
