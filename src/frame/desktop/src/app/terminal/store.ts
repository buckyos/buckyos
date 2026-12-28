import { leavePage, reason, request, terminalId, TerminalError, type Command, type Device, type Frame, type Layout, type Tab } from './rpc'

type Notice = { reason: string; retry?: () => void }
type Mutation = 'open' | 'select' | 'create' | 'retry' | 'close' | 'rename' | 'reorder'
type WindowState = { layout?: Layout; loading?: boolean; notice?: Notice }

class Observable<T> {
  private listeners = new Set<() => void>()
  protected state: T

  constructor(initial: T) { this.state = initial }

  subscribe = (listener: () => void) => {
    this.listeners.add(listener)
    return () => { this.listeners.delete(listener) }
  }

  snapshot = () => this.state

  protected publish(next: T) {
    this.state = next
    for (const listener of this.listeners) listener()
  }
}

export class TerminalWindow extends Observable<WindowState> {
  private client = terminalId()
  private active = false
  private readingLayout = false
  private writes = Promise.resolve()
  readonly sessions = new Map<string, Session>()

  constructor() { super({}) }

  connect = () => {
    if (this.active) return
    this.active = true
    this.client = terminalId()
    void this.mutate('open')
  }

  disconnect = (blocked = false, unloading = false) => {
    if (!this.active) return
    this.active = false
    this.readingLayout = false
    this.writes = Promise.resolve()
    for (const session of this.sessions.values()) session.stop()
    this.sessions.clear()
    if (blocked) this.publish({ notice: { reason: 'forbidden', retry: this.connect } })
    void (unloading ? leavePage(this.client) : request('detach', { client_id: this.client })).catch(() => {})
  }

  async call<T>(method: string, params: Record<string, unknown> = {}): Promise<T> {
    const client = this.client
    if (!this.active) throw new TerminalError('forbidden')
    try {
      const value = await request<T>(method, { ...params, client_id: client })
      if (!this.active || client !== this.client) throw new TerminalError('disconnected')
      return value
    } catch (error) {
      if (reason(error) === 'forbidden' && this.client === client) this.disconnect(true)
      throw error
    }
  }

  devices = async () => (await this.call<{ devices: Device[] }>('devices')).devices

  private accept(next: Layout, background = false) {
    const previous = this.state.layout
    if (!Array.isArray(next.tabs)) throw new TerminalError('storage')
    if (previous && next.revision < previous.revision) return
    const selected = background && previous?.selected && next.tabs.some(tab => tab.id === previous.selected)
      ? previous.selected : next.selected
    for (const [id, session] of this.sessions) {
      if (!next.tabs.some(tab => tab.id === id)) {
        session.stop()
        this.sessions.delete(id)
      }
    }
    for (const tab of next.tabs) {
      if (!this.sessions.has(tab.id)) this.sessions.set(tab.id, new Session(this, tab))
    }
    this.publish({ layout: { ...next, selected }, notice: background ? this.state.notice : undefined })
    for (const tab of next.tabs) {
      const session = this.sessions.get(tab.id)!
      session.show(tab.id === selected)
      if (tab.pending_close && !session.snapshot().closing) session.closing()
    }
  }

  async reconcile(revision?: number) {
    if (!this.active || this.readingLayout || (revision !== undefined && revision === this.state.layout?.revision)) return
    this.readingLayout = true
    const client = this.client
    try {
      this.accept(await this.call<Layout>('layout'), true)
    } catch {
      if (this.active && client === this.client) this.publish({ ...this.state, notice: { reason: 'storage', retry: () => void this.reconcile() } })
    } finally {
      if (this.client === client) this.readingLayout = false
    }
  }

  mutate(method: Mutation, params: Record<string, unknown> = {}) {
    const client = this.client
    this.writes = this.writes.then(() => {
      if (this.active && client === this.client) return this.change(client, method, params)
    })
  }

  private async change(client: string, method: Mutation, params: Record<string, unknown>) {
    this.publish({ ...this.state, loading: true, notice: undefined })
    try {
      this.accept(await this.call<Layout>(method, params))
      if (method === 'retry') this.sessions.get(String(params.id))?.refresh()
    } catch (error) {
      if (!this.active || this.client !== client) return
      const code = reason(error)
      if (method === 'close' && code === 'disconnected') this.sessions.get(String(params.id))?.closing()
      const retry = () => void this.mutate(method, params)
      this.publish({ layout: this.state.layout, notice: { reason: code, retry: method === 'open' || method === 'create' ? retry : undefined } })
      if (method !== 'open') void this.reconcile()
    }
  }

  dismiss = () => this.publish({ ...this.state, notice: undefined })
}

interface SessionState {
  frame?: Frame
  paused?: string
  closing?: boolean
  executing?: boolean
}

export class Session extends Observable<SessionState> {
  private owner: TerminalWindow
  private tab: Tab
  private generation = 0
  private timer?: number
  private visible?: boolean
  private stopped = false
  private writing = false
  private input = ''
  private pending?: Command
  private dimensions?: string
  private applyFrame?: (frame: Frame) => void
  private cursor?: number

  attach(render: (frame: Frame) => void) {
    this.applyFrame = render
    this.cursor = undefined
    this.schedule(this.visible ? 0 : 150)
    return () => { this.applyFrame = undefined }
  }

