import { commandState } from './commands'
import { archiveSplit, isArchiveName } from '../data/urls'
/**
 * Context-menu registry and the built-in (default) providers.
 *
 * `fileBrowserMenuRegistry` is the shared instance the file browser uses;
 * other apps/extensions extend the menu by registering providers on it, and
 * system settings shape it through `setConfig`.
 */

import type {
  FileMenuAction,
  FileMenuConfig,
  FileMenuContext,
  FileMenuLabel,
  FileMenuProvider,
  FileMenuSection,
} from './types'

export class FileMenuRegistry {
  private providers = new Map<string, FileMenuProvider>()
  private config: FileMenuConfig = {}

  /** Register a provider; returns a disposer that unregisters it. */
  register(provider: FileMenuProvider): () => void {
    this.providers.set(provider.id, provider)
    return () => {
      this.providers.delete(provider.id)
    }
  }

  unregister(id: string) {
    this.providers.delete(id)
  }

  setConfig(config: FileMenuConfig) {
    this.config = config
  }

  getConfig(): FileMenuConfig {
    return this.config
  }

  /** Resolve the menu for one invocation context. */
  build(context: FileMenuContext): FileMenuSection[] {
    const { hiddenProviders = [], hiddenItems = [], providerOrder = {} } = this.config
    return [...this.providers.values()]
      .filter((provider) => !hiddenProviders.includes(provider.id))
      .sort(
        (a, b) => (providerOrder[a.id] ?? a.order) - (providerOrder[b.id] ?? b.order),
      )
      .filter((provider) => !provider.when || provider.when(context))
      .flatMap((provider) => provider.build(context))
      .map((section) => section.filter((item) => !hiddenItems.includes(item.id)))
      .filter((section) => section.length > 0)
      .map((section) => section.map((item) => {
        if (item.type !== 'action') return item
        const state = commandState(item.command, context)
        return { ...item, disabled: item.disabled || state.state !== 'available', disabledReason: state.reason }
      }))
  }
}

function label(
  key: string,
  fallback: string,
  vars?: Record<string, string | number>,
): FileMenuLabel {
  return { key: `filebrowser.menu.${key}`, fallback, vars }
}

function action(
  id: string,
  labelValue: FileMenuLabel,
  extra?: Partial<Omit<FileMenuAction, 'type' | 'id' | 'label'>>,
): FileMenuAction {
  return { type: 'action', id, command: extra?.command ?? id, label: labelValue, ...extra }
}

const isItem = (ctx: FileMenuContext) => ctx.target === 'item'
const isSelection = (ctx: FileMenuContext) => ctx.target === 'selection'
const isView = (ctx: FileMenuContext) => ctx.target === 'view'
const hasItems = (ctx: FileMenuContext) => isItem(ctx) || isSelection(ctx)
/** The computer (host realm): no shares, collections, permissions or AI meta there. */
const onComputer = (ctx: FileMenuContext) => ctx.currentUrl.startsWith('device://') || ctx.entries.some((entry) => entry.path.startsWith('device://'))

