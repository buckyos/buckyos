import { createContext, type ReactNode } from 'react'
import type { DID } from 'buckyos'
import type { TaskWatchDetail } from '../../../api/task_mgr'
import type { MessageObject } from '../model/msgobj'
import type { GroupInvitationView, ReadReceipt } from '../model/types'
import type { WorklogDestination } from '../worklog/model'

/** What a group notification card needs to show about its group. */
export interface GroupNoticeView {
  groupName: string
  /** Only for invitations. */
  state?: GroupInvitationView['state']
}

/** Which relation actions the viewer may take on one message (host rules: author, time window, capability). */
export interface MessageRelationCapabilities {
  reply: boolean
  react: boolean
  edit: boolean
  /** The viewer may ask every participant to delete the message (`redact`). */
  redact: boolean
  /** The redact is a recall of an own group message inside the session's recall window. */
  recall: boolean
}

/** Per-message actions offered by the conversation (absent when read only). */
export interface ConversationMessageActions {
  /** The conversation is a group's: a refused action is the group's answer. */
  isGroup?: boolean
  resend?: (message: MessageObject) => Promise<void>
  /** Display name of a DID referenced by Action Log events and notices. */
  displayName?: (did: DID) => string
  groupNotice?: (message: MessageObject) => GroupNoticeView | null
  joinGroup?: (message: MessageObject) => Promise<void>
  approveMember?: (message: MessageObject) => Promise<void>
  rejectMember?: (message: MessageObject) => Promise<void>
  acceptOwnerTransfer?: (message: MessageObject) => Promise<void>
  acceptSessionInvitation?: (message: MessageObject) => Promise<void>
  openEntity?: (did: DID) => void
  /** The sender's picture beside a peer's bubbles; given for group conversations only. */
  senderAvatar?: (did: DID, name: string) => ReactNode
  /** Opens the profile of a participant whose picture was clicked. */
  openProfile?: (did: DID, name: string) => void
  /** MsgObject v2 relations (`relates_to`): edit / recall / delete / react / reply. */
  relations?: {
    capabilities: (message: MessageObject) => MessageRelationCapabilities
    reply: (message: MessageObject) => void
    edit: (message: MessageObject) => void
    redact: (message: MessageObject) => Promise<void>
    react: (message: MessageObject, key: string) => Promise<void>
    /** Cancels the viewer's own reaction with `key` (a `redact` of the reaction message). */
    unreact: (message: MessageObject, key: string) => Promise<void>
  }
  /** Opens the target picker that posts a copy of the message to another session. */
  forward?: (message: MessageObject) => void
  /** Removes the message from the viewer's own view only (other participants keep it). */
  remove?: (message: MessageObject) => Promise<void>
  /** Pins the message to the session panel, or unpins it when it is the pinned one. */
  pin?: { isPinned: (message: MessageObject) => boolean; toggle: (message: MessageObject) => Promise<void> }
  /** Opens the details of a message (original, effective content, edits, delivery, task); `worklog`: on that session's work log. */
  openDetails?: (message: MessageObject, worklog?: WorklogDestination) => void
  /**
   * The viewer owns the Agent of this conversation and may control its Turns
   * (stop, resume; `TurnControls`). `inputOf`: the viewer's message the Turn
   * of a placeholder handles, when it can still be retracted; `retract`
   * sends the redact the Agent takes as "this input is withdrawn".
   */
  agentTurn?: {
    inputOf: (anchor: MessageObject, task: TaskWatchDetail | undefined) => MessageObject | null
    retract: (input: MessageObject) => Promise<void>
  }
  /** Read receipt of an own group message, when the session shows receipts. */
  readReceipt?: (message: MessageObject) => ReadReceipt | null
  /** The viewer may answer, acknowledge and dismiss notification cards (the owner, never an observer). */
  handleNotify?: boolean
  /** Marks the record of a notification card read: a question the owner has seen, which stays open until answered. */
  markNotifyRead?: (message: MessageObject) => void
  /** The viewer may answer friend request cards (the owner, never an observer). */
  answerFriendRequests?: boolean
}

export const ConversationMessageActionsContext = createContext<ConversationMessageActions>({})