  constructor(owner: TerminalWindow, tab: Tab) {
    super({})
    this.owner = owner
    this.tab = tab
  }

  get pendingCommand() { return this.pending?.command }

  get writable() {
    const { paused, frame, closing } = this.state
    return !this.stopped && !paused && !closing && frame?.state === 'running' && !!frame.lease
  }

  private schedule(ms: number) {
    window.clearTimeout(this.timer)
    if (!this.stopped) this.timer = window.setTimeout(() => void this.read(), ms)
  }

  show(active: boolean) {
    if (this.visible === active) return
    const initial = this.visible === undefined
    this.visible = active
    if (active || initial) this.schedule(active ? 0 : 150)
  }

  refresh = () => {
    this.generation++
    this.schedule(0)
  }

  private pause(error: unknown) {
    this.generation++
    this.input = ''
    this.dimensions = undefined
    this.publish({ ...this.state, paused: reason(error), executing: false })
    this.schedule(1200)
  }

  offline = () => this.pause(new TerminalError('disconnected'))

  closing() {
    this.publish({ ...this.state, closing: true })
    this.refresh()
  }

  stop() {
    this.stopped = true
    this.generation++
    window.clearTimeout(this.timer)
    this.input = ''
    this.pending = undefined
    this.publish({})
  }

  private async read() {
    const generation = ++this.generation
    const previous = this.state.frame
    const local = this.tab.kind === 'local'
    const known = previous?.commands?.filter(item => item.state === 'completed' || item.state === 'failed' || item.state === 'expired') ?? []
    const wait = local && this.cursor !== undefined && this.visible && previous?.state === 'running' && !this.state.paused
    try {
      const frame = await this.owner.call<Frame>('read', {
        id: this.tab.id,
        ...(local ? { after: this.cursor, wait: !!wait } : { known: known.map(item => item.id) }),
      })
      if (generation !== this.generation) return
      if (frame.state === 'removed') {
        this.publish({ frame })
        void this.owner.reconcile()
      } else {
        if (frame.state === 'blocked') {
          this.pending = undefined
          this.input = ''
          frame.commands = undefined
        } else if (local) {
          if (this.applyFrame) {
            this.applyFrame(frame)
            this.cursor = frame.cursor
          }
          frame.data = undefined
        } else if (frame.state === 'offline') {
          frame.commands = previous?.commands
        } else {
          frame.commands = frame.commands?.map(item => {
            const old = previous?.commands?.find(command => command.id === item.id)
            if (item.unchanged && old) return old
            const command = this.pending?.id === item.id ? this.pending.command : old?.command
            return { ...item, command: item.command ?? command }
          })
          if (frame.commands?.some(command => command.id === this.pending?.id)) this.pending = undefined
          else if (this.pending && !this.state.executing) {
            frame.commands = [...(frame.commands ?? []), { ...this.pending, state: 'unknown' }]
          }
        }
        if (frame.lease !== previous?.lease) {
          this.input = ''
          this.dimensions = undefined
        }
        this.publish({ frame, closing: this.state.closing && frame.state === 'running', executing: !!this.pending && this.state.executing })
        void this.owner.reconcile(frame.revision)
      }
      const interval = local && frame.state === 'running' ? 12 : 1000
      this.schedule(this.visible ? interval : 2000)
    } catch (error) {
      if (generation === this.generation) this.pause(error)
    }
  }

  async takeOver() {
    try {
      await this.owner.call('takeover', { id: this.tab.id })
      this.refresh()
    } catch (error) {
      if (!this.stopped) this.pause(error)
    }
  }

  resize(cols: number, rows: number) {
    const dimensions = cols + 'x' + rows
    if (!this.writable || !this.visible || this.dimensions === dimensions) return
    this.dimensions = dimensions
    const { lease } = this.state.frame!
    void this.owner.call('resize', { id: this.tab.id, lease, cols, rows }).catch(error => {
      if (!this.stopped && lease === this.state.frame?.lease) this.pause(error)
    })
  }

  async send(data: string) {
    if (!this.writable || !this.visible) return
    this.input += data
    if (this.writing) return
    this.writing = true
    try {
      while (this.input && this.writable) {
        let length = Math.min(16384, this.input.length)
        if (/[\uD800-\uDBFF]/.test(this.input[length - 1])) length--
        const data = this.input.slice(0, length)
        this.input = this.input.slice(length)
        if (!length) break
        await this.owner.call('input', { id: this.tab.id, lease: this.state.frame!.lease, data })
      }
    } catch (error) {
      if (!this.stopped) this.pause(error)
    } finally {
      this.writing = false
    }
  }

  async exec(command: string) {
    if (!this.writable || !this.visible || this.state.executing || this.state.frame?.commands?.some(item => item.state === 'running')) return
    const operation_id = terminalId()
    this.pending = { id: operation_id, state: 'running', command }
    this.publish({ ...this.state, executing: true })
    try {
      await this.owner.call('exec', { id: this.tab.id, lease: this.state.frame!.lease, operation_id, command })
      if (!this.stopped) this.refresh()
    } catch (error) {
      if (reason(error) !== 'disconnected') this.pending = undefined
      if (!this.stopped) this.pause(error)
    }
  }
}
