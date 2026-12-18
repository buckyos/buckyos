const FIELDS = 'input, textarea, select, audio, video, [contenteditable="true"], [data-role="editor"]'
const CONTROLS = 'button, a[href], summary, [role="button"], [role="tab"], [role="option"], [role="menuitem"], [role="radio"]'

export type StageKey = 'next' | 'prev' | 'first' | 'last' | 'black' | 'escape'

let tabbed = false
if (typeof window !== 'undefined') {
  window.addEventListener('keydown', (event) => { if (event.key === 'Tab') tabbed = true }, true)
  window.addEventListener('pointerdown', () => { tabbed = false }, true)
}

/** What a key does on a stage, or null when it belongs to something else: a text field, a player, a Block in use, a menu
 * that handled it, and Space or Enter on the control the person tabbed to. */
export function stageKey(event: KeyboardEvent, local = false): StageKey | null {
  if (event.defaultPrevented || event.isComposing || event.repeat || event.ctrlKey || event.metaKey || event.altKey) return null
  const el = event.target instanceof Element ? event.target : null
  if (el?.closest(FIELDS)) return null
  if ((event.key === ' ' || event.key === 'Enter') && tabbed && el?.closest(CONTROLS)) return null
  switch (event.key) {
    case 'ArrowRight': case 'ArrowDown': case 'PageDown': case ' ': return 'next'
    case 'ArrowLeft': case 'ArrowUp': case 'PageUp': return 'prev'
    case 'Enter': return local ? 'next' : null
    case 'Backspace': return local ? 'prev' : null
    case 'Home': return 'first'
    case 'End': return 'last'
    case 'b': case 'B': case '.': return 'black'
    case 'Escape': return 'escape'
    default: return null
  }
}
