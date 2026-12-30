/* eslint-disable react-refresh/only-export-components */
/* ── What each window puts into the mobile title row (TODO.md §4.3) ──
 *
 * An App inside a window registers its Back, its header (`HeaderState`, as an iframe App sends it with `setHeader`),
 * its part of the "more" menu and its main scroller. Everything is kept by window id, so the title row shows the front
 * window's and a window behind never leaks into it; the same registry would serve the desktop window's title bar.
 * Registrations from outside any window (the title row's own search) take part in Back for every window.
 */

import { createContext, useCallback, useContext, useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore, type ReactNode, type RefObject } from 'react'
import type { FrameInsets, HeaderEvent, HeaderMenuItem, HeaderState } from 'buckyos/app-frame'
import { mergeHeader } from '@buckyos/desktop-shared/appframe/header'
import { nextScrollHide, scrollHideStart, type ScrollHideState, type ScrollSample } from '@buckyos/desktop-shared/appframe/scrollHide'

type HeaderEventHandler = (event: HeaderEvent) => void

interface Slot<T> { id: symbol; seq: number; value: T }

/** A header registration; a `cover` one is a page over the whole window (a viewer, a dialog): while it is mounted the
 * row shows only it and what was registered after it, not the header and menu entries of the page under it. A cover
 * that `keepTitle`s (a dialog card over the page) still shows the page's title and subtitle, and nothing else of it. */
interface HeaderSlot { state: HeaderState; onEvent?: HeaderEventHandler; cover?: boolean; keepTitle?: boolean }

interface WindowSlots {
  reopen?: () => void
  back: Array<Slot<(() => void) | null>>
  header: Array<Slot<HeaderSlot>>
  menu: Array<Slot<{ items: HeaderMenuItem[]; onSelect: (id: string) => void }>>
  scroller: Element | null
}

export interface WindowChromeSnapshot {
  reopen?: () => void
  canGoBack: boolean
  /** Every header registration of the window, merged in mount order (a later one overrides what it sets). */
  header: HeaderState
  /** The window's part of the "more" menu, in mount order. */
  menu: HeaderMenuItem[]
  scroller: Element | null
  /** The scroll-hide state of the window's main scroller (footer tabs, an immersive second row). */
  scroll: ScrollHideState
  /** How much of the window's content the host's title row and bars cover (an iframe App is told with `frame.insets`). */
  insets: FrameInsets
  /** The host draws the title row for this window, its "more" menu included (not every phone-sized window has one). */
  titleRow: boolean
}

const noInsets: FrameInsets = { top: 0, bottom: 0 }
const emptySnapshot: WindowChromeSnapshot = { canGoBack: false, header: {}, menu: [], scroller: null, scroll: scrollHideStart(), insets: noInsets, titleRow: false }
/** Registrations outside any window. */
const GLOBAL = ''

const headerFieldOf: Record<HeaderEvent['kind'], keyof HeaderState> = {
  search: 'search', item: 'second_row', address: 'second_row', address_action: 'second_row', title: 'title_menu', list: 'list', menu: 'menu',
}

/** The part of the header an event comes from: a title without an entry is the title panel's. */
const fieldOfEvent = (event: HeaderEvent): keyof HeaderState => (event.kind === 'title' && event.id === undefined ? 'title_panel' : headerFieldOf[event.kind])

function definedFields(state: HeaderState): HeaderState {
  return Object.fromEntries(Object.entries(state).filter(([, value]) => value !== undefined)) as HeaderState
}

export class WindowChromeStore {
  private windows = new Map<string, WindowSlots>()
  private snapshots = new Map<string, WindowChromeSnapshot>()
  private scrolls = new Map<string, ScrollHideState>()
  private insets = new Map<string, FrameInsets>()
  private titleRows = new Set<string>()
  private listeners = new Set<() => void>()
  private seq = 0

  subscribe = (listener: () => void) => {
    this.listeners.add(listener)
    return () => { this.listeners.delete(listener) }
  }

