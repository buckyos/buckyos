/* Register the built-in Block-controls and the Blocks they bring (脑图 TODO M1): the mind map control and its text
 * node, the composite host, the to-do, the calendar, the map and the PDF Frame. Called with the Block registrations, once per app lifetime. */

import { blockRegistry } from '../blocks/registry'
import { compositeControl } from './composite/definition'
import { mindmapControl } from './mindmap/definition'
import { mindnodeDefinition } from './mindmap/nodeBlock'
import { controlRegistry } from './registry'
import { todoControl } from './todo/definition'
import { calendarControl } from './calendar/definition'
import { mapControl } from './map/definition'
import { paramsControl } from './schedule/paramsDefinition'
import { stickyNoteWall } from './stickyNoteWall/definition'
import { pdfFrameControl } from './pdfframe/definition'
import { labelDefinition } from '../blocks/labelBlock'

export function registerControls() {
  controlRegistry.register(mindmapControl)
  controlRegistry.register(compositeControl)
  controlRegistry.register(todoControl)
  controlRegistry.register(calendarControl)
  controlRegistry.register(mapControl)
  controlRegistry.register(paramsControl)
  controlRegistry.register(stickyNoteWall)
  controlRegistry.register(pdfFrameControl)
  blockRegistry.register(mindnodeDefinition)
  blockRegistry.register(labelDefinition)
}
