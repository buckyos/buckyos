/* Block-controls shared by the Desktop canvas (alias `@controls/*`), Deno (the aiws program host, the catalogue build,
 * tests) and Agents: the `tree` layout, node measuring, implicit edges, Markdown outline / OPML conversion and the
 * control catalogue. No DOM, no dependencies (脑图 TODO M1). */

export { CONTROL_KINDS, COMPOSITE, DATA_CONTROLS, TEXT_VIEWS, isControlKind, isDataControl, isTextView, SLOT_PATTERN } from './contract.ts'
export { AUTO, ALL_AUTO, hasAuto, isAuto, isPinned, num, type Axis, type StoredPlacement } from './placement.ts'
export { parseInline, plainText, formatInline, type Run, type RunStyle } from './inline.ts'
export { NodeMeasurer, approxMetrics, typography, runFont, wrapRuns, NODE_PAD, MAX_TEXT_WIDTH, type TextMetrics, type MeasuredNode, type MeasuredLine } from './measure.ts'
export { layoutTree, mindmapConfig, DEFAULT_CONFIG, BOX_PADDING, allIds, type Direction, type EdgeStyle, type Grow, type MindmapConfig, type TreeNode, type LaidNode, type TreeLayout, type Rect } from './tree.ts'
export { edgePath, edgeEnds, edgeStrokes, branchColors, edgeWidth, BRANCH_PALETTE, type EdgeStroke } from './edges.ts'
export { solveControl, solveAny, solveBox, placeControl, type ControlEntity, type ControlSource, type SolveOptions, type SolvedControl, type PlacedNode, type PlacedControl } from './solve.ts'
export { parseMarkdownOutline, formatMarkdownOutline, nodeOperations, mindmapOperations, controlOutline, readerOf, nodeTitle, MAX_TITLE_CHARS, type OutlineNode, type MindmapCreate, type TreeReader, type Op } from './outline.ts'
export { parseOpml, formatOpml, OpmlError } from './opml.ts'
export { solveComposite, compositeOf, templated, dimension, paddingOf, stackedSlots, stackedRegions, projectionLayout, type CompositionProjection, type CompositionMedia, showsTitle, slotAccepts, slotFor, TITLE_BAND, EMPTY_BOX, DEFAULT_SPACING, DEFAULT_PADDING, type Composition, type CompositionSlot, type SlotPlacement } from './composite.ts'
export { CONTROLS, controlDescriptor, controlsCatalog, catalogJson, type ControlDescriptor } from './catalog.ts'
export { projectedId, parseProjectedId, resolveValue, holds, nodeRect, instantiate, project, personStackWidth, PERSON_OVERLAP, type ProjectedView, type Dim, type TemplateBox, type TemplateNode, type Template, type ProjectedNode, type Scope } from './projection.ts'
export { layoutList, insertionAt, layoutColumns, columnDropAt, layoutMonth, monthCell, monthDayAt, layoutTimeGrid, minuteY, timeAt, layoutAgenda, type ListItem, type ColumnSpec, type ColumnItem, type LaidColumn, type ColumnsOptions, type MonthEvent, type MonthOptions, type MonthBar, type MonthMore, type TimedPiece, type TimeGridOptions, type AgendaGroup } from './datalayout.ts'
export { TODO_CONTROL, CALENDAR_CONTROL } from './schedule.ts'
export { MAP_PLACE_DETAIL_SCHEMA, placeDetailConfig, placePresentation, placeAction, type PlaceDetailConfig, type PlaceContext, type PlacePresentation, type PlaceAction, type PlaceActionEvent, type PlaceRow, type Ref as PlaceRecordRef } from './placeDetail.ts'
export { MAP_KIND, MAP_CONTROL, PLACES_BINDING, PLACE_SCHEMA_ID, PLACE_CATEGORIES, OSM_TILE_URL, OSM_ATTRIBUTION, OSM_COPYRIGHT_URL, TILE_SIZE, MIN_ZOOM, MAX_ZOOM, WORLD_CAMERA, PIN_TEMPLATE, PIN_SIZE, TRAVEL_MODES, NAVIGATION_PROVIDERS, DEFAULT_NAVIGATION, GOOGLE_MAPS, isTileTemplate, tileTemplate, tileUrl, toWorld, fromWorld, screenPoint, pointAt, panCamera, zoomCamera, fitCamera, visibleTiles, placeItem, located, dayKey, byOrder, dayGroups, stopText, navigationProvider, navigationLegs, navigateHere, type LatLon, type Camera, type TileSpot, type PlaceItem, type DayGroup, type TravelMode, type NavPlatform, type NavStop, type NavLeg, type NavLegStops, type NavigationProvider } from './map.ts'
export { PDF_FRAME, PDF_FRAME_CONTROL, FRAME_PAGES, FRAME_BANDS, DEFAULT_FRAME_CONFIG, MAX_FRAME_LENGTH, MAX_CUSTOM_MM, pdfFrameConfig, naturalOrientation, naturalSize, frameRatio, frameBox, frameAreas, rescaledWidth, bandOf, solvePdfFrame, pdfFrameOperations, type PdfFrameConfig, type FramePage, type FrameOrientation, type FrameBand } from './pdfframe.ts'
export { STICKY_NOTE_WALL, WALL_CONTROL, solveWall, wallGrid, wallLayout, wallSlots, wallPin, wallSlot } from './stickyNoteWall.ts'
