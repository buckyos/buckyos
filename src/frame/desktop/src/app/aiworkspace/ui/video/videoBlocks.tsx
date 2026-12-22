/* The Blocks of smart video editing (notepads/smart-video-editing-todo.md): the board, a story's shots. Loaded when one
 * is shown: a Workspace without videos never carries them. */

import { lazy, Suspense, type ComponentType } from 'react'
import { Clapperboard } from 'lucide-react'
import { BOARD_VIEW, FILM_VIEW, STORY_VIEW } from '@video/studio.ts'
import { aiwsT } from '../../i18n'
import { blockRegistry, type BlockDefinition, type RenderContext } from '../blocks/registry'

const later = (load: () => Promise<{ default: ComponentType<RenderContext> }>) => {
  const Part = lazy(load)
  return function VideoPart(context: RenderContext) {
    return <Suspense fallback={<p role="status">{aiwsT('aiworkspace.video.loading')}</p>}><Part {...context} /></Suspense>
  }
}
const Board = later(() => import('./BoardBlock').then((m) => ({ default: m.BoardBlock })))
const StoryShots = later(() => import('./StoryBlock').then((m) => ({ default: m.StoryBlock })))
const FilmPage = later(() => import('./FilmBlock').then((m) => ({ default: m.FilmBlock })))

const block = (type: string, title: string, Part: ComponentType<RenderContext>, accepts = 'buckyos.table-source'): BlockDefinition => ({
  type, version: 1, get title() { return aiwsT(title) }, accepts: [accepts], allowNoSource: false, defaultSize: { w: 480, h: 720 }, cost: { editor: false, html: false },
  Static: Part, View: Part, Editor: Part, icon: Clapperboard, traits: { flowUntitled: true, flowInsertable: false },
})

let registered = false
export function registerVideoBlocks() {
  if (registered) return
  registered = true
  blockRegistry.register(block(BOARD_VIEW, 'aiworkspace.video.title', Board))
  blockRegistry.register(block(STORY_VIEW, 'aiworkspace.video.story', StoryShots))
  blockRegistry.register(block(FILM_VIEW, 'aiworkspace.video.page', FilmPage, 'buckyos.asset-ref'))
}