/** Open / preview — single item only. */
const openProvider: FileMenuProvider = {
  id: 'default.open',
  order: 100,
  when: hasItems,
  build: (ctx) => {
    if (isSelection(ctx)) {
      // Several files → one stable Preview session over exactly those files.
      if (ctx.entries.some((entry) => entry.kind === 'folder')) return []
      const count = ctx.entries.length
      return [[action('preview-selection', label('previewN', 'Preview {{count}} items', { count }), { icon: 'preview' })]]
    }
    const entry = ctx.entries[0]
    if (!entry) return []
    if (entry.kind === 'folder') {
      const section: FileMenuSection = [
        action('open', label('open', 'Open'), { icon: 'open' }),
      ]
      if (ctx.pane.canOpenInNewTab) {
        section.push(
          action('open-new-tab', label('openNewTab', 'Open in new tab'), {
            icon: 'open-new-tab',
          }),
        )
      }
      if (ctx.pane.canOpenInRightPane) {
        section.push(
          action('open-right', label('openRight', 'Open in right pane'), {
            icon: 'open-right',
          }),
        )
      }
      return [section]
    }
    // A `.pikg` opens the system installer (TODO §3.6): installing is its built-in handler, as Preview is for others.
    const pikg = /\.pikg$/i.test(entry.name) && entry.path.startsWith('/') && !archiveSplit(entry.path)
    return [
      [
        ...(pikg ? [action('install-pikg', { key: 'appInstaller.menu.install', fallback: 'Install…' }, { icon: 'install' })] : []),
        action('open', label('open', 'Open'), { icon: 'preview' }),
        { type: 'submenu', id: 'open-with', label: label('openWith', 'Open with'), icon: 'open', items: [
          ...(pikg ? [action('open-handler-install', { key: 'appInstaller.menu.installer', fallback: 'Installer' }, { command: 'install-pikg' })] : []),
          ...(ctx.contentHandlers ?? []).map(handler => action('open-handler-' + handler.key, { key: handler.label, fallback: handler.label }, { command: 'open-handler', args: { handlerKey: handler.key } })),
          action('choose-default', label('chooseDefault', 'Choose default app…')),
        ] },
        action('preview-new-window', label('openNewWindow', 'Open in new window'), {
          icon: 'open-new-tab',
        }),
        ...(isArchiveName(entry.name) && entry.path.startsWith('/') && !archiveSplit(entry.path)
          ? [action('preview-archive', label('previewArchive', 'Preview archive'), { icon: 'preview' })]
          : []),
      ],
    ]
  },
}

/** One file the share sheet of this device can take now (its copy read): "Send a copy…" is offered. */
const sendsCopy = (ctx: FileMenuContext) => isItem(ctx) && ctx.entries[0]?.kind !== 'folder' && !!ctx.delivery && ctx.delivery.sendCopy !== 'unavailable' && ctx.delivery.sendCopy !== 'failed'

/** Download to this device — files and multi-selections (TODO #798 §3 B; a phone sends a copy instead, when it can). */
const transferProvider: FileMenuProvider = {
  id: 'default.transfer',
  order: 200,
  when: hasItems,
  build: (ctx) => {
    const section: FileMenuSection = []
    // first in this group: Files has no "Save to My Files…" (TODO aiws-import-quick-entry §3)
    if (ctx.aiwsImport) section.push(action('import-aiws', { key: 'delivery.importAiws', fallback: 'Import to AI Workspace…' }, { icon: 'import' }))
    const download = !(ctx.delivery?.touch && sendsCopy(ctx)) && (isSelection(ctx) || ctx.entries[0]?.kind !== 'folder')
    if (download) section.push(action('download', { key: 'delivery.download', fallback: 'Download to this device' }, { icon: 'download' }))
    return section.length ? [section] : []
  },
}

/** Send a copy to an app of this device, share a link, set who can see it (TODO #798 §3 D, G). */
const sendProvider: FileMenuProvider = {
  id: 'default.send',
  order: 350,
  when: hasItems,
  build: (ctx) => {
    const section: FileMenuSection = []
    if (sendsCopy(ctx)) {
      const preparing = ctx.delivery?.sendCopy !== 'ready'
      section.push(action('send-copy', preparing ? { key: 'delivery.preparingCopy', fallback: 'Preparing a copy…' } : { key: 'delivery.sendCopy', fallback: 'Send a copy…' }, { icon: 'send' }))
    }
    if (isItem(ctx) && !onComputer(ctx)) {
      // A mount shows files that live elsewhere; a share link is made of what is inside it.
      if (!ctx.entries[0]?.mount) section.push(action('share', label('share', 'Share…'), { icon: 'share' }))
      if (ctx.entries[0]?.path.startsWith('/')) section.push(action('permissions', label('permissions', 'Permissions…'), { icon: 'permissions' }))
    }
    return section.length ? [section] : []
  },
}

