/* M15: the definitions of a Workspace that a newer version of their package in the caller's library still has. The outline names
 * each definition's package (`provenance_pkg`); the version it was imported at is in its payload, read only for the
 * definitions whose package the library holds. */

import type { BlockDefRead, LibraryPackage } from '../../api/types'
import type { WorkspaceStore } from '../../state/store'
import { controlDefinitions, HOST_MANIFEST_VERSION } from './controls'
import { isNewerVersion } from './semver'

export interface OutdatedDefinition { defId: string; title: string; pkgId: string; from: string; to: string }

/** A package newer than this host reads (Q33): listed with a mark, never imported. */
export function tooNew(pkg: LibraryPackage): boolean {
  return pkg.needs_newer === true || (pkg.manifest_version ?? 0) > HOST_MANIFEST_VERSION
}

export async function outdatedDefinitions(store: WorkspaceStore, library: LibraryPackage[]): Promise<OutdatedDefinition[]> {
  const byPkg = new Map(library.filter((p) => !tooNew(p)).map((p) => [p.pkg_id, p]))
  const defs = controlDefinitions(store.outline.all()).filter((d) => d.provenance_pkg && byPkg.has(d.provenance_pkg))
  const out: OutdatedDefinition[] = []
  for (const d of defs) {
    const pkg = byPkg.get(d.provenance_pkg as string) as LibraryPackage
    if (!pkg.controls.some((c) => c.ident === d.ident)) continue
    let from: string | undefined
    try { from = (await store.session.read<BlockDefRead>(d.entity_id)).content.payload.provenance?.version } catch { continue }
    if (from && isNewerVersion(pkg.version, from)) out.push({ defId: d.entity_id, title: d.title ?? d.def_id ?? d.entity_id, pkgId: pkg.pkg_id, from, to: pkg.version })
  }
  return out
}
