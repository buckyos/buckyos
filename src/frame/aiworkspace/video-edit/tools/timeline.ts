/* The offline check of TODO A1: a story → its time line and what is wrong with it. Without a file, the three samples
 * of §3.2.
 *
 *   deno run --allow-read src/frame/aiworkspace/video-edit/tools/timeline.ts [story.json]
 */

import { dissolved, first, LENGTHS, longerLook } from '../fixtures/pyramid.ts'
import { manifestDigest, manifestOf, revisionOf } from '../manifest.ts'
import { clock, type Story } from '../model.ts'
import { blocking, problemsOf, timelineOf } from '../timeline.ts'

function show(name: string, story: Story, lengths?: Map<string, number>) {
  const line = timelineOf(story)
  const problems = problemsOf(story, lengths)
  console.log(`${name}: ${clock(line.duration_ms)} (${line.duration_ms} ms), revision ${revisionOf(story)}`)
  story.shots.forEach((s, i) => {
    const at = line.shots[i]
    console.log(`  ${s.id.padEnd(8)} ${clock(s.in_ms)}-${clock(s.out_ms)} -> ${clock(at.start_ms)}-${clock(at.end_ms)}  ${s.title}`)
  })
  for (const t of line.tracks) console.log(`  track ${t.track}: ${clock(t.start_ms)}-${clock(t.end_ms)}`)
  for (const e of line.events) console.log(`  event ${e.event}: ${clock(e.start_ms)}-${clock(e.end_ms)}`)
  for (const p of problems) console.log(`  ! ${p.code}${p.shot ? ` (${p.shot})` : ''}: ${p.message}`)
  if (blocking(problems).length === 0) console.log(`  edit list ${manifestDigest(manifestOf(story, lengths))}`)
}

const [path] = Deno.args
if (path) show(path, JSON.parse(Deno.readTextFileSync(path)) as Story)
else {
  show('first', first(), LENGTHS)
  show('longer look', longerLook(), LENGTHS)
  show('dissolve', dissolved(), LENGTHS)
}