/** Clipboard — copy paths / public URL; collection items expose both paths. */
const clipboardProvider: FileMenuProvider = {
  id: 'default.clipboard',
  order: 300,
  when: hasItems,
  build: (ctx) => {
    const count = ctx.entries.length
    const item = ctx.items[0]
    const section: FileMenuSection = [
      action('cut', label('cut', 'Cut'), { icon: 'move', shortcut: 'Ctrl/⌘X' }),
      // In Files and other BuckyOS Apps a paste gets the files (Zone references); outside BuckyOS, download, copy the
      // picture or send a copy (TODO #798 §3 E).
      action('copy', label('copy', 'Copy'), { icon: 'copy', shortcut: 'Ctrl/⌘C' }),
      ...(isItem(ctx) && ctx.delivery?.copyImage ? [action('copy-image', { key: 'delivery.copyImage', fallback: 'Copy image' }, { icon: 'image' })] : []),
      isSelection(ctx)
        ? action('copy-path', label('copyPaths', 'Copy {{count}} paths', { count }), {
            icon: 'copy',
          })
        : action(
            'copy-path',
            item?.ref
              ? label('copyOriginalPath', 'Copy original path')
              : label('copyPath', 'Copy path'),
            { icon: 'copy' },
          ),
    ]
    if (isItem(ctx) && item?.ref) {
      section.push(
        action('copy-ref-path', label('copyCollectionPath', 'Copy collection path'), {
          icon: 'copy',
        }),
      )
    }
    if (isItem(ctx) && ctx.entries[0]?.publicUrl) {
      section.push(
        action('copy-public-url', label('copyPublicUrl', 'Copy public URL'), {
          icon: 'link',
        }),
      )
    }
    section.push(action('copy-to', label('copyTo', 'Copy to…'), { icon: 'copy' }))
    if (ctx.otherPath) section.push(action('copy-other', label('copyOther', 'Copy to other pane'), { icon: 'copy', args: { path: ctx.otherPath } }))
    section.push(action('details', label('details', 'Details'), { icon: 'preview' }))
    return [section]
  },
}

/** Rename / move — storage reorganisation, folders only (real children). */
const organizeProvider: FileMenuProvider = {
  id: 'default.organize',
  order: 400,
  when: (ctx) => hasItems(ctx) && (ctx.capabilities.kind === 'folder' || !!ctx.searching),
  build: (ctx) => {
    const section: FileMenuSection = []
    if (isItem(ctx)) {
      section.push(action('rename', label('rename', 'Rename…'), { icon: 'rename' }))
    }
    section.push(action('move-to', label('moveTo', 'Move to…'), { icon: 'move' }))
    if (ctx.otherPath) section.push(action('move-other', label('moveOther', 'Move to other pane'), { icon: 'move', args: { path: ctx.otherPath } }))
    return section.length ? [section] : []
  },
}

/**
 * "Add to Collection ▸" — the core entry point for (AI-driven) organising.
 * Available on any selection in folders and views; building references never
 * moves or copies the underlying files.
 */
const addToCollectionProvider: FileMenuProvider = {
  id: 'default.add-to-collection',
  order: 450,
  when: (ctx) => hasItems(ctx) && ctx.capabilities.kind !== 'collection' && !onComputer(ctx),
  build: (ctx) => [
    [
      {
        type: 'submenu',
        id: 'add-to-collection',
        label: label('addToCollection', 'Add to Collection'),
        icon: 'collection',
        items: [
          ...ctx.collections.map((collection) =>
            action(
              `add-to-collection:${collection.id}`,
              { key: '', fallback: collection.title },
              {
                command: 'add-to-collection',
                args: { collectionId: collection.id },
                icon: 'collection',
              },
            ),
          ),
          action('new-collection', label('newCollection', 'New collection…'), {
            icon: 'new-folder',
          }),
        ],
      },
    ],
  ],
}

