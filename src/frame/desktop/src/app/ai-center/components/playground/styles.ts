import { scaledFontSize } from '../../../../theme/typography'

/** Inputs, selects and textareas of the Playground form. */
export const controlClass = 'aic-field w-full disabled:opacity-50'
/** JSON and Base64 editors: mono, one step smaller than the form text. */
export const monoStyle = { fontFamily: 'var(--aic-mono)', fontSize: scaledFontSize(13), lineHeight: 20 / 13 }
/** Native checkboxes take the accent so the form has one selection colour. */
export const checkboxClass = 'size-4 shrink-0 accent-[color:var(--cp-accent)]'
/** A label row: at least 40px tall on phones so the checkbox is easy to hit. */
export const rowClass = 'flex min-h-10 items-center gap-2 text-[13px] leading-5 md:min-h-8'
/** Nested structures (array items, objects, resources) hang off a hairline instead of sitting in a box. */
export const nestClass = 'border-l pl-3'
export const nestStyle = { borderColor: 'var(--aic-line)' }
