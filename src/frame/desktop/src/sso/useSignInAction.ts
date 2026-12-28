import { useRef, useState } from 'react'

type Action = 'did' | 'oauth' | 'register' | 'accept' | 'signOut' | 'navigate'

export interface SignInAction {
  pending: Action | null
  start: (name: Action) => boolean
  finish: () => void
}

export function useSignInAction(shared?: SignInAction): SignInAction {
  const [pending, setPending] = useState<Action | null>(null)
  const locked = useRef(false)

  return shared ?? {
    pending,
    start(name) {
      if (locked.current) return false
      locked.current = true
      setPending(name)
      return true
    },
    finish() {
      locked.current = false
      setPending(null)
    },
  }
}