/** Collection member management — order, dangling refs. */
const collectionMemberProvider: FileMenuProvider = {
  id: 'default.collection-member',
  order: 500,
  when: (ctx) => hasItems(ctx) && ctx.capabilities.kind === 'collection',
  build: (ctx) => {
    const section: FileMenuSection = []
    if (ctx.capabilities.canReorder && ctx.sortKey === 'manual') {
      section.push(
        action('move-item-up', label('moveUp', 'Move up'), { icon: 'move-up' }),
        action('move-item-down', label('moveDown', 'Move down'), { icon: 'move-down' }),
      )
    }
    if (ctx.items.some((item) => item.ref?.broken)) {
      section.push(
        action('remove-broken', label('removeBroken', 'Remove dangling reference'), {
          icon: 'broken',
          danger: true,
        }),
      )
    }
    return section.length ? [section] : []
  },
}

/** Jump from a reference (collection member, view hit, folder link) to the original. */
const jumpToOriginalProvider: FileMenuProvider = {
  id: 'default.jump-original',
  order: 550,
  when: (ctx) =>
    isItem(ctx) &&
    !!(ctx.searching || ctx.items[0]?.ref || ctx.entries[0]?.link || ctx.capabilities.kind === 'view') &&
    !ctx.items[0]?.ref?.broken &&
    !ctx.entries[0]?.link?.broken,
  build: () => [
    [
      action('jump-to-original', label('jumpToOriginal', 'Jump to original location'), {
        icon: 'jump',
      }),
    ],
  ],
}

/**
 * Destructive actions — last section. The wording follows the location's
 * removal semantics: folders destroy data, collections only drop references
 * (the original file is untouched), views offer nothing.
 */
const dangerProvider: FileMenuProvider = {
  id: 'default.danger',
  order: 900,
  when: (ctx) => hasItems(ctx) && ctx.capabilities.removal !== null,
  build: (ctx) => {
    const count = ctx.entries.length
    if (ctx.capabilities.removal === 'remove-ref') {
      return [
        [
          isSelection(ctx)
            ? action(
                'remove-from-collection',
                label('removeFromCollectionN', 'Remove {{count}} from collection', { count }),
                { icon: 'remove-ref', danger: true },
              )
            : action(
                'remove-from-collection',
                label('removeFromCollection', 'Remove from collection'),
                { icon: 'remove-ref', danger: true },
              ),
        ],
      ]
    }
    // A mount is removed, never deleted: what it shows stays where it is.
    if (isItem(ctx) && ctx.entries[0]?.mount) {
      return [[action('unmount', label('unmount', 'Remove mount…'), { icon: 'unmount', danger: true })]]
    }
    return [
      [
        isSelection(ctx)
          ? action('delete', label('deleteN', 'Delete {{count}} items', { count }), {
              icon: 'trash',
              danger: true,
            })
          : action('delete', label('delete', 'Delete'), { icon: 'trash', danger: true }),
      ],
    ]
  },
}

/** A mount whose share is not connected: try again (with another account when the old one is refused). */
const mountProvider: FileMenuProvider = {
  id: 'default.mount',
  order: 150,
  when: (ctx) => isItem(ctx) && ctx.entries[0]?.mount?.state === 'offline',
  build: () => [[action('reconnect', label('reconnect', 'Reconnect…'), { icon: 'reconnect' })]],
}

/** Blank-area: create — only where content can actually be stored. */
const viewCreateProvider: FileMenuProvider = {
  id: 'default.view-create',
  order: 100,
  when: (ctx) => isView(ctx) && ctx.capabilities.acceptsContent,
  build: (ctx) => [
    [
      action('new-folder', label('newFolder', 'New folder'), { icon: 'new-folder' }),
      ...(ctx.mounts && ctx.currentUrl.startsWith('dfs://') ? [action('add-mount', label('addMount', 'Add mount…'), { icon: 'mount' })] : []),
      action('upload', label('upload', 'Upload…'), { icon: 'upload' }),
      action('paste', label('paste', 'Paste'), { icon: 'copy', shortcut: 'Ctrl/⌘V' }),
    ],
  ],
}