  private slots(windowId: string): WindowSlots {
    let slots = this.windows.get(windowId)
    if (!slots) {
      slots = { back: [], header: [], menu: [], scroller: null }
      this.windows.set(windowId, slots)
    }
    return slots
  }

  private changed(windowId: string) {
    this.snapshots.delete(windowId)
    if (windowId === GLOBAL) this.snapshots.clear()
    this.listeners.forEach((listener) => listener())
  }

  private put<T>(list: Array<Slot<T>>, id: symbol, value: T | undefined) {
    const index = list.findIndex((slot) => slot.id === id)
    if (value === undefined) { if (index >= 0) list.splice(index, 1) }
    else if (index >= 0) list[index].value = value
    else list.push({ id, seq: ++this.seq, value })
  }

  setBack(windowId: string, id: symbol, handler: (() => void) | null | undefined) {
    const list = this.slots(windowId).back
    const had = list.some((slot) => slot.value !== null)
    this.put(list, id, handler)
    // A new function for the same Back (an inline callback, every render) changes nothing anyone shows.
    if (list.some((slot) => slot.value !== null) !== had) this.changed(windowId)
  }

  setHeader(windowId: string, id: symbol, header: HeaderSlot | undefined) {
    this.put(this.slots(windowId).header, id, header)
    this.changed(windowId)
  }

  setMenu(windowId: string, id: symbol, menu: { items: HeaderMenuItem[]; onSelect: (id: string) => void } | undefined) {
    this.put(this.slots(windowId).menu, id, menu)
    this.changed(windowId)
  }

  setReopen(windowId: string, reopen: (() => void) | undefined) {
    this.slots(windowId).reopen = reopen
    this.changed(windowId)
  }

  setScroller(windowId: string, element: Element | null) {
    const slots = this.slots(windowId)
    if (slots.scroller === element) return
    slots.scroller = element
    this.changed(windowId)
  }

  /** The window's main scroller moved; a reset (another tab, the window shown) passes no sample. */
  scrolled(windowId: string, sample?: ScrollSample) {
    const current = this.scrolls.get(windowId) ?? scrollHideStart()
    const next = sample ? nextScrollHide(current, sample) : scrollHideStart(current.top)
    if (next.hidden === current.hidden && (next.top > 0) === (current.top > 0)) {
      this.scrolls.set(windowId, next)
      return
    }
    this.scrolls.set(windowId, next)
    this.changed(windowId)
  }

  setInsets(windowId: string, insets: FrameInsets) {
    const current = this.insets.get(windowId)
    if (current?.top === insets.top && current.bottom === insets.bottom) return
    this.insets.set(windowId, insets)
    this.changed(windowId)
  }

  setTitleRow(windowId: string, shown: boolean) {
    if (this.titleRows.has(windowId) === shown) return
    if (shown) this.titleRows.add(windowId)
    else this.titleRows.delete(windowId)
    this.changed(windowId)
  }

  forget(windowId: string) {
    this.windows.delete(windowId)
    this.scrolls.delete(windowId)
    this.insets.delete(windowId)
    this.titleRows.delete(windowId)
    this.changed(windowId)
  }

  getSnapshot = (windowId: string): WindowChromeSnapshot => {
    const cached = this.snapshots.get(windowId)
    if (cached) return cached
    const own = this.windows.get(windowId)
    const global = windowId === GLOBAL ? undefined : this.windows.get(GLOBAL)
    if (!own && !global && !this.scrolls.has(windowId) && !this.insets.has(windowId) && !this.titleRows.has(windowId)) return emptySnapshot
    const back = [...(own?.back ?? []), ...(global?.back ?? [])]
    const from = this.coverSeq(windowId)
    const headers = own?.header ?? []
    const merged = (slots: Array<Slot<HeaderSlot>>) => slots.reduce<HeaderState>((state, slot) => mergeHeader(state, definedFields(slot.value.state)), {})
    let header = merged(headers.filter((slot) => slot.seq >= from))
    if (headers.find((slot) => slot.seq === from)?.value.keepTitle) {
      const under = merged(headers.filter((slot) => slot.seq < from))
      header = { ...definedFields({ title: under.title, subtitle: under.subtitle }), ...header }
    }
    const snapshot: WindowChromeSnapshot = {
      reopen: from ? undefined : own?.reopen,
      canGoBack: back.some((slot) => slot.value !== null),
      header,
      menu: (own?.menu ?? []).filter((slot) => slot.seq > from).flatMap((slot) => slot.value.items),
      scroller: own?.scroller ?? null,
      scroll: this.scrolls.get(windowId) ?? scrollHideStart(),
      insets: this.insets.get(windowId) ?? noInsets,
      titleRow: this.titleRows.has(windowId),
    }
    this.snapshots.set(windowId, snapshot)
    return snapshot
  }

