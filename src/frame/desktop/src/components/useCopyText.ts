import { useEffect, useState } from 'react'
import { copyText } from './delivery'

/** Copies a text and says how it went, for the control that asked: `copied` for a moment, `failed` until the next try. */
export function useCopyText() {
  const [state, setState] = useState<'idle' | 'copied' | 'failed'>('idle')
  useEffect(() => {
    if (state !== 'copied') return
    const timer = window.setTimeout(() => setState('idle'), 1600)
    return () => window.clearTimeout(timer)
  }, [state])
  return { state, copy: (text: string) => copyText(text).then(() => setState('copied'), () => setState('failed')) }
}