/** Blank-area inside a collection: structure management. */
const collectionViewProvider: FileMenuProvider = {
  id: 'default.collection-view',
  order: 100,
  when: (ctx) => isView(ctx) && ctx.capabilities.kind === 'collection',
  build: () => [
    [action('add-existing', label('addExisting', 'Add existing files'), { icon: 'collection' }), action('paste', label('pasteReferences', 'Paste references'), { icon: 'copy' }), action('new-group', label('newGroup', 'New group…'), { icon: 'new-folder' })],
  ],
}

/** Blank-area: display mode + refresh. */
const viewDisplayProvider: FileMenuProvider = {
  id: 'default.view-display',
  order: 200,
  when: isView,
  build: (ctx) => [
    [
      action('view-list', label('viewList', 'View as list'), {
        icon: 'view-list',
        disabled: ctx.viewMode === 'list',
      }),
      action('view-icon', label('viewIcon', 'View as icons'), {
        icon: 'view-icon',
        disabled: ctx.viewMode === 'icon',
      }),
      action('refresh', label('refresh', 'Refresh'), { icon: 'refresh' }),
    ],
    ...(ctx.viewMode === 'icon'
      ? [[
          action('icon-size-small', label('iconSmall', 'Small icons'), { command: 'icon-size', args: { size: 'small' }, icon: 'view-icon', disabled: ctx.iconSize === 'small' }),
          action('icon-size-medium', label('iconMedium', 'Medium icons'), { command: 'icon-size', args: { size: 'medium' }, icon: 'view-icon', disabled: ctx.iconSize === 'medium' }),
          action('icon-size-large', label('iconLarge', 'Large icons'), { command: 'icon-size', args: { size: 'large' }, icon: 'view-icon', disabled: ctx.iconSize === 'large' }),
        ]]
      : []),
  ],
}

/** Blank-area: access control of the folder being shown. */
const viewPermissionsProvider: FileMenuProvider = {
  id: 'default.view-permissions',
  order: 350,
  when: (ctx) => isView(ctx) && ctx.capabilities.kind === 'folder' && !ctx.searching && !onComputer(ctx),
  build: () => [[action('folder-permissions', label('folderPermissions', 'Folder permissions…'), { icon: 'permissions' })]],
}

/** Blank-area: selection helpers + current path. */
const viewSelectProvider: FileMenuProvider = {
  id: 'default.view-select',
  order: 300,
  when: isView,
  build: (ctx) => [
    [
      action('select-loaded', label('selectLoaded', 'Select loaded {{count}} items', { count: ctx.loadedCount ?? 0 }), { icon: 'select-all' }),
      ...(!ctx.searching ? [action('select-all', label('selectEntire', 'Select all items in this folder'), { icon: 'select-all' })] : []),
      action('copy-path', label('copyCurrentPath', 'Copy current path'), { icon: 'copy' }),
    ],
  ],
}

export function createDefaultFileMenuRegistry(): FileMenuRegistry {
  const registry = new FileMenuRegistry()
  registry.register(openProvider)
  registry.register(transferProvider)
  registry.register(sendProvider)
  registry.register(clipboardProvider)
  registry.register(organizeProvider)
  registry.register(addToCollectionProvider)
  registry.register(collectionMemberProvider)
  registry.register(jumpToOriginalProvider)
  registry.register(dangerProvider)
  registry.register(mountProvider)
  registry.register(viewCreateProvider)
  registry.register(collectionViewProvider)
  registry.register(viewDisplayProvider)
  registry.register(viewSelectProvider)
  registry.register(viewPermissionsProvider)
  return registry
}

/** Shared registry instance — the file manager's extension point. */
export const fileBrowserMenuRegistry = createDefaultFileMenuRegistry()
