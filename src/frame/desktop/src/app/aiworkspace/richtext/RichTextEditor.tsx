/* ProseMirror editor bound to the working Loro document of a RichTextCollab. */

import { useCallback, useContext, useEffect, useMemo, useRef, useState, useSyncExternalStore, type MouseEvent as ReactMouseEvent, type PointerEvent as ReactPointerEvent, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { ArrowDown, ArrowUp, Baseline, BetweenHorizontalEnd, BetweenHorizontalStart, Bold, Captions, Code, CodeXml, FileCode, Heading, Heading1, Heading2, Heading3, Highlighter, Image as ImageIcon, ImagePlus, Italic, Link2, List, ListOrdered, ListTree, Maximize2, MessageSquarePlus, Minus, Pilcrow, Replace, Scaling, Sparkles, Strikethrough, Table, TextQuote, Trash2, Type, Underline } from 'lucide-react'
import type { LoroNodeMapping } from 'loro-prosemirror'
import { baseKeymap, chainCommands, deleteSelection, exitCode, toggleMark } from 'prosemirror-commands'
import { keymap } from 'prosemirror-keymap'
import { DOMSerializer, Fragment, Node as PMNode, Slice, type Mark, type MarkType, type ResolvedPos, type Schema } from 'prosemirror-model'
import { liftListItem, sinkListItem, splitListItem } from 'prosemirror-schema-list'
import { EditorState, NodeSelection, Plugin, Selection, TextSelection, type Command } from 'prosemirror-state'
import { EditorView } from 'prosemirror-view'
import { readClipboardCommand } from '../../../transfer'
import { describeError } from '../api/session'
import { testHooks } from '../api/testHooks'
import type { AstNode, EntityEnvelope, Reference, RichTextContent } from '../api/types'
import { printPackage } from '../print/renderer/assets'
import { useLoad, useStore, useVersion, useWorkspaceUi, type AnnotationMark } from '../state/hooks'
import { Emitter } from '../state/emitter'
import type { WorkspaceStore } from '../state/store'
import { aiwsT } from '../i18n'
import type { CapturedAnchor } from '../anchors/registry'
import { annotationsPlugin, captureAnchor, domSelection, makeHost, richTextAnchors, selectionOf, setAnnotations, type Placement } from '../anchors/richtext'
import { AnnotationGutter } from '../ui/annotations'
import { openLink } from '../ui/blocks/affordances'
import { consumeIntent, EditorMenuContext, requestIntent, useEditorToolbar, useIntent, type Intent } from '../ui/blocks/editorToolbar'
import { useFlowBlock } from '../ui/blocks/flowContext'
import type { ToolbarItem } from '../ui/blocks/registry'
import { registryEntries } from '../ui/canvas/catalog'
import { asMenuItem, ContextMenu } from '../ui/canvas/tools'
import { useFilePicker } from '../ui/shell/filePicker'
import type { MenuItem } from '../ui/shell/popover'
import { textDocument } from '../ui/canvas/transfer'
import { useAiwsText } from '../useAiwsText'
import { blockIdPlugin } from './blockId'
import { RichTextCollab } from './collab'
import { arrowBeside, asStep, blockKind, clearFormat, fromSlash, insertDivider, insertEmbed, insertLink, limitsPlugin, linkAt, listKind, moveSelected, setAttrs, setBlock, setLink, setMark, stayInList, toggleList, toQuote, webAddress, writeBeside, type LimitName } from './commands'
import { DraftsBar } from './DraftsBar'
import { CaretPanel, FormatBubble, MarkdownSourceEditor, SlashMenu, type SlashItem } from './EditorMenus'
import { knownAddress, linkIds, localizeHtml, localizeSlice, objectTitle, richTextSerializer } from './html'
import { addPictures, dragsPicture, dropPictures, gapAt, isWaiting, markPictures, pastePictures, placeAssets } from './incoming'
import { codeFenceOnEnter, inputRulesPlugin, plainOnBackspace, undoInputRule, webAddresses } from './inputRules'
import { markdownCodec, type MdCodec } from './markdownSource'
import { PicturePicker, PictureWords } from './PicturePicker'
import { Picture, PictureWaiting, type PictureAttrs } from './PictureView'
import { dropWaiting, newPictureReason, pictureKey, pictureTypes, picturesPlugin } from './pictures'
import { placeholderPlugin } from './placeholder'
import { heldSelectionPlugin, holdSelection } from './selection'
import { closeSlash, slashKey, slashPlugin, type SlashKey, type SlashState } from './slash'
import { docOf, syncPlugin } from './sync'

export interface RichTextEditorProps {
  entityId: string
  /** False while the entity may not be edited (no capability, write lock not held…). */
  editable: boolean
  entities: EntityEnvelope[]
  renderEmbed: (reference: Reference) => ReactNode
  onOpenEntity: (entityId: string) => void
  /** Annotations of this rich text, shown where they resolve. */
  annotations?: AnnotationMark[]
  activeAnnotation?: string | null
  onActivateAnnotation?: (entityId: string | null) => void
  /** Start an annotation on the selection (absent without the `comment` capability). */
  onAnnotate?: (anchor: CapturedAnchor) => void
  /** Called with the collab once it is open (the host uses it to resume after a lock was re-acquired). */
  onCollab?: (collab: RichTextCollab | null) => void
  /** A canvas Block's id: where the canvas sends "type this" / "put the caret here" when it opens the editor. */
  placeholder?: string
  intentKey?: string
  /** Esc in the text: back to the object it is the text of. */
  onExit?: () => void
  /** The editor's view, each time there is a new one. */
  onReady?: (view: EditorView) => void
}

export function RichTextEditor(props: RichTextEditorProps) {
  const store = useStore()
  const { t } = useAiwsText()
  const { entityId, onCollab } = props
  const [opened, setOpened] = useState<{ collab: RichTextCollab | null; error: string | null }>({ collab: null, error: null })
  useEffect(() => {
    let live = true
    let mine: RichTextCollab | null = null
    RichTextCollab.acquire(store, entityId).then(
      (collab) => {
        if (!live) { collab.release(); return }
        mine = collab
        setOpened({ collab, error: null })
        onCollab?.(collab)
      },
      (error: unknown) => { if (live) setOpened({ collab: null, error: describeError(error) }) },
    )
    return () => {
      live = false
      onCollab?.(null)
      mine?.release()
    }
  }, [store, entityId, onCollab])
  if (opened.error) return <div className="aiws-error" role="alert">{t('aiworkspace.richtext.openFailed', { detail: opened.error })}</div>
  // the text is shown as it is while the collaborative document opens: no flash of a loading line
  if (!opened.collab) {
    // pressed before its editor is there: the caret goes there once it is
    const press = (event: ReactPointerEvent<HTMLElement>) => {
      const body = event.currentTarget.closest('.aiws-block-body')
      if (event.button === 0 && props.intentKey) requestIntent(store, props.intentKey, { left: event.clientX, top: event.clientY, scrollLeft: body?.scrollLeft ?? 0, scrollTop: body?.scrollTop ?? 0 })
    }
    return <div className="aiws-richtext-loading" data-testid="aiws-richtext-loading" onPointerUp={press}><StaticRichText entityId={entityId} renderEmbed={props.renderEmbed} /></div>
  }
  return <CollabSurface {...props} collab={opened.collab} />
}

type SurfaceProps = RichTextEditorProps & { collab: RichTextCollab }

function CollabSurface(props: SurfaceProps) {
  const { collab } = props
  useSyncExternalStore(collab.subscribe, collab.snapshot)
  // A refused update replaces the working doc: the view is rebuilt on the new one.
  return <EditorSurface key={collab.generation} {...props} />
}

type Embeds = ReadonlyMap<HTMLElement, Reference>
/** The pictures of an editor, by the element each one is drawn in. */
type Pictures = ReadonlyMap<HTMLElement, { attrs: PictureAttrs; selected: boolean; setWidth: (width: number) => void }>

function markActive(state: EditorState, type: MarkType): boolean {
  const { from, to, empty, $from } = state.selection
  if (empty) return Boolean(type.isInSet(state.storedMarks ?? $from.marks()))
  return state.doc.rangeHasMark(from, to, type)
}

const pictureSelected = (state: EditorState): PMNode | null => (state.selection instanceof NodeSelection && state.selection.node.type.name === 'image' ? state.selection.node : null)

/** The colour of a colour mark at the caret, or on the first words of the selection. */
function markColor(state: EditorState, type: MarkType): string {
  const { from, to, empty, $from } = state.selection
  const first: { marks: readonly Mark[] | null } = { marks: empty ? state.storedMarks ?? $from.marks() : null }
  if (!first.marks) state.doc.nodesBetween(from, to, (node) => { if (!first.marks && node.isText) first.marks = node.marks; return !first.marks })
  return String(type.isInSet(first.marks ?? [])?.attrs.color ?? '')
}

/** What applies at the caret or in the selection: what the format tools show. */
function formatAt(state: EditorState) {
  const marks = state.schema.marks
  const picture = pictureSelected(state)
  return {
    strong: markActive(state, marks.strong), em: markActive(state, marks.em), underline: markActive(state, marks.underline), strike: markActive(state, marks.strike), code: markActive(state, marks.code),
    color: markColor(state, marks.text_color), highlight: markColor(state, marks.highlight),
    block: blockKind(state), list: listKind(state), link: linkAt(state)?.href ?? '', picture: picture ? JSON.stringify(picture.attrs) : '',
  }
}
type FormatAt = ReturnType<typeof formatAt>
const NO_FORMAT: FormatAt = { strong: false, em: false, underline: false, strike: false, code: false, color: '', highlight: '', block: 'p', list: '', link: '', picture: '' }

/** Text pasted without HTML that reads as Markdown (headings, lists, quotes, fences, tables, emphasis, links). */
function looksLikeMarkdown(text: string): boolean {
  return /^\s{0,3}(#{1,6}\s|[-*+]\s|\d+[.)]\s|>\s?|```|~~~|\|.*\|\s*$)/m.test(text) || /\*\*[^*\n]+\*\*|`[^`\n]+`|\[[^\]\n]+\]\([^)\s]+\)/.test(text)
}

/** Markdown pasted as plain text becomes formatted text, web addresses links; null: the text goes in as it is. */
function formattedText(schema: Schema, codec: MdCodec, text: string, $context: ResolvedPos): Slice | null {
  const markdown = looksLikeMarkdown(text)
  if ($context.parent.type.spec.code || (!markdown && webAddresses(text).length === 0)) return null
  try {
    const parsed = markdown ? codec.parse(text.replace(/\r\n?/g, '\n')) : ((textDocument(text)?.content ?? []) as object[])
    const nodes = parsed.map((json) => PMNode.fromJSON(schema, json))
    return nodes.length === 0 ? null : Slice.maxOpen(Fragment.fromArray(nodes))
  } catch {
    return null
  }
}

interface ViewExtras {
  /** Keys of the open `/` menu. */
  slashKeys: (key: SlashKey) => boolean
  toggleSource: () => void
  codec: () => MdCodec
  /** Focus moved in or out (the format bubble follows it). */
  onFocusChange: () => void
  /** Esc in the text: true when the page took it (it selects the Block). */
  onEscape: () => boolean
  /** Ctrl+K: the panel for a link. */
  onLink: () => boolean
  /** Ctrl+Alt+M: annotate the selection, or the block around the caret. */
  onAnnotate: () => boolean
  /** A right click (its event), or the menu key and Shift+F10 (null): the text's own menu. False: the browser's. */
  onMenu: (event: MouseEvent | null) => boolean
  /** The element a picture being uploaded is shown in. */
  holder: (uploadId: string) => HTMLElement
  /** A change was not made because the document would pass one of its limits. */
  onRefused: (limit: LimitName) => void
  placeholder?: string
  page: boolean
}

/** Take the browser's selection over now: it tells of a click or a moved caret by an event that comes after the next key
 * when keys follow quickly, and a command would act on the place the caret left. */
function takeSelection(view: EditorView) {
  const { doc, selection, tr } = view.state
  const at = view.editable && !view.composing && !(selection instanceof NodeSelection) ? domSelection(view) : null
  if (!at || (at.anchor === selection.anchor && at.head === selection.head)) return
  // everything selected spans the same text as a range over it does: only a caret says that it was left
  if (!(selection instanceof TextSelection) && at.anchor !== at.head) return
  const [$anchor, $head] = [doc.resolve(at.anchor), doc.resolve(at.head)]
  if ($anchor.parent.isTextblock && $head.parent.isTextblock) view.dispatch(tr.setSelection(TextSelection.between($anchor, $head)))
}

function buildView(
  host: HTMLElement, store: WorkspaceStore, collab: RichTextCollab, isEditable: () => boolean,
  setEmbeds: (update: (previous: Embeds) => Embeds) => void, setPictures: (update: (previous: Pictures) => Pictures) => void, onOpenEntity: (entityId: string) => void,
  annotations: { onPlaced: (placements: Placement[]) => void; onClick: (annotationId: string) => void },
  onUpdate: (view: EditorView) => void, extras: ViewExtras,
): { view: EditorView; dispose: () => void } {
  const schema = store.pmSchema
  const working = collab.working
  const opensLink = (view: EditorView, event: MouseEvent) => !view.editable || event.ctrlKey || event.metaKey || (extras.page && !event.shiftKey && !event.altKey)
  const mapping: LoroNodeMapping = new Map()
  const doc = docOf(schema, working, mapping)

  const coordinatorUndo: Command = () => { void store.undo.undo(); return true }
  const coordinatorRedo: Command = () => { void store.undo.redo(); return true }
  const { list_item: listItem, hard_break: hardBreak } = schema.nodes
  const hardBreakCommand: Command = chainCommands(exitCode, (state, dispatch) => {
    if (dispatch) dispatch(state.tr.replaceSelectionWith(hardBreak.create()).scrollIntoView())
    return true
  })
  const toggleSource: Command = () => { extras.toggleSource(); return true }
  const toggle = (name: string) => asStep(toggleMark(schema.marks[name]))
  const here = (id: string) => isWaiting(id) || collab.pictures.local(id) !== undefined
  const dropAt = (view: EditorView, drop: number | null) => { if (pictureKey.getState(view.state)?.drop !== drop) view.dispatch(view.state.tr.setMeta(pictureKey, { drop })) }
  const toHeading = (level: number) => asStep(setBlock(schema.nodes.heading, { level }))

  const view = new EditorView(host, {
    state: EditorState.create({
      schema,
      doc,
      plugins: [
        syncPlugin(collab, mapping),
        limitsPlugin(store.schemaDef.limits, extras.onRefused),
        blockIdPlugin(),
        picturesPlugin(collab.pictures, extras.holder),
        heldSelectionPlugin(),
        slashPlugin((key) => extras.slashKeys(key)),
        inputRulesPlugin(schema),
        placeholderPlugin(extras.placeholder),
        annotationsPlugin({ entityId: collab.entityId, loro: () => working, ...annotations }),
        // the format tools show what applies at the caret: they follow every state change
        new Plugin({ view: () => ({ update: (now) => onUpdate(now) }) }),
        keymap({
          // The editor has no undo history of its own: these keys go to the UndoCoordinator (design §2.7).
          'Mod-z': coordinatorUndo,
          'Shift-Mod-z': coordinatorRedo,
          'Mod-y': coordinatorRedo,
          'Mod-b': toggle('strong'),
          'Mod-i': toggle('em'),
          'Mod-u': toggle('underline'),
          'Mod-`': toggle('code'),
          'Mod-e': toggle('code'),
          'Mod-Shift-s': toggle('strike'),
          'Mod-Shift-x': toggle('strike'),
          'Mod-k': () => extras.onLink(),
          'Mod-Alt-0': asStep(setBlock(schema.nodes.paragraph)),
          'Mod-Alt-1': toHeading(1),
          'Mod-Alt-2': toHeading(2),
          'Mod-Alt-3': toHeading(3),
          'Mod-Shift-7': asStep(toggleList(schema.nodes.ordered_list)),
          'Mod-Shift-8': asStep(toggleList(schema.nodes.bullet_list)),
          'Mod-/': toggleSource,
          Escape: () => extras.onEscape(),
          'Mod-Alt-m': () => extras.onAnnotate(),
          ContextMenu: () => extras.onMenu(null),
          'Shift-F10': () => extras.onMenu(null),
          'Shift-Enter': hardBreakCommand,
          Enter: chainCommands(writeBeside(1), codeFenceOnEnter(schema), splitListItem(listItem)),
          ArrowUp: arrowBeside(-1), ArrowLeft: arrowBeside(-1), ArrowDown: arrowBeside(1), ArrowRight: arrowBeside(1),
          'Alt-ArrowUp': asStep(moveSelected(-1)), 'Alt-ArrowDown': asStep(moveSelected(1)),
          Backspace: chainCommands(undoInputRule, dropWaiting(collab.pictures), plainOnBackspace(schema, liftListItem(listItem))),
          Tab: chainCommands(asStep(sinkListItem(listItem)), stayInList),
          'Shift-Tab': chainCommands(asStep(liftListItem(listItem)), stayInList),
        }),
        // Esc leaves the text (the page selects the Block, Notion's way) instead of selecting the parent node
        keymap(Object.fromEntries(Object.entries(baseKeymap).filter(([key]) => key !== 'Escape'))),
      ],
    }),
    editable: isEditable,
    // a text the caller may not change still takes the focus on a click: a selection in it can be commented on (the
    // format bubble follows the focus)
    attributes: () => ({ class: 'aiws-prose', spellcheck: 'false', 'data-testid': `aiws-richtext-${collab.entityId}`, ...(isEditable() ? {} : { tabindex: '-1' }) }),
    nodeViews: {
      object_embed: (node) => {
        const dom = document.createElement('div')
        dom.className = 'aiws-embed'
        dom.contentEditable = 'false'
        if (node.attrs.block_id) dom.setAttribute('data-block-id', String(node.attrs.block_id))
        const put = (reference: Reference) => setEmbeds((previous) => new Map(previous).set(dom, reference))
        put(node.attrs.ref as Reference)
        return {
          dom,
          update: (next) => {
            if (next.type !== node.type) return false
            if (next.attrs.block_id) dom.setAttribute('data-block-id', String(next.attrs.block_id))
            put(next.attrs.ref as Reference)
            return true
          },
          destroy: () => setEmbeds((previous) => { const next = new Map(previous); next.delete(dom); return next }),
          stopEvent: () => true,
          ignoreMutation: () => true,
        }
      },
      image: (node, view, getPos) => {
        const dom = document.createElement('figure')
        dom.className = 'aiws-picture'
        let selected = false
        const setWidth = (width: number) => { const pos = getPos(); if (pos !== undefined) asStep(setAttrs({ width }, pos))(view.state, view.dispatch) }
        const show = (next: PMNode) => {
          if (next.attrs.block_id) dom.setAttribute('data-block-id', String(next.attrs.block_id))
          setPictures((previous) => new Map(previous).set(dom, { attrs: next.attrs as unknown as PictureAttrs, selected, setWidth }))
        }
        let shown = node
        const select = (on: boolean) => { selected = on; dom.classList.toggle('ProseMirror-selectednode', on); show(shown) }
        show(node)
        return {
          dom,
          update: (next) => {
            if (next.type !== node.type) return false
            shown = next
            show(next)
            return true
          },
          selectNode: () => select(true),
          deselectNode: () => select(false),
          destroy: () => setPictures((previous) => { const next = new Map(previous); next.delete(dom); return next }),
          stopEvent: (event) => event.target instanceof Element && event.target.closest('button, .aiws-picture-handle') !== null,
          ignoreMutation: () => true,
        }
      },
    },
    handleClickOn: (view, _pos, node, _nodePos, event) => {
      // editing on a canvas, a plain click places the caret and Ctrl/Cmd+click opens a link; on a page (always editing) and read-only, a plain click opens it
      if (node.type.name !== 'object_link' || !opensLink(view, event)) return false
      onOpenEntity(String((node.attrs.ref as Reference).entity_id))
      return true
    },
    handleClick: (view, _pos, event) => {
      const link = event.target instanceof Element ? event.target.closest('a[href]') : null
      if (!link || !view.dom.contains(link) || !view.editable || !opensLink(view, event)) return false
      openLink({ openEntity: onOpenEntity }, link.getAttribute('href') ?? '')
      return true
    },
    clipboardSerializer: richTextSerializer(store),
    transformPastedHTML: (html) => localizeHtml(store, markPictures(html), here),
    transformPasted: (slice) => localizeSlice(store, slice, here),
    handlePaste: (view, event, slice) => pastePictures(view, collab, event, slice),
    handleDrop: (view, event, slice) => { dropAt(view, null); return dropPictures(view, collab, event, slice) },
    // typing with a picture or another object selected goes below it instead of in its place
    handleTextInput: (view, _from, _to, text) => writeBeside(1, text)(view.state, view.dispatch),
    // Markdown pasted as plain text becomes formatted text, web addresses links (Shift+paste keeps it as typed)
    clipboardTextParser: (text, $context, plain) => (plain ? null : formattedText(schema, extras.codec(), text, $context)) ?? (undefined as unknown as Slice),
    // before the key's own commands, after changes the browser made itself were read
    handleKeyDown: (view, event) => {
      takeSelection(view)
      if (event.keyCode === 229) writeBeside(1)(view.state, view.dispatch)
      return false
    },
    handleDOMEvents: {
      dragover: (view, event) => { if (view.editable) dropAt(view, dragsPicture(view, event.dataTransfer) ? gapAt(view, event) : null); return false },
      dragleave: (view, event) => { if (!(event.relatedTarget instanceof Node) || !view.dom.contains(event.relatedTarget)) dropAt(view, null); return false },
      dragend: (view) => { dropAt(view, null); return false },
      contextmenu: (_view, event) => extras.onMenu(event),
      compositionstart: () => { collab.setComposing(true); return false },
      compositionend: () => { window.setTimeout(() => collab.setComposing(false), 0); return false },
      focus: () => { extras.onFocusChange(); return false },
      blur: () => { void collab.flush(); extras.onFocusChange(); return false },
      beforeinput: (_view, event) => {
        // "Undo" from the browser's menu must not reach contenteditable's own history either.
        if (event.inputType === 'historyUndo') { event.preventDefault(); void store.undo.undo(); return true }
        if (event.inputType === 'historyRedo') { event.preventDefault(); void store.undo.redo(); return true }
        return false
      },
    },
  })
  const hooks = testHooks()
  const shown = () => view.state.doc.toJSON() as unknown
  if (hooks) {
    hooks.editors[collab.entityId] = shown
    hooks.canonicalize = (ast) => JSON.parse(store.core.richtext_canonicalize(JSON.stringify(ast))) as unknown
    hooks.richTextAnchors = richTextAnchors
  }
  return {
    view,
    dispose: () => {
      if (hooks && hooks.editors[collab.entityId] === shown) delete hooks.editors[collab.entityId]
      view.destroy()
    },
  }
}

const NO_ANNOTATIONS: AnnotationMark[] = []

// ---- Markdown source mode, remembered per Block and rich text on this device (流式页交互改进 §4.3)

const SOURCE_KEY = 'aiworkspace.md-source'

function sourcePrefs(): string[] {
  try { return JSON.parse(window.localStorage.getItem(SOURCE_KEY) ?? '[]') as string[] } catch { return [] }
}

function writeSourcePref(key: string, on: boolean) {
  const list = sourcePrefs().filter((entry) => entry !== key)
  if (on) list.push(key)
  try { window.localStorage.setItem(SOURCE_KEY, JSON.stringify(list.slice(-200))) } catch { /* a preference only */ }
}

/** Block types offered in a flow page's `/` menu besides text (data, media, AI); a canvas-only type says so itself
 * (`traits.flowInsertable`, UI 框架 PRD §10.1). */
const slashOffers = (definition: { type: string; traits?: { flowInsertable?: false } }) => definition.type !== 'richtext' && definition.traits?.flowInsertable !== false
const SLASH_ICONS: Record<string, typeof Table> = { table: Table, asset: ImageIcon, record: ListTree, wish: Sparkles }

/** `/text` in a paragraph has nothing to change: the typed command still goes. */
const orAlready = (command: Command, already: boolean): Command => (already ? () => true : command)

const REFUSED: Record<LimitName, string> = {
  blocks: 'aiworkspace.richtext.limit.blocks',
  text: 'aiworkspace.richtext.limit.text',
  depth: 'aiworkspace.richtext.limit.depth',
  update: 'aiworkspace.richtext.limit.update',
}

function EditorSurface(props: SurfaceProps) {
  const { collab, editable, entities, renderEmbed, onOpenEntity, onAnnotate, intentKey } = props
  const annotations = props.annotations ?? NO_ANNOTATIONS
  const activeAnnotation = props.activeAnnotation ?? null
  const store = useStore()
  const { t } = useAiwsText()
  const flow = useFlowBlock()
  const page = flow !== null
  const hostRef = useRef<HTMLDivElement>(null)
  const [root, bindRoot] = useState<HTMLDivElement | null>(null)
  const viewRef = useRef<EditorView | null>(null)
  const editableRef = useRef(editable)
  const openEntityRef = useRef(onOpenEntity)
  const activateRef = useRef(props.onActivateAnnotation)
  const [embeds, setEmbeds] = useState<Embeds>(new Map())
  const [pictures, setPictures] = useState<Pictures>(new Map())
  const [holders] = useState(() => new Map<string, HTMLElement>())
  const uploads = useSyncExternalStore(collab.pictures.subscribe, collab.pictures.snapshot)
  /** The picture whose large view is open. */
  const [large, setLarge] = useState<string | null>(null)
  const [built, setBuilt] = useState<{ view: EditorView; host: HTMLElement } | null>(null)
  const [placements, setPlacements] = useState<Placement[]>([])
  /** What applies at the caret, for the format tools (recomputed on every editor state change). */
  const [at, setAt] = useState(NO_FORMAT)
  /** Selection, focus and the `/` command: what the floating parts follow. `held`: a tool of the text has the focus; `quiet`:
   * the selection is being dragged out, or the text's menu is open. */
  const [float, setFloat] = useState<{ focused: boolean; held: boolean; quiet: boolean; touch: boolean; from: number; to: number; slash: SlashState | null }>({ focused: false, held: false, quiet: false, touch: false, from: 0, to: 0, slash: null })
  /** The pointer on the text: one is down; the mouse button is down (a selection is dragged out); the last press was a
   * finger's. */
  const pointer = useRef({ down: false, pressed: false, touch: false })
  /** The text's own menu is open, for this text. */
  const menuShown = useRef<false | 'asked' | 'in'>(false)
  const menuHost = useContext(EditorMenuContext)
  /** The menu where no page shows it (a document's page, the text of a record). */
  const [ownMenu, setOwnMenu] = useState<{ at: { x: number; y: number }; items: MenuItem[] } | null>(null)
  const sourceKey = `${store.session.workspaceId}/${collab.entityId}/${intentKey ?? ''}`
  /** Markdown source: `selection` is the editor's when the user switched, null when it is only how this Block was left. */
  const [source, setSource] = useState<{ on: boolean; selection: Selection | null }>(() => ({ on: editable && sourcePrefs().includes(sourceKey), selection: null }))
  const [refused, setRefused] = useState<LimitName | null>(null)
  const [linkOpen, setLinkOpen] = useState(false)
  const [pictureOpen, setPictureOpen] = useState(false)
  const [wordsOpen, setWordsOpen] = useState(false)
  // stable holders read by the editor plugins (created once per view)
  const [slashKeys] = useState(() => new Map<'h', (key: SlashKey) => boolean>())
  const [docEvents] = useState(() => new Emitter())
  const [escapeHolder] = useState(() => new Map<'f' | 'a' | 'l', () => boolean>())
  const [menuHolder] = useState(() => new Map<'m', (event: MouseEvent | null) => boolean>())
  const bubbleRef = useRef<HTMLDivElement>(null)
  const panelOpen = useRef(false)
  useEffect(() => { panelOpen.current = linkOpen || pictureOpen || wordsOpen })
  const followRef = useRef<() => void>(() => undefined)
  const nameOfId = (id: string) => { const entity = entities.find((e) => e.entity_id === id); return entity?.title ?? entity?.name ?? id }
  const [names] = useState(() => new Map<'f', (id: string) => string>())
  const codec = useMemo(() => markdownCodec(store.core, (id) => names.get('f')?.(id) ?? id,
    (address) => knownAddress(store, address, () => collab.json() as unknown as AstNode, (id) => collab.pictures.local(id) !== undefined)), [store, names, collab])
  const toggleSourceRef = useRef<() => void>(() => undefined)
  const requestSourceExit = useRef<(() => void) | null>(null)

  useEffect(() => {
    openEntityRef.current = onOpenEntity
    activateRef.current = props.onActivateAnnotation
    names.set('f', nameOfId)
    // Esc leaves the text for its Block, selected
    escapeHolder.set('f', () => {
      const leave = flow ? flow.select : props.onExit
      if (!leave) return false
      viewRef.current?.dom.blur()
      leave()
      return true
    })
  })
  useEffect(() => {
    const view = viewRef.current
    // a view that may not be edited does not follow the browser's selection: a caret put into the text a moment before the
    // right to write arrived is where the user is
    const at = editable && !editableRef.current && view ? domSelection(view) : null
    editableRef.current = editable
    view?.setProps({ editable: () => editable })
    if (at && view) view.dispatch(view.state.tr.setSelection(TextSelection.between(view.state.doc.resolve(at.anchor), view.state.doc.resolve(at.head))))
  }, [editable])

  // the canvas opened this editor by typing or by double-clicking a spot: the text goes in, the caret goes there
  const applyIntent = (view: EditorView, { value, caretAt }: Intent) => {
    if (value.startsWith('type:')) {
      const end = Selection.atEnd(view.state.doc)
      view.dispatch(view.state.tr.setSelection(end).insertText(value.slice(5)))
    } else if (caretAt) {
      view.dom.closest('.aiws-block-body')?.scrollTo(caretAt.scrollLeft, caretAt.scrollTop)
      const pos = view.posAtCoords(caretAt)
      view.dispatch(view.state.tr.setSelection(pos ? TextSelection.near(view.state.doc.resolve(pos.pos)) : Selection.atEnd(view.state.doc)))
    } else if (value === 'newline') {
      // "continue writing" below the text: an empty last line, or a new one
      const doc = view.state.doc
      const lastNode = doc.lastChild
      if (lastNode && lastNode.type.name === 'paragraph' && lastNode.content.size === 0) view.dispatch(view.state.tr.setSelection(Selection.atEnd(doc)))
      else {
        const tr = view.state.tr.insert(doc.content.size, view.state.schema.nodes.paragraph.create())
        view.dispatch(tr.setSelection(TextSelection.create(tr.doc, tr.doc.content.size - 1)).scrollIntoView())
      }
    } else view.dispatch(view.state.tr.setSelection(Selection.atEnd(view.state.doc)))
    view.focus()
  }
  const intent = useIntent(intentKey ?? '')
  const { onReady } = props
  useEffect(() => { if (built && !built.view.isDestroyed) onReady?.(built.view) }, [built, onReady])

  useEffect(() => {
    const host = hostRef.current
    if (!host) return
    let live = true
    const follow = () => {
      const view = viewRef.current
      if (!view || view.isDestroyed) return
      const state = view.state
      // a menu or a field of the bubble is part of working on the selection
      const bubble = bubbleRef.current
      // the text's menu is open from when it was asked for until the focus has been in it and left it
      const inMenu = document.activeElement?.closest('.aiws-context-menu') != null
      if (menuShown.current) menuShown.current = inMenu ? 'in' : menuShown.current === 'asked' && view.hasFocus() ? 'asked' : false
      const menu = menuShown.current !== false
      const held = !view.hasFocus() && (menu || (panelOpen.current && document.activeElement?.closest('.aiws-link-float') != null)
        || (bubble !== null && (bubble.contains(document.activeElement) || bubble.querySelector('[aria-expanded="true"]') !== null)))
      setFloat((previous) => {
        const next = { focused: view.hasFocus() || held, held, quiet: menu || pointer.current.pressed, touch: pointer.current.touch, from: state.selection.from, to: state.selection.to, slash: slashKey.getState(state) ?? null }
        return Object.entries(next).every(([key, value]) => previous[key as keyof typeof previous] === value) ? previous : next
      })
      holdSelection(view, held)
    }
    const later = () => { window.setTimeout(() => { if (live) follow() }, 0) }
    followRef.current = later
    const result = buildView(host, store, collab, () => editableRef.current, setEmbeds, setPictures, (id) => openEntityRef.current(id), {
      onPlaced: setPlacements,
      onClick: (id) => activateRef.current?.(id),
    }, (view) => {
      const next = formatAt(view.state)
      setAt((previous) => (Object.entries(next).every(([key, value]) => previous[key as keyof typeof previous] === value) ? previous : next))
      follow()
      docEvents.emit()
    }, {
      placeholder: props.placeholder,
      slashKeys: (key) => slashKeys.get('h')?.(key) ?? false,
      toggleSource: () => toggleSourceRef.current(),
      codec: () => codec,
      // back by a key or a tool, the held selection is let go at once: let go later, it is put back over a key pressed
      // meanwhile. A press still has its caret to place
      onFocusChange: () => {
        const view = viewRef.current
        if (view?.hasFocus() && !pointer.current.down && !pointer.current.touch) holdSelection(view, false)
        later()
      },
      onEscape: () => escapeHolder.get('f')?.() ?? false,
      onLink: () => escapeHolder.get('l')?.() ?? false,
      onAnnotate: () => escapeHolder.get('a')?.() ?? false,
      onMenu: (event) => menuHolder.get('m')?.(event) ?? false,
      holder: (id) => {
        const holder = holders.get(id) ?? document.createElement('span')
        holder.className = 'aiws-picture'
        holders.set(id, holder)
        return holder
      },
      onRefused: setRefused,
      page,
    })
    viewRef.current = result.view
    queueMicrotask(() => { if (live) setBuilt({ view: result.view, host }) })
    return () => {
      live = false
      viewRef.current = null
      setBuilt(null)
      result.dispose()
    }
  }, [store, collab, slashKeys, docEvents, codec, escapeHolder, menuHolder, holders, page, props.placeholder])

  // the bubble comes when the mouse button is released: while a selection is dragged out it would follow and cover the
  // words being selected
  useEffect(() => {
    const released = () => { pointer.current.down = false; if (pointer.current.pressed) { pointer.current.pressed = false; followRef.current() } }
    window.addEventListener('pointerup', released, true)
    window.addEventListener('pointercancel', released, true)
    window.addEventListener('blur', released)
    return () => { window.removeEventListener('pointerup', released, true); window.removeEventListener('pointercancel', released, true); window.removeEventListener('blur', released) }
  }, [])
  // a tool that held the selection lost the focus to another place: the selection is no longer shown
  useEffect(() => {
    if (!float.held) return
    const look = () => followRef.current()
    document.addEventListener('focusin', look)
    document.addEventListener('pointerup', look)
    return () => { document.removeEventListener('focusin', look); document.removeEventListener('pointerup', look) }
  }, [float.held])

  // the reason a change was refused goes with the next thing the user does
  useEffect(() => {
    if (!refused || !built) return
    const clear = () => setRefused(null)
    const doc = built.view.state.doc
    const off = docEvents.subscribe(() => { if (built.view.state.doc !== doc) clear() })
    const timer = window.setTimeout(clear, 12_000)
    return () => { off(); window.clearTimeout(timer) }
  }, [refused, built, docEvents])

  useEffect(() => {
    // what was typed or pressed waits for the right to write
    if (!built || built.view.isDestroyed || !intent || !intentKey || !editable) return
    consumeIntent(store, intentKey, intent)
    if (source.on) {
      // the text area takes the caret at its end (typed characters go after it)
      const area = root?.querySelector<HTMLTextAreaElement>('textarea.aiws-md-source')
      if (!area) return
      area.focus()
      area.setSelectionRange(area.value.length, area.value.length)
      if (intent.value.startsWith('type:')) document.execCommand('insertText', false, intent.value.slice(5))
      return
    }
    applyIntent(built.view, intent)
  }, [store, built, intent, intentKey, source.on, root, editable])

  useEffect(() => {
    if (built && !built.view.isDestroyed) setAnnotations(built.view, annotations, activeAnnotation)
  }, [built, annotations, activeAnnotation])

  const toggleSource = () => {
    const view = built?.view
    if (!view || view.isDestroyed) return
    if (source.on) {
      requestSourceExit.current?.()
    } else if (editable) {
      setSource({ on: true, selection: view.state.selection })
      writeSourcePref(sourceKey, true)
    }
  }
  useEffect(() => { toggleSourceRef.current = toggleSource })
  /** Back from source mode: what was selected in the text is selected in the editor. */
  const leaveSource = (selection: Selection) => {
    setSource({ on: false, selection: null })
    writeSourcePref(sourceKey, false)
    const view = built?.view
    if (!view || view.isDestroyed) return
    view.dispatch(view.state.tr.setSelection(selection))
    window.setTimeout(() => {
      if (view.isDestroyed) return
      view.focus()
      view.dispatch(view.state.tr.scrollIntoView())
    }, 0)
  }

  const annotate = () => {
    const view = built?.view
    if (!view || view.isDestroyed || !onAnnotate) return
    const anchor = captureAnchor(makeHost(collab.entityId, view.state.doc, collab.working, selectionOf(view)))
    if (anchor) onAnnotate(anchor)
    else store.notify('info', t('aiworkspace.richtext.annotate.nothingSelected'))
  }

  useEffect(() => { escapeHolder.set('a', () => { if (!onAnnotate) return false; annotate(); return true }) })

  const run = (command: Command) => {
    const view = built?.view
    if (!view || view.isDestroyed) return
    asStep(command)(view.state, view.dispatch, view)
    view.focus()
  }
  /** A panel may outlast the selection it was opened for: the picture is found by its id. */
  const changePicture = (blockId: string, attrs: Record<string, unknown>) => {
    const view = built?.view
    if (!view || view.isDestroyed) return
    view.state.doc.forEach((node, pos) => { if (node.attrs.block_id === blockId) asStep(setAttrs(attrs, pos))(view.state, view.dispatch) })
  }
  /** Does this apply where the caret is? One answer for the toolbar, the `/` menu and the keys: the command's own. */
  const can = (command: Command) => Boolean(built && !built.view.isDestroyed && command(built.view.state))
  const notHere = (command: Command) => !can(command) && t('aiworkspace.richtext.format.notHere')
  const schema = store.pmSchema
  const cells = entities.filter((entity) => entity.type_id === 'buckyos.cell' && !entity.deleted)
  const linkable = entities.filter((entity) => entity.type_id !== 'buckyos.container' && !entity.deleted)
  const nameOf = (entity: EntityEnvelope) => entity.name ?? entity.title ?? entity.entity_id
  const linkPicker = (close: () => void) => (
    <LinkPicker objects={linkable} cells={cells} nameOf={nameOf} href={at.link} schemes={store.schemaDef.marks.link.attrs?.href?.schemes ?? []}
      onPick={(kind, target) => { close(); run(kind === 'embed' ? insertEmbed(schema, target.entity_id) : insertLink(schema, target.entity_id, nameOf(target))) }}
      onAddress={(href) => { close(); run(setLink(href)) }} />
  )
  // pictures: a new file, or one the workspace has
  const pickFile = useFilePicker((message) => store.notify('error', message))
  const newPicture = editable ? newPictureReason(store, collab.entityId) : null
  const picked = at.picture ? JSON.parse(at.picture) as PictureAttrs & { block_id: string } : null
  const picturePicker = (close: () => void) => {
    const replaces = picked?.block_id
    return <PicturePicker reason={newPicture}
      onFile={() => {
        close()
        void pickFile.files({ accept: pictureTypes, multiple: !replaces }).then((files) => {
          const view = built?.view
          if (files?.length && view && !view.isDestroyed) { addPictures(view, collab, files, { replaces }); view.focus() }
        })
      }}
      onPick={(id) => {
        close()
        const view = built?.view
        if (!view || view.isDestroyed) return
        if (replaces) run(setAttrs({ ref: { entity_id: id } }))
        else { placeAssets(view, [id]); view.focus() }
      }} />
  }
  const toBlock = (value: string) => (value === 'p' ? setBlock(schema.nodes.paragraph) : value === 'code' ? setBlock(schema.nodes.code_block, { language: '' }) : setBlock(schema.nodes.heading, { level: Number(value.slice(1)) }))
  const lists = { bullet: toggleList(schema.nodes.bullet_list), ordered: toggleList(schema.nodes.ordered_list) }

  // the format tools (标准对象的交互改进 §5.2; 富文本 §2.2): declared once, as what applies where they are shown for (`now`: the
  // caret at this render, or where a context menu opens). In the near toolbar on a canvas and in the tools of a document's
  // page, with the character formats also in a bubble at the selection; elsewhere all of them in the bubble
  const blockTool = (now: FormatAt): ToolbarItem => ({
    kind: 'menu', id: 'block-type', icon: now.block === 'p' ? Pilcrow : Heading, label: t('aiworkspace.richtext.format.blockType'), value: now.block, onPick: (value) => run(toBlock(value)),
    items: [
      { value: 'p', label: t('aiworkspace.richtext.block.text') }, { value: 'h1', label: t('aiworkspace.richtext.block.heading', { level: 1 }) },
      { value: 'h2', label: t('aiworkspace.richtext.block.heading', { level: 2 }) }, { value: 'h3', label: t('aiworkspace.richtext.block.heading', { level: 3 }) },
      { value: 'code', label: t('aiworkspace.richtext.block.code') },
    ].map((item) => ({ ...item, disabled: item.value !== now.block && notHere(toBlock(item.value)) })),
  })
  /** The colour of the words selected (of what is typed next without a selection): the names of the schema, each shown
   * in the colour the theme gives it. */
  const colorTool = (now: FormatAt, mark: 'text_color' | 'highlight'): ToolbarItem => {
    const ink = mark === 'text_color'
    return {
      kind: 'color', id: ink ? 'text-color' : 'highlight', icon: ink ? Baseline : Highlighter, label: t(ink ? 'aiworkspace.richtext.format.textColor' : 'aiworkspace.richtext.format.highlight'),
      value: ink ? now.color : now.highlight || 'none', disabled: notHere(setMark(schema.marks[mark], null)),
      extras: [ink ? { value: '', label: t('aiworkspace.canvas.color.default') } : { value: 'none', label: t('aiworkspace.richtext.format.noHighlight') }],
      choices: (store.schemaDef.marks[mark].attrs?.color?.values ?? []).map((name) => ({ value: name, label: t(`aiworkspace.canvas.color.${name}`), color: `var(--aiws-${ink ? 'ink' : 'hl'}-${name})` })),
      onPick: (name) => run(setMark(schema.marks[mark], name && name !== 'none' ? { color: name } : null)),
    }
  }
  const characterTools = (now: FormatAt): ToolbarItem[] => [
    { kind: 'button', id: 'bold', icon: Bold, label: t('aiworkspace.richtext.format.bold'), key: 'Ctrl+B', active: now.strong, run: () => run(toggleMark(schema.marks.strong)) },
    { kind: 'button', id: 'italic', icon: Italic, label: t('aiworkspace.richtext.format.italic'), key: 'Ctrl+I', active: now.em, run: () => run(toggleMark(schema.marks.em)) },
    { kind: 'button', id: 'underline', icon: Underline, label: t('aiworkspace.richtext.format.underline'), key: 'Ctrl+U', active: now.underline, run: () => run(toggleMark(schema.marks.underline)) },
    { kind: 'button', id: 'strike', icon: Strikethrough, label: t('aiworkspace.richtext.format.strike'), key: 'Ctrl+Shift+S', active: now.strike, run: () => run(toggleMark(schema.marks.strike)) },
    { kind: 'button', id: 'code', icon: Code, label: t('aiworkspace.richtext.format.code'), key: 'Ctrl+E', active: now.code, run: () => run(toggleMark(schema.marks.code)) },
    colorTool(now, 'text_color'), colorTool(now, 'highlight'),
  ]
  const listTool = (now: FormatAt): ToolbarItem => ({
    kind: 'menu', id: 'list', icon: now.list === 'ordered' ? ListOrdered : List, label: t('aiworkspace.richtext.block.list'), value: now.list,
    items: [
      { value: 'bullet', label: t('aiworkspace.richtext.block.bullet'), icon: List, disabled: notHere(lists.bullet) },
      { value: 'ordered', label: t('aiworkspace.richtext.block.ordered'), icon: ListOrdered, disabled: notHere(lists.ordered) },
      { value: 'lift', label: t('aiworkspace.richtext.format.liftList'), disabled: now.list === '' && t('aiworkspace.richtext.format.notHere') },
    ],
    onPick: (value) => run(value === 'lift' ? liftListItem(schema.nodes.list_item) : value === 'ordered' ? lists.ordered : lists.bullet),
  })
  const linkTool = (now: FormatAt): ToolbarItem => ({ kind: 'panel', id: 'link', icon: Link2, label: t('aiworkspace.richtext.format.link'), active: now.link !== '', render: linkPicker })
  const pictureTools = (shown: PictureAttrs & { block_id: string }): ToolbarItem[] => {
    const beside = built && !built.view.isDestroyed ? built.view.state.selection : null
    const [above, below] = beside ? [beside.$from.nodeBefore, beside.$to.nodeAfter] : [null, null]
    return [
      { kind: 'menu', id: 'picture-width', icon: Scaling, label: t('aiworkspace.richtext.picture.width'), value: shown.width === null ? 'own' : String(shown.width),
        items: [{ value: 'own', label: t('aiworkspace.richtext.picture.ownWidth') }, ...['25', '50', '75', '100'].map((value) => ({ value, label: `${value}%` }))],
        onPick: (value) => run(setAttrs({ width: value === 'own' ? null : Number(value) })) },
      { kind: 'panel', id: 'picture-words', icon: Captions, label: t('aiworkspace.richtext.picture.words'), active: Boolean(shown.caption || shown.alt),
        render: (close) => <PictureWords key={shown.block_id} caption={shown.caption} alt={shown.alt} onDone={close} onChange={(words) => changePicture(shown.block_id, words)} /> },
      { kind: 'panel', id: 'picture-replace', icon: Replace, label: t('aiworkspace.richtext.picture.replace'), render: picturePicker },
      { kind: 'button', id: 'picture-open', icon: Maximize2, label: t('aiworkspace.richtext.picture.open'), run: () => setLarge(shown.block_id) },
      { kind: 'separator', id: 'sep-picture' },
      { kind: 'button', id: 'picture-up', icon: ArrowUp, label: t('aiworkspace.richtext.picture.up'), key: 'Alt+↑', disabled: notHere(moveSelected(-1)), run: () => run(moveSelected(-1)) },
      { kind: 'button', id: 'picture-down', icon: ArrowDown, label: t('aiworkspace.richtext.picture.down'), key: 'Alt+↓', disabled: notHere(moveSelected(1)), run: () => run(moveSelected(1)) },
      ...(above?.isTextblock ? [] : [{ kind: 'button' as const, id: 'picture-above', icon: BetweenHorizontalStart, label: t('aiworkspace.richtext.picture.writeAbove'), run: () => run(writeBeside(-1)) }]),
      ...(below?.isTextblock ? [] : [{ kind: 'button' as const, id: 'picture-below', icon: BetweenHorizontalEnd, label: t('aiworkspace.richtext.picture.writeBelow'), run: () => run(writeBeside(1)) }]),
      { kind: 'button', id: 'picture-delete', icon: Trash2, label: t('aiworkspace.richtext.picture.delete'), run: () => run(deleteSelection) },
    ]
  }
  const annotateTools: ToolbarItem[] = onAnnotate ? [{ kind: 'button', id: 'annotate-text', icon: MessageSquarePlus, label: t('aiworkspace.richtext.format.annotate'), key: 'Ctrl+Alt+M', run: annotate }] : []
  const withAnnotate = (items: ToolbarItem[]): ToolbarItem[] => [...items, ...(items.length && annotateTools.length ? [{ kind: 'separator' as const, id: 'sep-annotate' }] : []), ...annotateTools]
  const tools = withAnnotate(!editable ? [] : picked ? pictureTools(picked) : [
    blockTool(at), { kind: 'separator', id: 'sep-type' }, ...characterTools(at), listTool(at), linkTool(at),
    { kind: 'panel', id: 'picture', icon: ImagePlus, label: t('aiworkspace.richtext.picture.insert'), render: picturePicker },
  ])
  // the input mode is a tool of its own on a canvas (on a page it sits in the text's corner)
  const nearTools: ToolbarItem[] = editable ? [...tools, { kind: 'separator', id: 'sep-source' }, { kind: 'button', id: 'markdown-source', icon: FileCode, label: t('aiworkspace.richtext.source.mode'), key: 'Ctrl+/', active: source.on, run: toggleSource }] : tools
  const inNearToolbar = useEditorToolbar('richtext', nearTools)
  const bubbleTools = !inNearToolbar ? tools : picked ? [] : withAnnotate(editable ? [...characterTools(at), linkTool(at)] : [])

  // ---- the text's own menu (富文本 §2.3): by the right mouse button, the menu key and Shift+F10. A finger's long press
  // and Shift with the right button keep the browser's
  /** Cut or copy the selection the way the keys do. */
  const clip = (kind: 'cut' | 'copy') => {
    const view = built?.view
    if (!view || view.isDestroyed) return
    view.focus()
    document.execCommand(kind)
  }
  /** Paste from the system clipboard, read on request: what a paste by the key brings, or only its words. */
  const pasteRead = (plain: boolean) => {
    void readClipboardCommand().then((result) => {
      const view = built?.view
      if (!view || view.isDestroyed) return
      view.focus()
      if (!result.ok) { store.notify('info', t('aiworkspace.richtext.menu.pasteByKey')); return }
      const { html, text, files } = result.reader
      const data = new DataTransfer()
      if (html) data.setData('text/html', html)
      if (text) data.setData('text/plain', text)
      for (const file of files) data.items.add(file)
      const event = new ClipboardEvent('paste', { clipboardData: data })
      if (plain) { if (text) view.pasteText(text, event); return }
      let slice = html || !text ? null : formattedText(schema, codec, text, view.state.selection.$from)
      if (!slice) { if (html || !text) view.pasteHTML(html ?? '', event); else view.pasteText(text, event); return }
      view.someProp('transformPasted', (transform) => { slice = transform(slice as Slice, view, false) })
      view.dispatch(view.state.tr.replaceSelection(slice).scrollIntoView().setMeta('paste', true).setMeta('uiEvent', 'paste'))
    })
  }
  const openPanel = (item: Extract<ToolbarItem, { kind: 'panel' }>) => { if (item.id === 'link') setLinkOpen(true); else if (item.id === 'picture-words') setWordsOpen(true); else setPictureOpen(true) }
  /** The menu for what is selected now: a picture's tools, or the tools of text (a link's first). */
  const menuItems = (view: EditorView): MenuItem[] => {
    const now = formatAt(view.state)
    const shown = now.picture ? JSON.parse(now.picture) as PictureAttrs & { block_id: string } : null
    const items = (list: ToolbarItem[]) => list.map((item): MenuItem => asMenuItem(item, t, openPanel) ?? { id: item.id, separator: true })
    if (shown) return items(pictureTools(shown))
    const nothing = view.state.selection.empty
    return [
      ...(now.link ? [
        { id: 'link-open', label: t('aiworkspace.richtext.menu.openLink'), run: () => openLink({ openEntity: onOpenEntity }, now.link) },
        { id: 'link-edit', label: t('aiworkspace.richtext.menu.editLink'), hint: 'Ctrl+K', run: () => setLinkOpen(true) },
        { id: 'link-remove', label: t('aiworkspace.richtext.menu.removeLink'), run: () => run(setLink(null)) },
        { id: 'sep-link', separator: true },
      ] : []),
      { id: 'cut', label: t('aiworkspace.canvas.clipboard.cutAction'), hint: 'Ctrl+X', disabled: nothing, run: () => clip('cut') },
      { id: 'copy', label: t('aiworkspace.canvas.clipboard.copy'), hint: 'Ctrl+C', disabled: nothing, run: () => clip('copy') },
      { id: 'paste', label: t('aiworkspace.canvas.clipboard.paste'), hint: 'Ctrl+V', run: () => pasteRead(false) },
      { id: 'paste-plain', label: t('aiworkspace.richtext.menu.pastePlain'), hint: 'Ctrl+Shift+V', run: () => pasteRead(true) },
      { id: 'sep-clipboard', separator: true },
      ...items(characterTools(now)),
      { id: 'clear-format', label: t('aiworkspace.richtext.menu.clearFormat'), disabled: !can(clearFormat), run: () => run(clearFormat) },
      { id: 'sep-format', separator: true },
      ...items([blockTool(now), listTool(now)]),
      ...(now.link ? [] : [{ id: 'sep-add-link', separator: true }, { id: 'link-add', label: t('aiworkspace.richtext.menu.addLink'), hint: 'Ctrl+K', run: () => setLinkOpen(true) }]),
      ...(onAnnotate ? [{ id: 'sep-comment', separator: true }, { id: 'annotate-text', label: t('aiworkspace.richtext.slash.annotate'), hint: 'Ctrl+Alt+M', run: annotate }] : []),
    ]
  }
  const openMenu = (event: MouseEvent | null): boolean => {
    const view = built?.view
    if (!view || view.isDestroyed || !view.editable) return false
    const byMouse = event !== null && event.button === 2
    if (event) {
      if (pointer.current.touch || (event as PointerEvent).pointerType === 'touch' || (byMouse && event.shiftKey)) return false
      event.preventDefault()
    }
    if (view.composing) return true
    takeSelection(view)
    let point: { x: number; y: number }
    if (byMouse) {
      // a click in the selection keeps it; one outside moves the caret there first, one on a picture selects it
      const { doc, selection } = view.state
      const figure = event.target instanceof Element ? event.target.closest('figure.aiws-picture') : null
      const hit = view.posAtCoords({ left: event.clientX, top: event.clientY })
      const picture = figure && view.dom.contains(figure) ? view.posAtDOM(figure, 0) : -1
      if (picture >= 0 && doc.nodeAt(picture)?.type.name === 'image') {
        if (!(selection instanceof NodeSelection) || selection.from !== picture) view.dispatch(view.state.tr.setSelection(NodeSelection.create(doc, picture)))
      } else if (hit && (selection.empty || selection instanceof NodeSelection || hit.pos < selection.from || hit.pos > selection.to)) {
        view.dispatch(view.state.tr.setSelection(TextSelection.near(doc.resolve(hit.pos))))
      }
      point = { x: event.clientX, y: event.clientY }
    } else {
      const box = view.coordsAtPos(view.state.selection.head)
      point = { x: box.left, y: box.bottom + 4 }
    }
    const items = menuItems(view)
    menuShown.current = 'asked'
    // a menu that did not take the focus is not waited for
    window.setTimeout(() => { if (menuShown.current === 'asked') { menuShown.current = false; followRef.current() } }, 400)
    if (intentKey && menuHost?.({ blockId: intentKey, at: point, items, trigger: view.dom })) return true
    const area = root?.closest<HTMLElement>('.aiws-root')?.getBoundingClientRect()
    setOwnMenu({ at: { x: Math.round(point.x - (area?.left ?? 0)), y: Math.round(point.y - (area?.top ?? 0)) }, items })
    return true
  }
  useEffect(() => { menuHolder.set('m', openMenu) })
  const closeOwnMenu = () => {
    setOwnMenu(null)
    const view = built?.view
    if (view && !view.isDestroyed && (document.activeElement === document.body || document.activeElement?.closest('.aiws-context-menu'))) view.focus()
  }

  // ---- `/` menu: turn the line into another kind, or put another Block after this text (on a page)
  const slashRun = (command: Command | null, then?: () => void) => {
    const view = built?.view
    if (!view || view.isDestroyed) return
    const tr = fromSlash(view.state, command)
    if (!tr) return
    view.dispatch(tr)
    // refused by a limit: the typed text stays, the menu goes
    if (slashKey.getState(view.state)) view.dispatch(closeSlash(view.state))
    view.focus()
    then?.()
  }
  const basic = t('aiworkspace.richtext.slash.groupBasic')
  const inputMode = t('aiworkspace.richtext.slash.groupInput')
  const slashBlock = (item: Omit<SlashItem, 'run' | 'group'>, command: Command): SlashItem => ({
    ...item, group: basic, run: () => slashRun(command),
    disabled: Boolean(float.slash && built && !built.view.isDestroyed && !fromSlash(built.view.state, command)),
  })
  const slashItems: SlashItem[] = editable && float.slash ? [
    slashBlock({ id: 'text', label: t('aiworkspace.richtext.block.text'), icon: Type, keywords: 'text paragraph zw zhengwen p' }, orAlready(setBlock(schema.nodes.paragraph), at.block === 'p')),
    slashBlock({ id: 'h1', label: t('aiworkspace.richtext.block.heading', { level: 1 }), icon: Heading1, keywords: 'h1 heading bt biaoti #', hint: '#' }, orAlready(toBlock('h1'), at.block === 'h1')),
    slashBlock({ id: 'h2', label: t('aiworkspace.richtext.block.heading', { level: 2 }), icon: Heading2, keywords: 'h2 heading bt biaoti ##', hint: '##' }, orAlready(toBlock('h2'), at.block === 'h2')),
    slashBlock({ id: 'h3', label: t('aiworkspace.richtext.block.heading', { level: 3 }), icon: Heading3, keywords: 'h3 heading bt biaoti ###', hint: '###' }, orAlready(toBlock('h3'), at.block === 'h3')),
    slashBlock({ id: 'bullet', label: t('aiworkspace.richtext.block.bullet'), icon: List, keywords: 'bullet list ul lb liebiao -', hint: '-' }, lists.bullet),
    slashBlock({ id: 'ordered', label: t('aiworkspace.richtext.block.ordered'), icon: ListOrdered, keywords: 'ordered number list ol bh bianhao 1.', hint: '1.' }, lists.ordered),
    slashBlock({ id: 'quote', label: t('aiworkspace.richtext.block.quote'), icon: TextQuote, keywords: 'quote blockquote yy yinyong >', hint: '>' }, toQuote(schema)),
    slashBlock({ id: 'code', label: t('aiworkspace.richtext.block.code'), icon: CodeXml, keywords: 'code pre dm daima ```', hint: '```' }, toBlock('code')),
    slashBlock({ id: 'divider', label: t('aiworkspace.richtext.block.divider'), icon: Minus, keywords: 'divider hr line fgx fengexian ---', hint: '---' }, insertDivider(schema)),
    { id: 'link', label: t('aiworkspace.richtext.slash.link'), icon: Link2, keywords: 'link web url embed object lj lianjie wz wangzhi qr qianru', hint: 'Ctrl+K', group: basic, run: () => slashRun(null, () => setLinkOpen(true)) },
    { id: 'picture', label: t('aiworkspace.richtext.slash.picture'), icon: ImageIcon, keywords: 'image picture photo tp tupian ct chatu zp zhaopian', group: basic, run: () => slashRun(null, () => setPictureOpen(true)) },
    ...(flow ? registryEntries().filter((entry) => entry.catalog.standard && slashOffers(entry.definition)).map((entry): SlashItem => ({
      id: `block-${entry.definition.type}`, label: entry.definition.type === 'asset' ? t('aiworkspace.richtext.slash.fileBelow') : entry.title, icon: SLASH_ICONS[entry.definition.type] ?? Table,
      keywords: `${entry.definition.type} block ${entry.definition.type === 'table' ? 'bg biaoge database' : entry.definition.type === 'asset' ? 'tp tupian image picture file' : entry.definition.type === 'wish' ? 'xyg xuyuan ai wish' : ''}`,
      group: t('aiworkspace.richtext.slash.groupInsertBelow'), run: () => slashRun(null, () => flow.insertAfter(entry)),
    })) : []),
    { id: 'markdown', label: t('aiworkspace.richtext.source.mode'), icon: FileCode, keywords: 'markdown md source ym yuanma xl xinliu notepad', hint: 'Ctrl+/', group: inputMode, run: () => slashRun(null, toggleSource) },
    ...(onAnnotate ? [{ id: 'annotate', label: t('aiworkspace.richtext.slash.annotate'), icon: MessageSquarePlus, keywords: 'comment annotate pz pizhu', hint: 'Ctrl+Alt+M', group: inputMode, run: () => slashRun(null, annotate) }] : []),
  ] : []
  useEffect(() => { escapeHolder.set('l', () => { if (!editable) return false; setLinkOpen(true); return true }) })
  const closeLink = () => { setLinkOpen(false); built?.view.focus() }
  const leavePanel = useCallback(() => { setLinkOpen(false); setPictureOpen(false); setWordsOpen(false) }, [])
  const closePicture = () => { setPictureOpen(false); setWordsOpen(false); built?.view.focus() }
  useEffect(() => { for (const id of holders.keys()) if (!collab.pictures.get(id)) holders.delete(id) }, [holders, collab, uploads])

  // the bubble: at a selection that is there (not while it is dragged out, not under the text's menu); where the tools
  // have a place of their own (a near toolbar, a phone's format bar) a finger's selection keeps to the system's handles
  const showBubble = !linkOpen && !pictureOpen && !wordsOpen && !source.on && built !== null && float.focused && float.from !== float.to && !float.quiet && !ownMenu && !(inNearToolbar && float.touch) && bubbleTools.length > 0
  const overlay = root?.closest<HTMLElement>('.aiws-root') ?? null
  return (
    <div ref={bindRoot} className="aiws-richtext" data-editable={editable ? 'true' : 'false'} data-source={source.on ? 'true' : 'false'}
      onPointerDownCapture={(event) => {
        pointer.current.down = true
        pointer.current.touch = event.pointerType === 'touch'
        if (event.pointerType !== 'mouse' || event.button !== 0 || !hostRef.current?.contains(event.target as Node)) return
        pointer.current.pressed = true
        followRef.current()
      }}>
      {!inNearToolbar && editable && (
        <button type="button" className={`aiws-md-toggle${source.on ? ' is-on' : ''}`} data-testid="aiws-md-toggle" aria-pressed={source.on}
          title={source.on ? t('aiworkspace.richtext.source.leaveTitle') : t('aiworkspace.richtext.source.enterTitle')} onMouseDown={(event) => event.preventDefault()} onClick={toggleSource}>
          {source.on ? t('aiworkspace.richtext.source.leave') : 'MD'}
        </button>
      )}
      <div className="aiws-richtext-body">
        <div ref={hostRef} className="aiws-prose-host" hidden={source.on} />
        {source.on && built && (
          <MarkdownSourceEditor key={collab.generation} view={built.view} codec={codec} editable={editable} selection={source.selection} onExit={leaveSource} onEscape={() => escapeHolder.get('f')?.() ?? false}
            requestExit={requestSourceExit} subscribeDoc={docEvents.subscribe} collab={collab} />
        )}
        {!source.on && placements.length > 0 && (
          <AnnotationGutter container={built?.host ?? null} marks={annotations} placements={placements} active={activeAnnotation}
            onActivate={(id) => props.onActivateAnnotation?.(id)} />
        )}
      </div>
      {showBubble && overlay && createPortal(<FormatBubble ref={bubbleRef} view={built.view} items={bubbleTools} container={overlay} version={`${float.from}:${float.to}`} onFocusMoved={() => followRef.current()} />, overlay)}
      {ownMenu && overlay && createPortal(<ContextMenu at={ownMenu.at} items={ownMenu.items} onClose={closeOwnMenu} label={t('aiworkspace.richtext.menu.label')} testId="aiws-text-menu" />, overlay)}
      {!source.on && built && overlay && float.slash && editable && createPortal(
        <SlashMenu view={built.view} state={float.slash} items={slashItems} container={overlay} bindKeys={(handler) => { if (handler) slashKeys.set('h', handler); else slashKeys.delete('h') }} />,
        overlay,
      )}
      {(linkOpen || pictureOpen || (wordsOpen && picked)) && editable && built && overlay && createPortal(
        <CaretPanel view={built.view} container={overlay} onClose={linkOpen ? closeLink : closePicture} onLeave={leavePanel}>
          {linkOpen ? linkPicker(() => setLinkOpen(false)) : wordsOpen && picked
            ? <PictureWords key={picked.block_id} caption={picked.caption} alt={picked.alt} onDone={closePicture} onChange={(words) => changePicture(picked.block_id, words)} />
            : picturePicker(closePicture)}
        </CaretPanel>, overlay)}
      {[...embeds].map(([dom, reference]) => createPortal(renderEmbed(reference), dom))}
      {[...pictures].map(([dom, { attrs, selected, setWidth }]) => createPortal(
        <Picture picture={attrs} local={collab.pictures.local(attrs.ref.entity_id)} onWidth={selected && editable ? setWidth : undefined} pressOpens={!editable}
          open={large !== null && large === dom.getAttribute('data-block-id')} onOpen={(open) => setLarge(open ? dom.getAttribute('data-block-id') : null)} />, dom))}
      {uploads.map((upload) => { const holder = holders.get(upload.id); return holder && createPortal(<PictureWaiting upload={upload} onRetry={() => collab.pictures.retry(upload.id)} onRemove={() => collab.pictures.remove(upload.id)} />, holder, upload.id) })}
      {refused && <div className="aiws-warning" role="status" data-testid="aiws-richtext-refused">{t(REFUSED[refused], { max: store.schemaDef.limits[refused === 'text' ? 'max_text_utf16' : refused === 'blocks' ? 'max_blocks' : 'max_depth'] })}</div>}
      <DraftsBar collab={collab} view={built?.view ?? null} codec={codec} editable={editable} />
    </div>
  )
}

/** Where a link goes: a web address (the one at the caret can be changed or taken off), an object of this workspace, or a
 * Block shown in the text. A searchable list instead of a native select (§4.4). */
function LinkPicker({ objects, cells, nameOf, href, schemes, onPick, onAddress }: {
  objects: EntityEnvelope[]
  cells: EntityEnvelope[]
  nameOf: (entity: EntityEnvelope) => string
  /** The web link at the caret or in the selection. */
  href: string
  schemes: string[]
  onPick: (kind: 'link' | 'embed', target: EntityEnvelope) => void
  onAddress: (href: string | null) => void
}) {
  const { t } = useAiwsText()
  const [kind, setKind] = useState<'web' | 'link' | 'embed'>('web')
  const [query, setQuery] = useState('')
  const [address, setAddress] = useState(href)
  const target = webAddress(address, schemes)
  const list = (kind === 'embed' ? cells : objects).filter((entity) => !query || `${nameOf(entity)} ${entity.entity_id}`.toLowerCase().includes(query.toLowerCase())).slice(0, 80)
  return (
    <div className="aiws-near-panel" data-testid="aiws-link-picker">
      <div className="aiws-tabs" role="tablist">
        <button type="button" role="tab" aria-selected={kind === 'web'} data-testid="aiws-link-kind-web" onClick={() => setKind('web')}>{t('aiworkspace.richtext.link.web')}</button>
        <button type="button" role="tab" aria-selected={kind === 'link'} data-testid="aiws-link-kind-link" onClick={() => setKind('link')}>{t('aiworkspace.richtext.link.object')}</button>
        <button type="button" role="tab" aria-selected={kind === 'embed'} data-testid="aiws-link-kind-embed" onClick={() => setKind('embed')}>{t('aiworkspace.richtext.link.embed')}</button>
      </div>
      {kind === 'web' ? (
        <form className="aiws-link-web" onSubmit={(event) => { event.preventDefault(); event.stopPropagation(); if (target) onAddress(target) }}>
          <input type="text" inputMode="url" autoComplete="off" autoFocus aria-label={t('aiworkspace.richtext.link.address')} placeholder={t('aiworkspace.richtext.link.addressPlaceholder')} value={address}
            aria-invalid={address.trim() !== '' && !target} data-testid="aiws-link-address" onChange={(event) => setAddress(event.target.value)} />
          {address.trim() !== '' && !target && <div className="aiws-muted" role="status">{t('aiworkspace.richtext.link.badAddress')}</div>}
          <div className="aiws-link-web-actions">
            <button type="submit" className="aiws-primary" disabled={!target || target === href} data-testid="aiws-link-apply">{t(href ? 'aiworkspace.richtext.link.change' : 'aiworkspace.richtext.link.add')}</button>
            {href && <button type="button" data-testid="aiws-link-remove" onClick={() => onAddress(null)}>{t('aiworkspace.richtext.link.remove')}</button>}
          </div>
        </form>
      ) : <>
        <input type="search" aria-label={t('aiworkspace.richtext.link.search')} placeholder={t('aiworkspace.richtext.link.searchPlaceholder')} autoFocus value={query} data-testid="aiws-link-search" onChange={(event) => setQuery(event.target.value)} />
        <div className="aiws-near-panel-list">
          {list.map((entity) => (
            <button key={entity.entity_id} type="button" className="aiws-popover-item" data-testid={`aiws-link-pick-${entity.entity_id}`} onClick={() => onPick(kind, entity)}>
              {nameOf(entity)} <span className="aiws-muted">{entity.type_id === 'buckyos.cell' ? entity.view_type : entity.type_id.replace('buckyos.', '')}</span>
            </button>
          ))}
          {list.length === 0 && <div className="aiws-muted">{t('aiworkspace.richtext.link.empty')}</div>}
        </div>
      </>}
    </div>
  )
}

/** Read-only rendering from the backend's AST projection (used for embedded rich text cells). Object links are links here:
 * they are pressed, or reached with Tab and opened with Enter, like the web links beside them. */
export function StaticRichText({ entityId, renderEmbed }: { entityId: string; renderEmbed: (reference: Reference) => ReactNode }) {
  const store = useStore()
  const version = useVersion(`e:${entityId}`)
  const load = useCallback(() => store.session.read<RichTextContent>(entityId), [store, entityId])
  const { data, error } = useLoad(load, version)
  return error ? <div className="aiws-error">{error}</div> : <StaticDocument ast={data?.content.content} renderEmbed={renderEmbed} />
}

export function StaticDocument({ ast, renderEmbed }: { ast: AstNode | undefined; renderEmbed: (reference: Reference) => ReactNode }) {
  const store = useStore()
  const { openEntity } = useWorkspaceUi()
  const hostRef = useRef<HTMLDivElement>(null)
  const [shown, setShown] = useState<{ embeds: Embeds; pictures: ReadonlyMap<HTMLElement, PictureAttrs> }>({ embeds: new Map(), pictures: new Map() })
  const [large, setLarge] = useState<HTMLElement | null>(null)
  const links = useMemo(() => (ast ? linkIds(ast) : []), [ast])
  const titles = useSyncExternalStore(store.outline.subscribe, () => links.map((id) => objectTitle(store, id)).join('\n'))
  useEffect(() => {
    const host = hostRef.current
    if (!host || !ast) return
    let embeds = new Map<HTMLElement, Reference>()
    let pictures = new Map<HTMLElement, PictureAttrs>()
    const frame = (tag: string, name: string, node: PMNode) => {
      const dom = document.createElement(tag)
      dom.className = name
      if (node.attrs.block_id) dom.setAttribute('data-block-id', String(node.attrs.block_id))
      return dom
    }
    try {
      const serializer = new DOMSerializer({
        ...DOMSerializer.nodesFromSchema(store.pmSchema),
        object_embed: (node) => { const dom = frame('div', 'aiws-embed', node); embeds.set(dom, node.attrs.ref as Reference); return dom },
        image: (node) => { const dom = frame('figure', 'aiws-picture', node); pictures.set(dom, node.attrs as unknown as PictureAttrs); return dom },
        object_link: (node) => {
          const id = String((node.attrs.ref as Reference | null)?.entity_id ?? '')
          return [printPackage() ? 'span' : 'a', { class: 'aiws-object-link', ...(printPackage() ? {} : { href: `#${id}` }) }, String(node.attrs.label || objectTitle(store, id) || id)]
        },
      }, DOMSerializer.marksFromSchema(store.pmSchema))
      host.replaceChildren(serializer.serializeFragment(PMNode.fromJSON(store.pmSchema, ast).content))
    } catch (failure) {
      host.textContent = aiwsT('aiworkspace.richtext.renderFailed', { detail: describeError(failure) })
      embeds = new Map()
      pictures = new Map()
    }
    const id = window.setTimeout(() => setShown({ embeds, pictures }), 0)
    return () => window.clearTimeout(id)
  }, [ast, store, titles])
  const follow = (event: ReactMouseEvent<HTMLElement>) => {
    const link = event.target instanceof Element ? event.target.closest('a.aiws-object-link') : null
    if (!link) return
    event.preventDefault()
    event.stopPropagation()
    openEntity((link.getAttribute('href') ?? '').slice(1))
  }
  return (
    <div className="aiws-richtext" data-editable="false" onClick={follow}>
      <div ref={hostRef} className="aiws-prose aiws-prose-static" />
      {[...shown.embeds].map(([dom, reference]) => createPortal(renderEmbed(reference), dom))}
      {[...shown.pictures].map(([dom, attrs]) => createPortal(<Picture picture={attrs} pressOpens open={large === dom} onOpen={(open) => setLarge(open ? dom : null)} />, dom))}
    </div>
  )
}
