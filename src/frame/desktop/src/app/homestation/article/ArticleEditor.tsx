/* The long-read body editor (P1): ProseMirror on the article schema, following the AI Workspace rich text — the same
 * Markdown input rules and `/` menu, Markdown pasted as text becomes formatted text (Shift+paste keeps it as typed),
 * pasted HTML is cleaned by the schema and its pictures are copied into the article — without its Loro layer. */

import clsx from 'clsx'
import { Bold, Code, Heading2, Heading3, ImagePlus, Italic, Link2, List, ListOrdered, Minus, Quote, Strikethrough, type LucideIcon } from 'lucide-react'
import { baseKeymap, chainCommands, exitCode, setBlockType, toggleMark, wrapIn, lift } from 'prosemirror-commands'
import { keymap } from 'prosemirror-keymap'
import { Fragment, Slice, type MarkType, type Node as PMNode, type NodeType } from 'prosemirror-model'
import { liftListItem, sinkListItem, splitListItem, wrapInList } from 'prosemirror-schema-list'
import { EditorState, NodeSelection, Plugin, TextSelection, type Command } from 'prosemirror-state'
import { EditorView } from 'prosemirror-view'
import { useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore, type CSSProperties, type RefObject } from 'react'
import type { ZoneContent } from 'buckyos/content'
import { createPortal } from 'react-dom'
import { readTransferEvent } from '../../../transfer'
import { useI18n } from '../../../i18n/provider'
import { codeFenceOnEnter, inputRulesPlugin, plainOnBackspace, undoInputRule } from '../../aiworkspace/richtext/inputRules'
import { closeSlash, slashKey, slashPlugin, type SlashKey } from '../../aiworkspace/richtext/slash'
import { attachmentKindOf } from '../api/fileKind'
import { postableItems } from '../publish/transfer'
import type { ObjId } from '../protocol/feed'
import { useHomeStationStore } from '../store/context'
import { MentionMenu } from '../ui/MentionTextarea'
import { MENTION_QUERY, mentionCandidates, type MentionPick } from '../ui/mentions'
import { historyPlugin, redo, undo } from './history'
import { pictureName, type ArticleImages, type ShownPicture } from './images'
import { looksLikeMarkdown, fromMarkdown } from './markdown'
import { IMAGE_PREFIX, articleSchema as schema, safeHref } from './schema'

/** What the composer around the editor hands over: pictures dropped or pasted outside the body go to its end. */
export interface ArticleEditorApi {
  insertFiles: (files: File[]) => void
  /** Zone pictures with an object ID; returns how many items couldn't go in. */
  insertZone: (items: ZoneContent[]) => number
  /** Words dropped with them. */
  insertText: (text: string) => void
}

export interface ArticleEditorProps {
  apiRef?: RefObject<ArticleEditorApi | null>
  initial: PMNode
  images: ArticleImages
  onChange: (doc: PMNode) => void
  onMention: (person: MentionPick) => void
  /** Zone items that can't go into the body (no object ID yet, not a picture). */
  onNotice: (text: string) => void
  /** Prepares a picture of this device before it is inserted (location removed); null drops it. */
  prepareImage: (file: File) => Promise<File | null>
  placeholder: string
  disabled?: boolean
}

interface SlashCommand { id: string; label: string; keywords: string; icon: LucideIcon; run: (view: EditorView) => void }

function markActive(state: EditorState, type: MarkType): boolean {
  const { from, $from, to, empty } = state.selection
  return empty ? !!type.isInSet(state.storedMarks ?? $from.marks()) : state.doc.rangeHasMark(from, to, type)
}

function blockActive(state: EditorState, type: NodeType, attrs?: Record<string, unknown>): boolean {
  const { $from } = state.selection
  for (let depth = $from.depth; depth > 0; depth--) {
    const node = $from.node(depth)
    if (node.type === type && (!attrs || Object.entries(attrs).every(([key, value]) => node.attrs[key] === value))) return true
  }
  return false
}

