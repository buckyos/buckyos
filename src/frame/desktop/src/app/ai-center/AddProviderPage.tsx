import { useCallback } from 'react'
import { WizardShell } from './components/providers/wizard/WizardShell'
import type { AICenterPage } from './components/layout/Sidebar'

interface AddProviderPageProps {
  navigate: (page: AICenterPage) => void
}

export function AddProviderPage({ navigate }: AddProviderPageProps) {
  const back = useCallback(() => navigate('providers'), [navigate])
  const created = useCallback(() => navigate('home'), [navigate])
  return (
    <WizardShell
      onBack={back}
      onCreated={created}
      onOpenPrices={() => navigate('prices')}
    />
  )
}
