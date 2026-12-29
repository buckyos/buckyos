/* ── A system page as the app side of `buckyos.app-frame` ──
 *
 * In the BuckyOS client these pages are the top document of a native window or a mobile container, and the client is
 * their host. In a browser tab there is no host, and the page stands for itself. One connection per document.
 */

import { getBuckyApi, getRuntimeEnvironment } from 'buckyos'
import { AppFrameClient, HEADER_V2_CAPABILITY, type AppOpenReply, type CloseDecision, type FrameInit, type FrameInsets, type HeaderEvent, type HeaderState } from 'buckyos/app-frame'
import type { ContentHints, OpenRequest, ShareRequest, ShareStatus } from 'buckyos/content'
import type { AppOpenRequest } from 'buckyos/open-app'
import { matchSupportedLocale, type SupportedLocale, type ThemeMode } from '../../models/ui'
import type { StandalonePageValue } from './context'

export interface FrameHandlers {
  beforeClose: (reason: 'user' | 'logout' | 'shell') => Promise<boolean>
  back: () => boolean
  /** The app edits the account's appearance and is shown in it, not in the client's. */
  ownAppearance: boolean
  /** The user used the header the client draws for this page. */
  headerEvent?: (event: HeaderEvent) => void
}

/** How the client shows the page. It is not this page's setting: it is neither stored nor saved to the account. */
export interface FrameAppearance { theme: ThemeMode; locale?: SupportedLocale }

/** The client waits 3 s for the answer to "may this window close" (the websdk's `AppFrameHost`), and then closes it
 * anyway: a page still asking its user after this long says so (`pending`), and closes the window itself once the user
 * agrees. A shorter wait is answered as it is, so that a logout of the client goes on after a page's quick check. */
const CLOSE_ANSWER_MS = 2000
/** How long the client's next question is answered yes after the user agreed: it comes from the close the page asks for. */
const AGREED_MS = 5000

/** The client may say how it shows the page before the handshake, so that the first paint is right. */
function initialPresentation(): StandalonePageValue['presentation'] {
  const env = getBuckyApi()?.env as { presentation?: unknown } | undefined
  return env?.presentation === 'tab' ? 'tab' : 'window'
}

class StandaloneFrame {
  private page: StandalonePageValue = { container: getRuntimeEnvironment().container, presentation: initialPresentation() }
  private client: AppFrameClient | null = null
  private closePending = false
  private handlers: FrameHandlers | null = null
  private listeners = new Set<() => void>()
  private focusListeners = new Set<() => void>()
  private title: { title: string; dirty: boolean } | null = null
  private appearance: FrameAppearance | null = null
  /** The page's answer while it asks its user, and whether the client was told to wait for it. */
  private asking: { answer: Promise<boolean>; told: boolean } | null = null
  private agreedUntil = 0
  private insets: FrameInsets = { top: 0, bottom: 0 }
  private headerV2 = false
  private share: ShareRequest | null = null
  /** The scroller to report to the client, kept until there is a connection. */
  private scroller: { element?: Element } | null = null
  private stopScroll: (() => void) | null = null

  get inClient(): boolean { return this.page.container !== 'browser' }

  subscribe = (listener: () => void) => {
    this.listeners.add(listener)
    return () => { this.listeners.delete(listener) }
  }

  getPage = (): StandalonePageValue => this.page

  onFocus(listener: () => void) {
    this.focusListeners.add(listener)
    return () => { this.focusListeners.delete(listener) }
  }

  getAppearance = (): FrameAppearance | null => (this.handlers?.ownAppearance ? null : this.appearance)

  /** How much of the page the client's header and bars cover (also on the document as `--buckyos-inset-*`). */
  getInsets = (): FrameInsets => this.insets

  /** Whether the client draws the header of this version (`header.v2`): the page then sends it the whole header. */
  getDrawsHeader = (): boolean => this.headerV2

  /** What another App shared with this page, until `settleShare`. */
  getShare = (): ShareRequest | null => this.share

  /** A later share takes the place of one that is not settled. */
  private shared(share: ShareRequest) {
    if (this.share) this.client?.shareResult(this.share.requestId, 'canceled')
    this.share = share
    this.listeners.forEach((listener) => listener())
  }

  /** Tells the client how the share ended: `done` when its content was sent or written, files included. */
  settleShare(requestId: string, status: ShareStatus) {
    if (this.share?.requestId !== requestId) return
    this.share = null
    this.client?.shareResult(requestId, status)
    this.listeners.forEach((listener) => listener())
  }

  /** Connects to the client (once) and takes over its requests; returns the function that gives them up. */
  connect(handlers: FrameHandlers): () => void {
    this.handlers = handlers
    this.ensureClient()
    return () => { if (this.handlers === handlers) this.handlers = null }
  }