  /** Where the registrations shown start: the latest cover, or the first one. */
  private coverSeq(windowId: string): number {
    return (this.windows.get(windowId)?.header ?? []).findLast((slot) => slot.value.cover)?.seq ?? 0
  }

  /** The latest Back registered for the window (or outside any window); false when there is none. */
  goBack(windowId: string): boolean {
    const own = this.windows.get(windowId)?.back ?? []
    const global = windowId === GLOBAL ? [] : this.windows.get(GLOBAL)?.back ?? []
    const latest = [...own, ...global].filter((slot) => slot.value !== null).sort((a, b) => a.seq - b.seq).at(-1)
    latest?.value?.()
    return Boolean(latest)
  }

  /** Hands an event of the title row to the registration that put the part used into the header. */
  dispatch(windowId: string, event: HeaderEvent) {
    const field = fieldOfEvent(event)
    const from = this.coverSeq(windowId)
    const owner = (this.windows.get(windowId)?.header ?? []).findLast((slot) => slot.seq >= from && slot.value.state[field] !== undefined)
    owner?.value.onEvent?.(event)
  }

  selectMenu(windowId: string, itemId: string) {
    const from = this.coverSeq(windowId)
    const owner = (this.windows.get(windowId)?.menu ?? []).findLast((slot) => slot.seq > from && slot.value.items.some((item) => item.id === itemId))
    owner?.value.onSelect(itemId)
  }
}

const ChromeStoreContext = createContext<WindowChromeStore | null>(null)
const WindowScopeContext = createContext<string>(GLOBAL)

/** Lives in DesktopRoute and in a standalone page: the registry the title row reads. */
export function MobileNavProvider({ children }: { children: ReactNode }) {
  const [store] = useState(() => new WindowChromeStore())
  return <ChromeStoreContext.Provider value={store}>{children}</ChromeStoreContext.Provider>
}

/** Everything inside belongs to this window. */
export function MobileWindowScope({ windowId, children }: { windowId: string | undefined; children: ReactNode }) {
  const store = useContext(ChromeStoreContext)
  useEffect(() => () => { if (windowId) store?.forget(windowId) }, [store, windowId])
  return <WindowScopeContext.Provider value={windowId ?? GLOBAL}>{children}</WindowScopeContext.Provider>
}

export function useWindowChromeStore(): WindowChromeStore | null {
  return useContext(ChromeStoreContext)
}

/** The id of the window this component is in ('' outside any). */
export function useWindowScope(): string {
  return useContext(WindowScopeContext)
}

const noopSubscribe = () => () => {}

/** What a window registered; read by the host's title row. */
export function useWindowChrome(windowId: string | undefined): WindowChromeSnapshot {
  const store = useContext(ChromeStoreContext)
  const id = windowId ?? GLOBAL
  return useSyncExternalStore(store?.subscribe ?? noopSubscribe, () => store?.getSnapshot(id) ?? emptySnapshot)
}

/** Whether the host draws a title row, with its "more" menu, for the window this component is in: a page then puts its
 * actions there (`useWindowMenu`) instead of a bar of its own. */
export function useWindowTitleRow(): boolean {
  return useWindowChrome(useWindowScope()).titleRow
}

