import { useLayoutEffect, useRef, useState, useSyncExternalStore } from 'react'
import { Terminal } from '@xterm/xterm'
import { FitAddon } from '@xterm/addon-fit'
import '@xterm/xterm/css/xterm.css'
import { useI18n } from '../../i18n/provider'
import { useThemeMode } from '../../theme/provider'
import { copyText } from '../../components/delivery'
import { useTerminalDialogs } from './useTerminalDialogs'
import type { Frame, Tab } from './rpc'
import type { Session } from './store'

const font = 'Cascadia Mono, Consolas, SFMono-Regular, Menlo, DejaVu Sans Mono, monospace'

function LocalTerminal({ session, active }: { session: Session; active: boolean }) {
  const { t } = useI18n()
  const { fontSize } = useThemeMode()
  const { paste } = useTerminalDialogs()
  const host = useRef<HTMLDivElement>(null)
  const emulator = useRef<Terminal | null>(null)
  const measure = useRef<() => void>(() => {})
  const [replaying, setReplaying] = useState(false)
  const [copyFailed, setCopyFailed] = useState(false)
  const writable = session.writable && !replaying

  useLayoutEffect(() => {
    const node = host.current!
    const terminal = new Terminal({
      fontFamily: font, fontSize: 14, lineHeight: 1.32, scrollback: 5000, disableStdin: true,
      cursorBlink: true, allowProposedApi: false, allowTransparency: false,
      theme: {
        background: '#15242e', foreground: '#e1ebf0', cursor: '#85e4cb', cursorAccent: '#15242e',
        selectionBackground: '#356074', green: '#85e4cb', yellow: '#ffbf67', red: '#ff8585', blue: '#7bb9fa',
        brightBlack: '#8ea6b5', cyan: '#78d9e6', magenta: '#da9aea',
      },
    })
    const fit = new FitAddon()
    terminal.loadAddon(fit)
    terminal.open(node)
    emulator.current = terminal
    let live = true
    let restoring = 0
    let resizeTimer = 0
    measure.current = () => {
      if (!live || !session.writable || !node.clientWidth || !node.clientHeight) return
      const dims = fit.proposeDimensions()
      if (!dims) return
      session.resize(Math.min(400, Math.max(2, dims.cols)), Math.min(200, Math.max(2, dims.rows)))
    }
    const observer = new ResizeObserver(() => {
      window.clearTimeout(resizeTimer)
      resizeTimer = window.setTimeout(measure.current, 60)
    })
    observer.observe(node)
    terminal.onSelectionChange(() => setCopyFailed(false))
    terminal.onData(data => {
      if (!restoring && live) void session.send(data)
    })
    terminal.attachCustomKeyEventHandler(event => {
      const copy = (event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'c'
      if (copy && (event.shiftKey || terminal.hasSelection())) {
        if (event.shiftKey && event.type === 'keydown' && terminal.hasSelection()) {
          event.preventDefault()
          copyText(terminal.getSelection()).then(() => setCopyFailed(false), () => setCopyFailed(true))
        }
        return false
      }
      return true
    })
    const detach = session.attach(frame => {
      if (frame.reset) terminal.reset()
      if (frame.cols && frame.rows && (terminal.cols !== frame.cols || terminal.rows !== frame.rows)) {
        terminal.resize(frame.cols, frame.rows)
      }
      if (frame.data) {
        const bytes = Uint8Array.from(atob(frame.data), char => char.charCodeAt(0))
        if (frame.reset) {
          restoring++
          setReplaying(true)
        }
        terminal.write(bytes, frame.reset ? () => {
          restoring--
          if (live && !restoring) setReplaying(false)
        } : undefined)
      }
    })
    return () => {
      live = false
      detach()
      observer.disconnect()
      window.clearTimeout(resizeTimer)
      emulator.current = null
      terminal.dispose()
    }
  }, [session])

  useLayoutEffect(() => {
    emulator.current!.options.fontSize = Math.round(14 * fontSize.scale)
    measure.current()
  }, [fontSize, session])

  useLayoutEffect(() => {
    const terminal = emulator.current!
    terminal.options.disableStdin = !writable
    if (terminal.textarea) terminal.textarea.setAttribute('aria-label', t('terminal.input'))
    if (active) {
      measure.current()
      if (writable) terminal.focus()
    } else terminal.blur()
  }, [active, writable, t])

  return <>
    {copyFailed && <div role="alert" className="terminal-status">{t('delivery.failure.copyText')}</div>}
    <div className="terminal-display" ref={host} onPasteCapture={event => {
    const text = event.clipboardData.getData('text/plain')
    event.preventDefault()
    event.stopPropagation()
    const lease = session.snapshot().frame?.lease
    if (active && session.writable) void paste(text, true).then(value => {
      if (value && lease === session.snapshot().frame?.lease) emulator.current?.paste(value)
    })
  }} />
  </>
}

function Diagnostics({ session, active, name, frame, executing }: {
  session: Session; active: boolean; name: string; frame: Frame; executing?: boolean
}) {
  const { t } = useI18n()
  const { paste } = useTerminalDialogs()
  const [text, setText] = useState('')
  const prompt = useRef<HTMLInputElement>(null)
  const history = useRef<HTMLDivElement>(null)
  const follow = useRef(true)
  const running = executing || frame.commands?.some(command => command.state === 'running')
  const enabled = active && session.writable && !running
  useLayoutEffect(() => {
    if (enabled) prompt.current?.focus({ preventScroll: true })
  }, [enabled])
  useLayoutEffect(() => {
    const node = history.current!
    if (active && follow.current) node.scrollTop = node.scrollHeight
  }, [active, frame.commands, running])
  return <div ref={history} className="terminal-diagnostics" onScroll={event => {
    const node = event.currentTarget
    follow.current = node.scrollHeight - node.scrollTop - node.clientHeight < 20
  }}>
    <p className="terminal-note">{t('terminal.hint')}</p>
    {frame.commands?.map(item => <section key={item.id}>
      <p><span className="terminal-prompt">{name} › </span>{item.command || '#' + item.id.slice(0, 8)}</p>
      {item.stdout && <pre>{item.stdout}</pre>}
      {item.stderr && <pre className="terminal-stderr">{item.stderr}</pre>}
      {item.truncated && <p className="terminal-note">{t('terminal.outputTruncated')}</p>}
      <p className={item.state === 'failed' ? 'terminal-stderr' : 'terminal-note'}>
        {t('terminal.' + item.state)}{item.exit_code != null && ' · ' + t('terminal.code', '', { code: item.exit_code })}
      </p>
    </section>)}
    {executing && <section>
      <p><span className="terminal-prompt">{name} › </span>{session.pendingCommand}</p>
      <p className="terminal-note" role="status">{t('terminal.running')}</p>
    </section>}
    {!running && <form onSubmit={event => {
      event.preventDefault()
      if (!enabled || !text.trim()) return
      follow.current = true
      void session.exec(text)
      setText('')
    }}>
      <label className="terminal-prompt">{name} › </label>
      <input ref={prompt} readOnly={!enabled} aria-label={t('terminal.command')} autoComplete="off" autoCapitalize="off"
        autoCorrect="off" spellCheck={false} value={text} onChange={event => setText(event.target.value)}
        onKeyDown={event => { if (event.nativeEvent.isComposing && event.key === 'Enter') event.preventDefault() }}
        onPaste={event => {
          if (!enabled) return
          event.preventDefault()
          const input = event.currentTarget
          const start = input.selectionStart ?? text.length
          const end = input.selectionEnd ?? start
          void paste(event.clipboardData.getData('text/plain'), false).then(value => {
            if (value && session.snapshot().frame?.lease === frame.lease) setText(text.slice(0, start) + value + text.slice(end))
          })
        }} />
    </form>}
  </div>
}

export function TerminalPane({ session, tab, active, selected, retry, choose }: {
  session: Session; tab: Tab; active: boolean; selected: boolean; retry: () => void; choose: () => void
}) {
  const { t } = useI18n()
  const { frame, paused, closing, executing } = useSyncExternalStore(session.subscribe, session.snapshot)
  const local = tab.kind === 'local'
  const state = frame?.state
  const pending = tab.pending_close || closing || state === 'pending_close'
  const readOnly = state === 'running' && !frame?.lease && !paused && !pending
  const message = pending ? 'pending_close' : paused || (state !== 'running' && state !== 'exited' && (frame?.reason || state))
  return <div className="terminal-pane" hidden={!selected} role="tabpanel">
    {message && <div role="status" className="terminal-status">
      <span>{t('terminal.error.' + message, t('terminal.error.unavailable'))}</span>
      {state === 'failed' && <button onClick={retry}>{t('common.retry')}</button>}
      {local && (state === 'failed' || state === 'lost') && <button onClick={choose}>{t('terminal.other')}</button>}
    </div>}
    {!frame && !paused && <div role="status" className="terminal-status">{t('terminal.connecting')}</div>}
    {readOnly && <div role="status" className="terminal-status">
      {t('terminal.readonly')} <button onClick={() => void session.takeOver()}>{t('terminal.takeover')}</button>
    </div>}
    {frame?.truncated && <div className="terminal-status">{t('terminal.truncated')}</div>}
    {state !== 'blocked' && state !== 'removed' && (local
      ? <LocalTerminal session={session} active={active} />
      : frame && <Diagnostics session={session} active={active} name={tab.name} frame={frame} executing={executing} />)}
    {state === 'exited' && <div role="status" className="terminal-status">
      {[t('terminal.exit'), frame?.exit_time && new Date(frame.exit_time).toLocaleString(),
        frame?.exit_code != null && t('terminal.code', '', { code: frame.exit_code })].filter(Boolean).join(' · ')}
    </div>}
  </div>
}