  private ensureClient() {
    if (this.inClient && !this.client) {
      this.client = new AppFrameClient({
        shellOrigin: window.location.origin,
        systemOrigin: window.location.origin,
        onInit: (init) => this.initialized(init),
        onBeforeClose: (reason) => this.beforeClose(reason),
        onBack: () => this.handlers?.back() ?? false,
        onShare: (share) => this.shared(share),
        onFocus: (focused) => { if (focused) this.focusListeners.forEach((listener) => listener()) },
        onTheme: (theme) => this.setAppearance(theme.mode, this.appearance?.locale),
        onLocale: (locale) => this.setAppearance(this.appearance?.theme ?? 'light', matchSupportedLocale(locale) ?? undefined),
        onHeaderEvent: (event) => this.handlers?.headerEvent?.(event),
        onInsets: (insets) => {
          if (insets.top === this.insets.top && insets.bottom === this.insets.bottom) return
          this.insets = insets
          this.listeners.forEach((listener) => listener())
        },
      })
      if (this.scroller) this.stopScroll = this.client.observeScroll(this.scroller.element)
    }
  }

  private reported = ''

  /** Reports a scroll sample of a scroller the page follows itself (`watchScrollWithin`); only a change is sent. */
  reportScroll(sample: { top: number; end: boolean }) {
    if (!this.headerV2 || !this.client) return
    const top = Math.max(0, Math.round(sample.top))
    const key = `${top}/${sample.end}`
    if (key === this.reported) return
    this.reported = key
    this.client.send('frame.scroll', { top, end: sample.end })
  }

  /** Reports the page's main scroller (the document when none is given) to the client, which hides its bars while it scrolls on. */
  observeScroll(element?: Element): () => void {
    const scroller = { element }
    this.scroller = scroller
    this.stopScroll?.()
    this.stopScroll = this.client?.observeScroll(element) ?? null
    return () => {
      if (this.scroller !== scroller) return
      this.scroller = null
      this.stopScroll?.()
      this.stopScroll = null
    }
  }

  /** The client asks whether the window may close. The page asks once at a time (another question waits for the same
   * answer); one that takes longer than the client waits makes the client keep the window, and the page closes it when
   * the user agrees. */
  private async beforeClose(reason: 'user' | 'logout' | 'shell'): Promise<CloseDecision> {
    if (Date.now() < this.agreedUntil) {
      this.agreedUntil = 0
      return 'allow'
    }
    if (!this.asking) {
      const next = { answer: Promise.resolve().then(() => this.handlers?.beforeClose(reason) ?? true).catch(() => false), told: false }
      this.asking = next
      void next.answer.then((go) => {
        this.asking = null
        if (!go || !next.told) return
        this.agreedUntil = Date.now() + AGREED_MS
        this.client?.requestClose()
      })
    }
    const asking = this.asking
    let timer: ReturnType<typeof setTimeout> | undefined
    // told before the answer can come: an answer after this closes the window itself
    const later = new Promise<null>((resolve) => { timer = setTimeout(() => { asking.told = true; resolve(null) }, CLOSE_ANSWER_MS) })
    const go = await Promise.race([asking.answer, later])
    clearTimeout(timer)
    if (go === null) return 'pending'
    return go ? 'allow' : 'deny'
  }

  private initialized(init: FrameInit) {
    if (this.closePending) {
      this.closePending = false
      this.client?.requestClose()
    }
    const presentation = init.presentation === 'tab' ? 'tab' : 'window'
    const container = init.container ?? this.page.container
    if (presentation !== this.page.presentation || container !== this.page.container) {
      this.page = { container, presentation }
      this.listeners.forEach((listener) => listener())
    }
    this.setAppearance(init.theme.mode, matchSupportedLocale(init.locale) ?? undefined)
    if (this.title) this.client?.setTitle(this.title.title, this.title.dirty)
    // Who draws the header is known now.
    this.headerV2 = init.shellCapabilities.includes(HEADER_V2_CAPABILITY)
    this.listeners.forEach((listener) => listener())
  }

  private setAppearance(theme: ThemeMode, locale: SupportedLocale | undefined) {
    if (this.appearance?.theme === theme && this.appearance.locale === locale) return
    this.appearance = { theme, locale }
    this.listeners.forEach((listener) => listener())
  }

  setTitle(title: string) {
    this.title = { title, dirty: false }
    this.client?.setTitle(title)
  }

  setHeader(header: HeaderState) {
    this.client?.setHeader(header)
  }

  requestClose() {
    this.ensureClient()
    if (this.client?.init) this.client.requestClose()
    else this.closePending = this.inClient
  }

  openApp(request: AppOpenRequest): Promise<AppOpenReply> {
    return this.client?.openApp(request) ?? Promise.resolve({ ok: false, code: 'unsupported' })
  }

  /** Hands content to the client to open; false when it does not take it. */
  openContent(request: Omit<OpenRequest, 'requestId'>, options: { newWindow?: boolean; hints?: ContentHints }): boolean {
    if (!this.client?.init?.shellCapabilities.includes('content.open')) return false
    return this.client.openContent(request, 'default', options)
  }
}

export const standaloneFrame = new StandaloneFrame()
