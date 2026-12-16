import { createContext } from 'react'
import type { ShareRequest } from 'buckyos/content'

/** The share that is for the open Workspace: the page's host gives it, other pages have none. */
export const WorkspaceShareContext = createContext<ShareRequest | null>(null)