/** The scroll-hide state of the window this component is in (the footer tabs follow it). */
export function useWindowScrollState(): ScrollHideState {
  return useWindowChrome(useWindowScope()).scroll
}

/**
 * Registers a back handler of the page shown: pass a callback on a secondary page, or null on the root page.
 * The latest one registered (a dialog over the App) handles Back.
 */
export function useMobileBackHandler(handler: (() => void) | null) {
  const store = useContext(ChromeStoreContext)
  const windowId = useContext(WindowScopeContext)
  const [id] = useState(() => Symbol('back'))
  useEffect(() => () => store?.setBack(windowId, id, undefined), [id, store, windowId])
  useEffect(() => { store?.setBack(windowId, id, handler) }, [handler, id, store, windowId])
}

/**
 * What this window puts into the phone's title row (TODO.md §4.1): title, subtitle, title menu or title panel, list
 * button, search, second row (an address row may end with an action). `null` takes the registration back. Events of
 * the parts this call set come to `onEvent`; registrations mounted later override the fields they set. `cover`: a page
 * over the whole window (a viewer, a dialog) — the row shows only this and what mounts after it, not the header and
 * menu entries of the page under it; with `keepTitle` the page's title and subtitle stay (a dialog card over it).
 */
export function useMobileHeader(state: HeaderState | null, onEvent?: HeaderEventHandler, options?: { cover?: boolean; keepTitle?: boolean }) {
  const store = useContext(ChromeStoreContext)
  const windowId = useContext(WindowScopeContext)
  const [id] = useState(() => Symbol('header'))
  const latest = useRef(onEvent)
  useLayoutEffect(() => { latest.current = onEvent })
  const dispatch = useCallback((event: HeaderEvent) => latest.current?.(event), [])
  // By value: callers pass a literal, which is a new object on every render.
  const key = state ? JSON.stringify(state) : null
  const cover = options?.cover === true
  const keepTitle = cover && options?.keepTitle === true
  useLayoutEffect(() => {
    store?.setHeader(windowId, id, key === null ? undefined : { state: JSON.parse(key) as HeaderState, onEvent: dispatch, ...(cover ? { cover } : {}), ...(keepTitle ? { keepTitle } : {}) })
  }, [cover, dispatch, id, keepTitle, key, store, windowId])
  useEffect(() => () => store?.setHeader(windowId, id, undefined), [id, store, windowId])
}

/** Registers this window's part of the "more" menu; the host adds its own items after it. */
export function useWindowMenu(items: HeaderMenuItem[], onSelect: (id: string) => void) {
  const store = useContext(ChromeStoreContext)
  const windowId = useContext(WindowScopeContext)
  const [id] = useState(() => Symbol('menu'))
  const latest = useRef(onSelect)
  useLayoutEffect(() => { latest.current = onSelect })
  const select = useCallback((itemId: string) => latest.current(itemId), [])
  const key = JSON.stringify(items)
  useLayoutEffect(() => {
    const parsed = JSON.parse(key) as HeaderMenuItem[]
    store?.setMenu(windowId, id, parsed.length ? { items: parsed, onSelect: select } : undefined)
  }, [id, key, select, store, windowId])
  useEffect(() => () => store?.setMenu(windowId, id, undefined), [id, store, windowId])
}

/** Registers the window's main scroller (an element or a ref to one): the footer tabs and the title row follow it. */
export function useAppScrollContainer(target: RefObject<Element | null> | Element | null) {
  const store = useContext(ChromeStoreContext)
  const windowId = useContext(WindowScopeContext)
  const last = useRef<Element | null>(null)
  // After every commit: a ref is only set once the element is mounted, and it may move to another element.
  useLayoutEffect(() => {
    const element = (target && 'current' in target ? target.current : target) ?? null
    if (!windowId || element === last.current) return
    last.current = element
    store?.setScroller(windowId, element)
  })
  useEffect(() => () => {
    if (windowId && store?.getSnapshot(windowId).scroller === last.current) store?.setScroller(windowId, null)
    last.current = null
  }, [store, windowId])
}
