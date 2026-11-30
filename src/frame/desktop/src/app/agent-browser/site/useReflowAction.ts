import { useState } from 'react'
import type { PageHint } from '../api/types'
import { useAgentBrowser } from '../store/context'
import { useSiteController } from './useSite'

export type ReflowChoice = 'add' | 'task' | 'tidy'
export interface ReflowAsked { url: string; title: string; hint: PageHint['hint'] }

export interface ReflowAction {
  busy: boolean
  /** The page on the screen is a web page (http or https): Reflow applies to it. */
  available: boolean
  press: () => void
  /** The page the owner is asked about, while the choices (or the chosen request) are up. */
  asked: ReflowAsked | null
  step: 'choose' | ReflowChoice
  choose: (choice: ReflowChoice) => void
  close: () => void
}

/**
 * Reflow for the page on the screen, wherever its control is (beside the address on a desktop, the title row's menu
 * on a phone). A page the owner already has opens in home mode at once; for any other the owner is asked what is wanted.
 */
export function useReflowAction(): ReflowAction {
  const site = useSiteController()
  const url = useAgentBrowser((snapshot) => snapshot.state?.url ?? '')
  const title = useAgentBrowser((snapshot) => snapshot.state?.title ?? '')
  const [busy, setBusy] = useState(false)
  const [asked, setAsked] = useState<ReflowAsked | null>(null)
  const [step, setStep] = useState<'choose' | ReflowChoice>('choose')
  const available = /^https?:\/\//i.test(url)
  const press = async () => {
    setBusy(true)
    const outcome = await site.reflowPage(url, title)
    setBusy(false)
    if (outcome === 'opened') return
    setStep('choose')
    setAsked({ url, title, hint: outcome })
  }
  return {
    busy,
    available,
    press: () => { if (!busy && available) void press() },
    asked,
    step,
    choose: setStep,
    close: () => setAsked(null),
  }
}
