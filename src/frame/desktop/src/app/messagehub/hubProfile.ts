import { createContext } from 'react'

/**
 * What MessageHub knows about the identity it is shown as: the picture the header and the
 * profile use for it (so a list never shows a second, stale one), and how a DID's profile opens.
 */
export const HubProfileContext = createContext<{ selfAvatar?: string; openProfile?: (did: string, name: string) => void }>({})