const toggleBlock = (type: NodeType, attrs: Record<string, unknown>): Command => (state, dispatch, view) =>
  blockActive(state, type, attrs) ? setBlockType(schema.nodes.paragraph)(state, dispatch, view) : setBlockType(type, attrs)(state, dispatch, view)

const toggleWrap = (type: NodeType): Command => (state, dispatch, view) => {
  if (blockActive(state, type)) return type === schema.nodes.blockquote ? lift(state, dispatch, view) : liftListItem(schema.nodes.list_item)(state, dispatch, view)
  return (type === schema.nodes.blockquote ? wrapIn(type) : wrapInList(type))(state, dispatch, view)
}

/** Inserts a block (a picture, a divider) and leaves the caret in the paragraph after it, so typing goes on below. */
function insertBlock(view: EditorView, node: PMNode) {
  const tr = view.state.tr.replaceSelectionWith(node)
  if (tr.selection instanceof NodeSelection) {
    const after = tr.selection.to
    if (!tr.doc.resolve(after).nodeAfter?.isTextblock) tr.insert(after, schema.nodes.paragraph.create())
    tr.setSelection(TextSelection.create(tr.doc, after + 1))
  }
  view.dispatch(tr.scrollIntoView())
  view.focus()
}

function mapImages(fragment: Fragment, map: (node: PMNode) => PMNode): Fragment {
  const nodes: PMNode[] = []
  fragment.forEach(node => nodes.push(node.type === schema.nodes.image ? map(node) : node.copy(mapImages(node.content, map))))
  return Fragment.fromArray(nodes)
}

/** The format bar's place: under the title on a desktop, above the on-screen keyboard on a phone (visualViewport). */
function subscribeViewport(listener: () => void): () => void {
  const viewport = window.visualViewport
  viewport?.addEventListener('resize', listener)
  viewport?.addEventListener('scroll', listener)
  return () => {
    viewport?.removeEventListener('resize', listener)
    viewport?.removeEventListener('scroll', listener)
  }
}

function keyboardInset(): number {
  const viewport = window.visualViewport
  return viewport ? Math.max(0, Math.round(window.innerHeight - viewport.height - viewport.offsetTop)) : 0
}

interface CaretMenu { from: number; query: string; style: CSSProperties }
interface EditorUi { view: EditorView; state: EditorState; slash: CaretMenu | null; mention: CaretMenu | null }

function caretStyle(view: EditorView, frame: HTMLElement | null, pos: number): CSSProperties {
  if (!frame) return {}
  try {
    const at = view.coordsAtPos(pos)
    const box = frame.getBoundingClientRect()
    return { left: Math.max(0, Math.min(at.left - box.left, box.width - 240)), top: at.bottom - box.top + 6 }
  } catch {
    return {}
  }
}

function mentionAt(state: EditorState): { from: number; query: string } | null {
  const { $from, empty } = state.selection
  if (!empty || $from.parent.type.spec.code) return null
  const before = $from.parent.textBetween(Math.max(0, $from.parentOffset - 40), $from.parentOffset, undefined, '￼')
  const match = MENTION_QUERY.exec(before)
  return match ? { from: $from.pos - match[1].length - 1, query: match[1] } : null
}

function slashMatches(commands: SlashCommand[], query: string): SlashCommand[] {
  const needle = query.trim().toLowerCase()
  return commands.filter(command => !needle || `${command.label} ${command.keywords}`.toLowerCase().split(/\s+/).some(word => word.startsWith(needle)))
}

export function ArticleEditor({ apiRef, initial, images, onChange, onMention, onNotice, prepareImage, placeholder, disabled }: ArticleEditorProps) {
  const { t } = useI18n()
  const store = useHomeStationStore()
  const host = useRef<HTMLDivElement>(null)
  const frame = useRef<HTMLDivElement>(null)
  const [ui, setUi] = useState<EditorUi | null>(null)
  const [focused, setFocused] = useState(false)
  const [linkOpen, setLinkOpen] = useState<{ from: number; to: number } | null>(null)
  const [linkUrl, setLinkUrl] = useState('')
  const [menuIndex, setMenuIndex] = useState(0)
  const [mentionClosedAt, setMentionClosedAt] = useState<number | null>(null)
  const [fileInput, setFileInput] = useState<HTMLInputElement | null>(null)
  const [coarse] = useState(() => window.matchMedia('(pointer: coarse)').matches && !!window.visualViewport)
  const inset = useSyncExternalStore(subscribeViewport, keyboardInset)

  const slashCommands: SlashCommand[] = [
    { id: 'h2', label: t('homestation.compose.article.heading', 'Heading'), keywords: 'h2 heading title 标题', icon: Heading2, run: view => toggleBlock(schema.nodes.heading, { level: 2 })(view.state, view.dispatch) },
    { id: 'h3', label: t('homestation.compose.article.subheading', 'Subheading'), keywords: 'h3 subheading 小标题', icon: Heading3, run: view => toggleBlock(schema.nodes.heading, { level: 3 })(view.state, view.dispatch) },
    { id: 'bullet', label: t('homestation.compose.article.bullet', 'Bulleted list'), keywords: 'ul list bullet 列表', icon: List, run: view => wrapInList(schema.nodes.bullet_list)(view.state, view.dispatch) },
    { id: 'ordered', label: t('homestation.compose.article.ordered', 'Numbered list'), keywords: 'ol list number 编号', icon: ListOrdered, run: view => wrapInList(schema.nodes.ordered_list)(view.state, view.dispatch) },
    { id: 'quote', label: t('homestation.compose.article.quote', 'Quote'), keywords: 'quote blockquote 引用', icon: Quote, run: view => wrapIn(schema.nodes.blockquote)(view.state, view.dispatch) },
    { id: 'code', label: t('homestation.compose.article.codeBlock', 'Code block'), keywords: 'code pre 代码', icon: Code, run: view => setBlockType(schema.nodes.code_block)(view.state, view.dispatch) },
    { id: 'divider', label: t('homestation.compose.article.divider', 'Divider'), keywords: 'hr divider line 分割线', icon: Minus, run: view => insertBlock(view, schema.nodes.horizontal_rule.create()) },
    { id: 'image', label: t('homestation.compose.article.image', 'Picture'), keywords: 'image picture photo 图片', icon: ImagePlus, run: () => fileInput?.click() },
  ]
  const latest = useRef({ onChange, onMention, onNotice, prepareImage, disabled, slashCommands, menuIndex, t })
  useLayoutEffect(() => {
    latest.current = { onChange, onMention, onNotice, prepareImage, disabled, slashCommands, menuIndex, t }
  })

  const insertFiles = async (view: EditorView, files: File[], at?: number) => {
    const { t: translate } = latest.current
    const pictures = files.filter(file => attachmentKindOf(file.type) === 'image')
    if (pictures.length < files.length) latest.current.onNotice(translate('homestation.compose.article.onlyPictures', 'Only pictures go into a long read. Attach other files to a short post.'))
    let target = at
    for (const file of pictures) {
      const prepared = await latest.current.prepareImage(file)
      if (!prepared || view.isDestroyed) continue
      const src = images.addFile(prepared)
      if (target !== undefined) view.dispatch(view.state.tr.setSelection(TextSelection.near(view.state.doc.resolve(Math.min(target, view.state.doc.content.size)))))
      insertBlock(view, schema.nodes.image.create({ src, alt: '' }))
      target = undefined
    }
  }
  const insertFilesRef = useRef(insertFiles)
  useLayoutEffect(() => {
    insertFilesRef.current = insertFiles
  })

  const insertZone = (view: EditorView, items: ZoneContent[]): ZoneContent[] => {
    const skipped: ZoneContent[] = []
    for (const item of items) {
      if (item.kind === 'file' && item.objId && attachmentKindOf(item.hints.mime) === 'image') insertBlock(view, schema.nodes.image.create({ src: images.addExisting(pictureName(item.hints.name ?? 'image', item.hints.mime ?? ''), item.objId as ObjId), alt: '' }))
      else skipped.push(item)
    }
    return skipped
  }

  useEffect(() => {
    const element = host.current
    if (!element) return
    const publishUi = (current: EditorView) => {
      const slash = slashKey.getState(current.state)
      const mention = mentionAt(current.state)
      setUi({
        view: current,
        state: current.state,
        slash: slash ? { ...slash, style: caretStyle(current, frame.current, slash.from) } : null,
        mention: mention ? { ...mention, style: caretStyle(current, frame.current, mention.from) } : null,
      })
    }
    const onSlashKey = (key: SlashKey): boolean => {
      const state = slashKey.getState(view.state)
      const items = state ? slashMatches(latest.current.slashCommands, state.query) : []
      if (!state || !items.length) return false
      if (key === 'up' || key === 'down') {
        setMenuIndex(index => (index + (key === 'down' ? 1 : items.length - 1)) % items.length)
        return true
      }
      const command = items[Math.min(latest.current.menuIndex, items.length - 1)]
      view.dispatch(closeSlash(view.state).delete(state.from, view.state.selection.head))
      command.run(view)
      return true
    }
    const view: EditorView = new EditorView(element, {
      state: EditorState.create({
        schema,
        doc: initial,
        plugins: [
          historyPlugin(),
          slashPlugin(onSlashKey),
          inputRulesPlugin(schema),
          keymap({
            'Mod-z': undo,
            'Shift-Mod-z': redo,
            'Mod-y': redo,
            'Mod-b': toggleMark(schema.marks.strong),
            'Mod-i': toggleMark(schema.marks.em),
            'Mod-e': toggleMark(schema.marks.code),
            'Mod-Shift-s': toggleMark(schema.marks.strike),
            'Shift-Enter': chainCommands(exitCode, (state, dispatch) => {
              if (dispatch) dispatch(state.tr.replaceSelectionWith(schema.nodes.hard_break.create()).scrollIntoView())
              return true
            }),
            Enter: chainCommands(codeFenceOnEnter(schema), splitListItem(schema.nodes.list_item)),
            Backspace: chainCommands(undoInputRule, plainOnBackspace(schema, liftListItem(schema.nodes.list_item))),
            Tab: sinkListItem(schema.nodes.list_item),
            'Shift-Tab': liftListItem(schema.nodes.list_item),
          }),
          keymap(baseKeymap),
          new Plugin({ view: current => {
            queueMicrotask(() => { if (!current.isDestroyed) publishUi(current) })
            return { update: publishUi }
          } }),
        ],
      }),
      editable: () => !latest.current.disabled,
      attributes: { class: 'hs-prose hs-article-input', 'data-testid': 'hs-article-editor', 'aria-label': placeholder, role: 'textbox', 'aria-multiline': 'true' },
      dispatchTransaction(tr) {
        const next = view.state.apply(tr)
        view.updateState(next)
        if (tr.docChanged) latest.current.onChange(next.doc)
      },
      nodeViews: {
        image: initialNode => {
          let node = initialNode
          const dom = document.createElement('figure')
          dom.className = 'hs-article-figure'
          dom.dataset.testid = 'hs-article-image'
          const img = document.createElement('img')
          img.draggable = false
          const note = document.createElement('figcaption')
          dom.append(img, note)
          const render = () => {
            const { t: translate } = latest.current
            const entry = images.resolve(String(node.attrs.src))
            const shown: ShownPicture = entry ? images.shown(entry) : {}
            if (shown.url) {
              if (img.getAttribute('src') !== shown.url) img.setAttribute('src', shown.url)
            } else img.removeAttribute('src')
            img.alt = shown.failed ? translate('preview.error.unsupported') : String(node.attrs.alt ?? '')
            img.dataset.thumb = !entry ? 'none' : shown.failed ? 'error' : shown.via ?? 'loading'
            dom.dataset.status = entry?.status ?? 'failed'
            dom.dataset.name = String(node.attrs.src).slice(IMAGE_PREFIX.length)
            note.textContent = entry?.status === 'uploading'
              ? translate('homestation.compose.article.imageUploading', 'Uploading picture…')
              : entry?.status === 'uploaded' ? '' : translate('homestation.compose.article.imageFailed', 'This picture couldn’t be copied into the article. Remove it or insert it again.')
          }
          render()
          const off = images.subscribe(render)
          return {
            dom,
            update: next => {
              if (next.type !== node.type) return false
              node = next
              render()
              return true
            },
            destroy: off,
            ignoreMutation: () => true,
          }
        },
      },
      clipboardTextParser: (text, $context, plain) => {
        if (plain || $context.parent.type.spec.code || !looksLikeMarkdown(text)) return undefined as unknown as Slice
        try {
          return Slice.maxOpen(fromMarkdown(text).content)
        } catch {
          return undefined as unknown as Slice
        }
      },
      transformPasted: slice => new Slice(mapImages(slice.content, node => {
        const src = String(node.attrs.src)
        if (src.startsWith(IMAGE_PREFIX) && images.resolve(src)) return node
        return schema.nodes.image.create({ src: images.addRemote(src, String(node.attrs.alt ?? '')), alt: node.attrs.alt })
      }), slice.openStart, slice.openEnd),
      handlePaste: (current, event) => {
        const { t: translate } = latest.current
        const reader = readTransferEvent(event.clipboardData)
        const refs = reader.contentRefs()
        if (refs) {
          const skipped = insertZone(current, postableItems(refs.items))
          if (skipped.length) latest.current.onNotice(skipped.some(item => !item.objId)
            ? translate('homestation.compose.zoneNotYet', 'This Zone file can’t be attached directly yet.')
            : translate('homestation.compose.article.onlyPictures', 'Only pictures go into a long read. Attach other files to a short post.'))
          if (refs.text) current.pasteText(refs.text)
          return true
        }
        if (reader.files.length && !reader.text && !reader.html) {
          void insertFilesRef.current(current, reader.files)
          return true
        }
        return false
      },
      handleDrop: (current, event, _slice, moved) => {
        if (moved) return false
        const files = Array.from(event.dataTransfer?.files ?? [])
        if (!files.length) return false
        event.preventDefault()
        event.stopPropagation()
        void insertFilesRef.current(current, files, current.posAtCoords({ left: event.clientX, top: event.clientY })?.pos)
        return true
      },
      handleDOMEvents: {
        focus: () => {
          setFocused(true)
          return false
        },
        blur: () => {
          window.setTimeout(() => { if (!view.isDestroyed && !view.hasFocus()) setFocused(false) }, 150)
          return false
        },
        beforeinput: (current, event) => {
          if (event.inputType === 'historyUndo') { event.preventDefault(); return undo(current.state, current.dispatch) }
          if (event.inputType === 'historyRedo') { event.preventDefault(); return redo(current.state, current.dispatch) }
          return false
        },
      },
    })
    if (apiRef) apiRef.current = {
      insertFiles: files => void insertFilesRef.current(view, files, view.state.doc.content.size),
      insertZone: items => insertZone(view, items).length,
      insertText: text => { view.pasteText(text) },
    }
    return () => {
      if (apiRef) apiRef.current = null
      view.destroy()
    }
    // The document belongs to the editor once it is mounted; a new one remounts it (`key`).
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  const view = ui?.view
  const state = ui?.state
  const run = (command: Command) => {
    if (!view) return
    command(view.state, view.dispatch, view)
    view.focus()
  }
  const slash = ui?.slash ?? null
  const slashItems = slash ? slashMatches(slashCommands, slash.query) : []
  const mention = focused && !slash && ui?.mention && ui.mention.from !== mentionClosedAt ? ui.mention : null
  const mentionPeople = mention ? mentionCandidates(store.peekPeople(), mention.query) : []
  const activeIndex = (length: number) => Math.min(menuIndex, Math.max(0, length - 1))

  const pickMention = (person: MentionPick) => {
    if (!view || !mention) return
    view.dispatch(view.state.tr.insertText(`@${person.name} `, mention.from, view.state.selection.head))
    onMention(person)
    view.focus()
  }

  const onFrameKeyDown = (event: React.KeyboardEvent) => {
    if (!mention || !mentionPeople.length || event.nativeEvent.isComposing) return
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      setMenuIndex(index => (index + (event.key === 'ArrowDown' ? 1 : mentionPeople.length - 1)) % mentionPeople.length)
    } else if (event.key === 'Enter' || event.key === 'Tab') {
      pickMention(mentionPeople[activeIndex(mentionPeople.length)])
    } else if (event.key === 'Escape') {
      setMentionClosedAt(mention.from)
    } else return
    event.preventDefault()
    event.stopPropagation()
  }

  const tools: { id: string; label: string; icon: LucideIcon; active?: boolean; run: () => void }[] = state ? [
    { id: 'bold', label: t('homestation.compose.article.bold', 'Bold'), icon: Bold, active: markActive(state, schema.marks.strong), run: () => run(toggleMark(schema.marks.strong)) },
    { id: 'italic', label: t('homestation.compose.article.italic', 'Italic'), icon: Italic, active: markActive(state, schema.marks.em), run: () => run(toggleMark(schema.marks.em)) },
    { id: 'strike', label: t('homestation.compose.article.strike', 'Strikethrough'), icon: Strikethrough, active: markActive(state, schema.marks.strike), run: () => run(toggleMark(schema.marks.strike)) },
    { id: 'link', label: t('homestation.compose.article.link', 'Link'), icon: Link2, active: markActive(state, schema.marks.link), run: () => {
      if (markActive(state, schema.marks.link)) return run(toggleMark(schema.marks.link))
      setLinkUrl('')
      setLinkOpen({ from: state.selection.from, to: state.selection.to })
    } },
    { id: 'heading', label: t('homestation.compose.article.heading', 'Heading'), icon: Heading2, active: blockActive(state, schema.nodes.heading, { level: 2 }), run: () => run(toggleBlock(schema.nodes.heading, { level: 2 })) },
    { id: 'quote', label: t('homestation.compose.article.quote', 'Quote'), icon: Quote, active: blockActive(state, schema.nodes.blockquote), run: () => run(toggleWrap(schema.nodes.blockquote)) },
    { id: 'bullet', label: t('homestation.compose.article.bullet', 'Bulleted list'), icon: List, active: blockActive(state, schema.nodes.bullet_list), run: () => run(toggleWrap(schema.nodes.bullet_list)) },
    { id: 'ordered', label: t('homestation.compose.article.ordered', 'Numbered list'), icon: ListOrdered, active: blockActive(state, schema.nodes.ordered_list), run: () => run(toggleWrap(schema.nodes.ordered_list)) },
    { id: 'code', label: t('homestation.compose.article.code', 'Code'), icon: Code, active: markActive(state, schema.marks.code), run: () => run(toggleMark(schema.marks.code)) },
    { id: 'image', label: t('homestation.compose.article.image', 'Picture'), icon: ImagePlus, run: () => fileInput?.click() },
  ] : []

  const applyLink = () => {
    const typed = linkUrl.trim()
    const href = /^[a-z][a-z0-9+.-]*:/i.test(typed) ? typed : `https://${typed}`
    if (!view || !linkOpen || !typed || !safeHref(href)) return
    const mark = schema.marks.link.create({ href })
    const tr = view.state.tr
    if (linkOpen.from === linkOpen.to) tr.insert(linkOpen.from, schema.text(typed, [mark]))
    else tr.addMark(linkOpen.from, linkOpen.to, mark)
    view.dispatch(tr)
    setLinkOpen(null)
    view.focus()
  }

  const docked = coarse && focused
  const empty = !state || (state.doc.childCount === 1 && !!state.doc.firstChild?.isTextblock && state.doc.firstChild.content.size === 0)
  const toolbar = (
    <div className={clsx('hs-article-toolbar', docked && 'is-docked')} style={docked ? { bottom: inset } : undefined} role="toolbar" aria-label={t('homestation.compose.article.format', 'Formatting')} data-testid="hs-article-toolbar" onMouseDown={event => event.preventDefault()}>
      {tools.map(tool => {
        const Icon = tool.icon
        return (
          <button key={tool.id} type="button" className="hs-icon-btn" aria-label={tool.label} title={tool.label} aria-pressed={tool.active ?? undefined} disabled={disabled} onClick={tool.run} data-testid={`hs-article-tool-${tool.id}`}>
            <Icon size={18} />
          </button>
        )
      })}
    </div>
  )

  return (
    <div className="hs-article-editor" ref={frame} onKeyDownCapture={onFrameKeyDown}>
      {docked ? createPortal(<div className="hs-root">{toolbar}</div>, document.body) : toolbar}
      {linkOpen ? (
        <div className="mt-2 flex items-center gap-2">
          <input className="hs-input" autoFocus value={linkUrl} placeholder="https://" aria-label={t('homestation.compose.article.linkUrl', 'Link address')} onChange={event => setLinkUrl(event.target.value)} onKeyDown={event => { if (event.key === 'Enter') { event.preventDefault(); applyLink() } else if (event.key === 'Escape') setLinkOpen(null) }} data-testid="hs-article-link-url" />
          <button type="button" className="hs-btn is-small" onClick={applyLink}>{t('homestation.compose.article.addLink', 'Add link')}</button>
        </div>
      ) : null}
      <div ref={host} className={clsx('hs-article-host', docked && 'has-docked-toolbar')} data-placeholder={placeholder} data-empty={empty ? 'true' : 'false'} />
      {slash && slashItems.length ? (
        <ul className="hs-caret-menu" role="listbox" aria-label={t('homestation.compose.article.insert', 'Insert')} style={slash.style} data-testid="hs-article-slash-menu">
          {slashItems.map((command, index) => {
            const Icon = command.icon
            const selected = index === activeIndex(slashItems.length)
            return (
              <li key={command.id} role="option" aria-selected={selected}>
                <button type="button" className={clsx('hs-caret-menu-item', selected && 'is-active')} onMouseDown={event => event.preventDefault()} onMouseEnter={() => setMenuIndex(index)} onClick={() => {
                  if (!view) return
                  const current = slashKey.getState(view.state)
                  if (current) view.dispatch(closeSlash(view.state).delete(current.from, view.state.selection.head))
                  command.run(view)
                  view.focus()
                }} data-testid={`hs-article-slash-${command.id}`}>
                  <Icon size={16} />
                  <span>{command.label}</span>
                </button>
              </li>
            )
          })}
        </ul>
      ) : null}
      {mention && mentionPeople.length ? <MentionMenu people={mentionPeople} active={activeIndex(mentionPeople.length)} onHover={setMenuIndex} onPick={pickMention} style={mention.style} /> : null}
      <input ref={setFileInput} type="file" accept="image/*,.heic,.heif" multiple className="hidden" data-testid="hs-article-image-file" onChange={event => {
        const files = Array.from(event.target.files ?? [])
        event.target.value = ''
        if (view && files.length) void insertFiles(view, files)
      }} />
    </div>
  )
}
