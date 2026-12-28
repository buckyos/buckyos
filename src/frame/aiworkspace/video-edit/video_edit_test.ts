// deno test src/frame/aiworkspace/video-edit
import { ARRIVAL, CAR, dissolved, first, LENGTHS, longerLook } from './fixtures/pyramid.ts'
import * as analysis from './analysis.ts'
import { differences, editShots, looseEnds, mergeStory, moveShot, newStretches, numbersFor, subtract, writeStory } from './edits.ts'
import { manifestDigest, manifestOf, manifestText, missingOf, montageInput, parseManifest, revisionOf, EditRefused, fileName } from './manifest.ts'
import { clock, isPhoto, parseClock, sizeOf, type Shot, type Story } from './model.ts'
import { asList, inOrder, shotOf, shotValues, storyOf, STORIES, type Op, type Row } from './studio.ts'
import { blocking, eventsAt, problemsOf, timelineOf } from './timeline.ts'

function equal(got: unknown, want: unknown, what = '') {
  const [a, b] = [JSON.stringify(got), JSON.stringify(want)]
  if (a !== b) throw new Error(`${what}\n got ${a}\nwant ${b}`)
}
const codes = (s: Story, lengths = LENGTHS) => problemsOf(s, lengths).map((p) => [p.code, p.shot ?? p.track ?? p.event ?? ''])
const times = (s: Story) => timelineOf(s).shots.map((p) => [p.start_ms / 1000, p.end_ms / 1000])
const patched = (s: Story, id: string, patch: Partial<Shot>) => editShots(s, { [id]: patch })

Deno.test('the three samples of the requirement', () => {
  equal(times(first()), [[0, 4], [4, 9], [9, 16], [16, 21], [21, 30]])
  equal(times(longerLook()), [[0, 4], [4, 11], [11, 18], [18, 23], [23, 30]])
  equal(times(dissolved()), [[0, 4], [4, 9], [8, 15], [15, 20], [20, 29]])
  for (const [story, at, end] of [[first(), 9000, 30_000], [longerLook(), 11_000, 30_000], [dissolved(), 8000, 29_000]] as const) {
    const line = timelineOf(story)
    equal([line.duration_ms, line.tracks[0], line.events[0].start_ms], [end, { track: 'music', start_ms: at, end_ms: end }, at])
    equal(blocking(problemsOf(story, LENGTHS)), [])
  }
})

Deno.test('what cannot be cut is said of the shot it is about', () => {
  const s = first()
  equal(codes(patched(s, 'look', { out_ms: 8000 })), [['empty_range', 'look']])
  equal(codes(patched(s, 'look', { in_ms: -1 })), [['bad_time', 'look']])
  equal(codes(patched(s, 'back', { in_ms: 22_000, out_ms: 31_000 })), [['beyond_source', 'back']])
  equal(codes(patched(s, 'view', { join: { type: 'dissolve', ms: 6000 } })), [['join_too_long', 'look']])
  equal(codes(patched(s, 'car', { join: { type: 'dissolve', ms: 500 } })), [['first_dissolve', 'car']])
  // the view is where the film first shows it: nothing may let it through before
  equal(codes(patched(s, 'view', { reveal: true, join: { type: 'dissolve', ms: 1000 } })), [['reveals_early', 'view']])
  equal(codes(patched(s, 'view', { reveal: true, join: { type: 'fade_black', ms: 1000 } })), [])
  equal(codes({ ...s, shots: [] }).map((c) => c[0]), ['no_shots', 'anchor_missing', 'anchor_missing'])
})

Deno.test('music and events hang on their shot and are never moved to another', () => {
  const gone = editShots(first(), { view: null })
  equal(codes(gone), [['anchor_missing', 'music'], ['anchor_missing', 'tour']])
  equal([looseEnds(gone).tracks.map((t) => t.id), looseEnds(gone).events.map((e) => e.id)], [['music'], ['tour']])
  const late = { ...first(), events: [{ id: 'late', shot: 'view', offset_ms: 7000, target: { entity_id: 'x' } }] }
  equal(codes(late), [['anchor_outside', 'late']])
  // longer than its file, the music is reported and the film can still be made
  const short = { ...first(), tracks: [{ ...first().tracks[0], duration_ms: 12_000 }] }
  equal([codes(short), blocking(problemsOf(short, LENGTHS))], [[['track_short', 'music']], []])
})

Deno.test('music steps back where its shot has to be heard, wherever the shot goes', () => {
  const quiet = [{ shot: 'view', offset_ms: 1000, length_ms: 2000, gain_db: -15 }, { shot: 'back', offset_ms: 6000, gain_db: -60 }, { shot: 'car', offset_ms: 0, gain_db: -15 }]
  const s: Story = { ...first(), tracks: [{ ...first().tracks[0], quiet }] }
  equal(codes(s), [])
  // before the music there is nothing to lower
  equal(timelineOf(s).tracks[0].quiet, [{ start_ms: 10_000, end_ms: 12_000, gain_db: -15 }, { start_ms: 27_000, end_ms: 30_000, gain_db: -60 }])
  const m = manifestOf(s, LENGTHS)
  equal(montageInput(m).tracks[0].quiet, timelineOf(s).tracks[0].quiet)
  // two seconds more before it: it moves along; its shot gone: so is the quiet place
  equal(timelineOf(patched(s, 'look', { out_ms: s.shots[1].out_ms + 2000 })).tracks[0].quiet?.map((q) => q.start_ms), [12_000, 29_000])
  equal(timelineOf(editShots(s, { back: null })).tracks[0].quiet?.length, 1)
  equal(codes({ ...s, tracks: [{ ...s.tracks[0], quiet: [{ shot: 'view', offset_ms: 0, gain_db: 6 }] }] }), [['bad_quiet', 'music']])
})

Deno.test('music that has to be made is told its length and its moments from its own beginning', () => {
  const generate = { prompt: 'warm', instrumental: true, turns: [{ shot: 'people', offset_ms: 500, change: 'lift' as const }, { shot: 'view', offset_ms: 0, change: 'enter' as const }, { shot: 'car', offset_ms: 0, change: 'open' as const }, { shot: 'gone', offset_ms: 9500, change: 'open' as const }] }
  const s: Story = { ...first(), limits: { ...first().limits, music_generation: true }, tracks: [{ ...first().tracks[0], file: undefined, in_ms: 0, generate, quiet: [{ shot: 'back', offset_ms: 6000, gain_db: -20 }] }] }
  const brief = { duration_ms: 21_000, turns: [{ at_ms: 0, change: 'enter' }, { at_ms: 7500, change: 'lift' }], quiet: [{ from_ms: 18_000, to_ms: 21_000 }] }
  const m = manifestOf(s, LENGTHS)
  equal([m.tracks[0].source, m.tracks[0].brief], [null, brief])
  // entered two seconds into the file, the file has to be two seconds longer
  equal(manifestOf({ ...s, tracks: [{ ...s.tracks[0], in_ms: 2000 }] }, LENGTHS).tracks[0].brief, { duration_ms: 23_000, turns: [{ at_ms: 2000, change: 'enter' }, { at_ms: 9500, change: 'lift' }], quiet: [{ from_ms: 20_000, to_ms: 23_000 }] })
  // once it is there nothing is asked for
  const file = { entity_id: 'vs-made', member: 'music.wav', object_id: 'cyfile:music' }
  const made = manifestOf({ ...s, tracks: [{ ...s.tracks[0], made: { file, duration_ms: 21_000, key: 'k' } }] }, LENGTHS)
  equal([missingOf(made).tracks.length, made.tracks[0].brief, made.tracks[0].made?.key], [0, undefined, 'k'])
})

Deno.test('in a dissolve the scene coming in answers first', () => {
  const s = { ...dissolved(), events: [{ id: 'boy', shot: 'look', offset_ms: 0, target: { entity_id: 'a' } }, { id: 'pyramid', shot: 'view', offset_ms: 0, target: { entity_id: 'b' } }] }
  const { events } = timelineOf(s)
  equal([7999, 8000, 8999, 9000, 15_000].map((t) => eventsAt(events, t).map((e) => e.event)), [['boy'], ['pyramid', 'boy'], ['pyramid', 'boy'], ['pyramid'], []])
})

Deno.test('nothing is generated where only footage is allowed', () => {
  const bridge = (s: Story): Story => ({ ...s, shots: [...s.shots.slice(0, 1), { id: 'bridge', title: '下车', kind: 'generated', in_ms: 0, out_ms: 5000, text: '', reason: '', join: { type: 'cut', ms: 0 }, sound: { mode: 'mute' }, generate: { prompt: 'x', duration_ms: 5000, purpose: 'missing' } }, ...s.shots.slice(1)] })
  equal(codes(bridge(first())), [['footage_only', 'bridge']])
  let refused: unknown
  try { manifestOf(bridge(first()), LENGTHS) } catch (e) { refused = e }
  equal(refused instanceof EditRefused && refused.problems[0].code, 'footage_only')
  const open = bridge({ ...first(), limits: { footage_only: false, local_only: false, music_generation: false } })
  const m = manifestOf(open, LENGTHS)
  equal([missingOf(m).shots.map((s) => s.id), m.timeline.duration_ms], [['bridge'], 35_000])
  equal(montageInput(m, new Map([['bridge', 'cyfile:made']])).shots[1].source, 'g5')
  const music = { ...first(), tracks: [{ ...first().tracks[0], file: undefined, generate: { prompt: 'warm', instrumental: true } }] }
  equal(codes(music), [['music_not_allowed', 'music']])
})

Deno.test('an edit list is exactly the story it was made from', () => {
  const m = manifestOf(first(), LENGTHS)
  equal(parseManifest(manifestText(m)), JSON.parse(manifestText(m)))
  equal([m.output.width, m.output.height, m.sources.length], [1080, 1920, 4])
  // the same original used twice is one source, two files of one name are two
  const twin = { ...ARRIVAL, entity_id: 'day2', object_id: 'cyfile:other' }
  equal(manifestOf(patched(first(), 'people', { source: twin }), new Map(LENGTHS).set('cyfile:other', 60_000)).sources.map((s) => s.file.member), ['车上.mp4', '到达.mp4', '到达.mp4', '返程.mp4', '配乐.m4a'])
  // two shots of one length exchanged make another film
  const swap = moveShot(first(), 'people', -2)
  equal(timelineOf(swap).duration_ms, 30_000)
  if (revisionOf(swap) === revisionOf(first()) || manifestDigest(manifestOf(swap, LENGTHS)) === manifestDigest(m)) throw new Error('the order is part of the revision')
  const input = montageInput(m)
  equal(input.tracks[0], { id: 'music', kind: 'music', source: 's4', in_ms: 0, start_ms: 9000, end_ms: 30_000, gain_db: -12, fade_in_ms: 500, fade_out_ms: 3000 })
  equal([input.name, fileName('a/b:c?'), fileName('...')], ['终于看到了.mp4', 'a b c.mp4', 'film.mp4'])
  equal(sizeOf({ shape: 'landscape', height: 1080, fps: 30, fade_out_ms: 0 }), { width: 1920, height: 1080 })
})

const rowsOf = (s: Story): Row[] => s.shots.map((shot, i) => ({ record_id: shot.id, values: JSON.parse(JSON.stringify(shotValues(shot, (i + 1) * 1000))), revs: {}, rev: 1 }))
const rowOf = (s: Story): Row => ({ record_id: s.id, values: JSON.parse(JSON.stringify({ title: s.title, summary: s.summary, tracks: asList(s.tracks), events: asList(s.events), output: s.output, limits: s.limits })), revs: {} })

Deno.test('a story is the same after it was stored, whatever order the rows come in', () => {
  const s = first()
  const back = storyOf(rowOf(s), rowsOf(s).reverse())
  equal(revisionOf(back), revisionOf(s))
  equal(shotOf(rowsOf(dissolved())[2]).join, { type: 'dissolve', ms: 1000 })
})

Deno.test('a photograph is looked at once and held for as long as its shot needs', () => {
  equal(['a.jpg', 'b.JPEG', 'c.png', 'd.WebP', 'e.mov', 'f.svg', 'g.png.mp4'].map((n) => isPhoto(n)), [true, true, true, true, false, false, false])
  equal([isPhoto('scan', 'image/png; charset=binary'), isPhoto('scan.JPG', 'application/octet-stream'), isPhoto('video.jpg', 'video/mp4')], [true, true, false])
  const source = { ...CAR, member: '合影.jpg' }
  const frame = { index: 0, time_ms: 0, reason: 'photo', image_obj_id: 'preview' }
  const prompt = analysis.question([frame], [], 'zh', 'close', 'absent')
  equal('text' in prompt[0] && prompt[0].text.includes('photograph'), true)
  equal(analysis.readAnswer(JSON.stringify({ clips: [{ first: 0, last: 0, key: 0, text: '合影', certainty: 'seen' }] }), [frame], 3000)?.clips[0].certainty, 'seen')
  const s = patched(first(), 'car', { source, photo: true, in_ms: 0, out_ms: 24000, motion: 'zoom_in', sound: { mode: 'mute' }, captions: [{ text: '出发前的合影', start_ms: 500, end_ms: 3000 }] })
  equal(codes(s), [])
  equal(newStretches(first(), s), [])
  equal(codes(patched(s, 'car', { sound: { mode: 'keep' } })), [['bad_photo', 'car']])
  equal(codes(patched(s, 'car', { in_ms: 10 })), [['bad_photo', 'car']])
  const back = storyOf(rowOf(s), rowsOf(s))
  equal(revisionOf(back), revisionOf(s))
  const rows = rowsOf(s)
  const join = rows[0].values.join as Record<string, unknown>
  rows[0].values.join = { captions: join.captions, motion: 'zoom_in', ms: 0, type: 'cut' }
  equal(writeStory(rowOf(s), rows, 't', back), [])
  rows[0].values.join = { ms: 0, type: 'cut', captions: [null] }
  equal(codes(storyOf(rowOf(s), rows)), [['bad_caption', 'car']])
  const manifest = manifestOf(back, LENGTHS)
  equal(missingOf(manifest), { shots: [], tracks: [] })
  equal(manifest.sources[0].file, source)
  const shot = montageInput(parseManifest(manifestText(manifest))).shots[0]
  equal([shot.photo, shot.motion, shot.captions, shot.in_ms, shot.out_ms, shot.sound.mode], [true, 'zoom_in', s.shots[0].captions, 0, 24000, 'mute'])
  equal(shot.join, { ms: 0, type: 'cut' })
})

Deno.test('wipes and slides overlap like a dissolve and cannot open the film or spoil a reveal', () => {
  for (const type of ['wipe_left', 'wipe_right', 'slide_left', 'slide_right'] as const) {
    const join = { type, ms: 1000 }
    const s = patched(first(), 'view', { join, motion: 'pan_right' })
    equal(timelineOf(s), timelineOf(dissolved()))
    equal(montageInput(manifestOf(s)).shots[2].join, join)
    equal(codes(patched(s, 'view', { reveal: true })), [['reveals_early', 'view']])
    equal(codes(patched(first(), 'car', { join })), [['first_dissolve', 'car']])
    equal(codes(patched(s, 'look', { join: { type, ms: 4500 } })), [['join_too_long', 'car'], ['join_too_long', 'look']])
    equal(moveShot(s, 'view', -2).shots[0].join.type, 'cut')
    equal(editShots(s, { car: null, look: null }).shots[0].join.type, 'cut')
  }
})

Deno.test('caption times follow each shot, with one readable line at a time even during a transition', () => {
  const cue = { text: '看那边！', start_ms: 0, end_ms: 2000 }
  const s = patched(dissolved(), 'view', { captions: [cue] })
  equal(codes(patched(s, 'look', { captions: [{ ...cue, start_ms: 3000, end_ms: 4000 }] })), [])
  equal(codes(patched(s, 'look', { captions: [{ ...cue, start_ms: 3000, end_ms: 4001 }] })), [['caption_overlap', 'view']])
  equal(codes(patched(s, 'view', { captions: [cue, cue] })), [['caption_overlap', 'view']])
  for (const change of [{ text: ' ' }, { text: 'a\nb' }, { text: '字'.repeat(121) }, { start_ms: -1 }, { start_ms: 2000 }, { end_ms: 7001 }, { end_ms: 5 }]) {
    equal(codes(patched(s, 'view', { captions: [{ ...cue, ...change }] })), [['bad_caption', 'view']])
  }
  equal(codes(patched(s, 'view', { captions: Array(17).fill(cue) })), [['bad_caption', 'view']])
  equal(codes(patched(s, 'view', { motion: 'other' as Shot['motion'] })), [['bad_motion', 'view']])
  const moved = patched(dissolved(), 'view', { motion: 'zoom_out' })
  const combined = mergeStory(dissolved(), moved, s)
  equal(combined.conflicts, [])
  equal(differences(dissolved(), combined.story).map((d) => d.keys), [['motion', 'captions']])
  equal(revisionOf(storyOf(rowOf(s), rowsOf(s))) === revisionOf(dissolved()), false)
  const snapshot = manifestOf(combined.story)
  cue.text = '修改'
  equal(montageInput(snapshot).shots[2].captions?.[0].text, '看那边！')
})

const written = (ops: Op[]) => ops.flatMap((o) => (o.values as { record_id: string; field_id: string }[] | undefined ?? o.records as { record_id: string }[] | undefined ?? []).map((v) => `${o.op.split('.')[1]} ${o.source_id === STORIES ? 'story' : 'shots'} ${v.record_id}${'field_id' in v ? '.' + v.field_id : ''}`))

Deno.test('a local change writes the two ends that moved and nothing else', () => {
  equal(written(writeStory(rowOf(first()), rowsOf(first()), 't', longerLook())), ['set_values shots look.out_ms', 'set_values shots back.in_ms'])
  equal(differences(first(), longerLook()).map((d) => [d.shot, d.keys, d.before, d.after]), [['look', ['out_ms'], { out_ms: 13_000 }, { out_ms: 15_000 }], ['back', ['in_ms'], { in_ms: 12_000 }, { in_ms: 14_000 }]])
  equal(newStretches(first(), longerLook()).map((n) => [n.file.member, n.from_ms, n.to_ms]), [['到达.mp4', 13_000, 15_000]])
  equal(written(writeStory(rowOf(first()), rowsOf(first()), 't', moveShot(first(), 'people', -2))), ['set_values shots people.order'])
  equal(written(writeStory(rowOf(first()), rowsOf(first()), 't', { ...first(), title: '看到了' })), ['set_values story pyramid.title'])
  equal(written(writeStory(rowOf(first()), rowsOf(first()), 't', editShots(first(), { people: null }))), ['delete_records shots people'])
})

Deno.test('numbers of an order stay but for what moved', () => {
  const rows = ['a', 'b', 'c', 'd'].map((id, i): Row => ({ record_id: id, values: { order: (i + 1) * 1000 }, revs: {} }))
  equal([...numbersFor(['d', 'a', 'b', 'c'], rows)], [['d', 0], ['a', 1000], ['b', 2000], ['c', 3000]])
  equal([...numbersFor(['a', 'x', 'y', 'b', 'c', 'd'], rows)].map(([id, n]) => [id, Math.round(n)]), [['a', 1000], ['x', 1333], ['y', 1667], ['b', 2000], ['c', 3000], ['d', 4000]])
  const tight = [{ record_id: 'a', values: { order: 1 }, revs: {} }, { record_id: 'b', values: { order: 1 + 1e-7 }, revs: {} }]
  equal([...numbersFor(['a', 'x', 'b'], tight)], [['a', 1000], ['x', 2000], ['b', 3000]])
  equal(inOrder([{ record_id: 'z', values: { order: 5 }, revs: {} }, { record_id: 'b', values: {}, revs: {} }, { record_id: 'a', values: { order: 5 }, revs: {} }]).map((r) => r.record_id), ['a', 'z', 'b'])
})

Deno.test('a proposal is laid over what the person changed meanwhile', () => {
  const base = first()
  // the person renamed a shot and shortened the way back while the Agent made the look longer
  const theirs = editShots(base, { car: { title: '到了没有' }, back: { in_ms: 13_000 } })
  const clean = mergeStory(base, patched(base, 'look', { out_ms: 15_000 }), theirs)
  equal([clean.conflicts, clean.story.shots.map((s) => [s.title, s.out_ms - s.in_ms])], [[], [['到了没有', 4000], ['他先看见了', 7000], ['顺着手指望过去', 7000], ['人有多小，金字塔就有多大', 5000], ['一起走回去', 8000]]])
  // both cut the same end: it stays as the person has it, and both are shown
  const clash = mergeStory(base, longerLook(), theirs)
  equal(clash.conflicts.map((c) => [c.shot, c.key, c.base, c.mine, c.theirs]), [['back', 'in_ms', 12_000, 14_000, 13_000]])
  equal([clash.story.shots[1].out_ms, clash.story.shots[4].in_ms], [15_000, 13_000])
  // one side moves a shot, the other takes one out and puts one in
  const added: Story = { ...editShots(base, { people: null }), shots: [...editShots(base, { people: null }).shots, { ...base.shots[0], id: 'last' }] }
  equal(mergeStory(base, moveShot(base, 'back', -4), added).story.shots.map((s) => s.id), ['back', 'last', 'car', 'look', 'view'])
  equal(mergeStory(base, patched(base, 'people', { in_ms: 32_000 }), added).conflicts.map((c) => [c.shot, c.key]), [['people', 'deleted']])
})

Deno.test('a blend has shots of its own', () => {
  const blend = { ...first(), id: 'c', shots: [first().shots[0], longerLook().shots[1]].map((s, i) => ({ ...s, id: `c${i}` })) }
  equal(differences(first(), blend).filter((d) => d.change === 'added').map((d) => d.shot), ['c0', 'c1'])
  equal(revisionOf(first()), revisionOf(first()))
})

Deno.test('clocks', () => {
  equal([0, 8100, 62_500, 3_600_000].map(clock), ['0:00', '0:08.1', '1:02.5', '1:00:00'])
  equal(['0:08.1', '1:02.5', '62.5', '1:00:00', '250ms', 'x', '1:2:3:4'].map(parseClock), [8100, 62_500, 62_500, 3_600_000, 250, null, null])
})

// ---- what was found in the originals

const frame = (index: number, time_ms: number): analysis.Frame => ({ index, time_ms, reason: 'cover', image_obj_id: `cyfile:${index}` })
const still = (at_ms: number) => ({ file: { entity_id: 'vs-stills', member: `${at_ms}.jpg`, object_id: `cyfile:s${at_ms}` }, at_ms })
const clip = (id: string, level: string, in_ms: number, out_ms: number, stills: number[] = []): Row => ({ record_id: id, values: { object: ARRIVAL.object_id, kind: 'shot', level, in_ms, out_ms, text: id, stills: asList(stills.map(still)) }, revs: {} })
const line = (id: string, in_ms: number, out_ms: number, precision = 'phrase'): Row => ({ record_id: id, values: { object: ARRIVAL.object_id, kind: 'line', level: 'survey', in_ms, out_ms, text: id, precision }, revs: {} })

Deno.test('an answer counts only for stills that were shown', () => {
  const frames = [1000, 3000, 5000, 8100, 8600, 11_000].map((t, i) => frame(i + 3, t))
  const answer = JSON.stringify({ clips: [
    { first: 3, last: 5, key: 4, text: '小路', certainty: 'seen' }, { first: 6, last: 7, key: 99, text: '回头招手', certainty: 'seen' },
    { first: 8, last: 8, key: 8, text: '跑开', certainty: 'seen' }, { first: 1, last: 5, key: 4, text: '没给看过', certainty: 'seen' }, { first: 5, last: 4, key: 4, text: '倒着', certainty: 'seen' }, { first: 3, last: 3, key: 3, text: ' ', certainty: 'seen' }] })
  const read = analysis.readAnswer(answer, frames, 12_000)!
  equal(read.dropped, 3)
  equal(read.clips.map((c) => [c.in_ms, c.out_ms, c.certainty, c.key.time_ms]), [[1000, 6550, 'seen', 3000], [8100, 9800, 'seen', 8100], [11_000, 12_000, 'inferred', 11_000]])
  equal(analysis.readAnswer('no', frames, 1), null)
})

Deno.test('a long video is asked about in parts that share a still', () => {
  const frames = Array.from({ length: 100 }, (_, i) => frame(i, i * 1000))
  const asked = analysis.parts(frames, 40)
  equal(asked.map((p) => [p[0].index, p.at(-1)!.index]), [[0, 39], [39, 78], [78, 99]])
  equal(analysis.parts(frames.slice(0, 40), 40).length, 1)
  const c = (in_ms: number, out_ms: number): analysis.Clip => ({ in_ms, out_ms, text: `${in_ms}`, certainty: 'seen', key: frame(0, in_ms) })
  equal(analysis.joinParts([[c(0, 5000), c(5000, 10_000)], [c(9000, 12_000), c(12_000, 15_000)]]).map((x) => [x.in_ms, x.out_ms]), [[0, 5000], [5000, 9000], [9000, 12_000], [12_000, 15_000]])
})

Deno.test('only what was not looked at yet is looked at, and a survey is no close look', () => {
  const row = (level: string, from_ms: number, to_ms: number, rules = 'r', object = ARRIVAL.object_id): Row => ({ record_id: `${level}${from_ms}`, values: { object, level, rules, covered: { list: [{ from_ms, to_ms }] } }, revs: {} })
  const rows = [row('survey', 0, 60_000), row('close', 7000, 14_000), row('close', 13_500, 20_000), row('close', 30_000, 40_000, 'old')]
  equal(analysis.coveredBy(rows, ARRIVAL.object_id, 'close', 'r'), [{ from_ms: 7000, to_ms: 20_000 }])
  equal(analysis.missing({ from_ms: 6000, to_ms: 22_000 }, analysis.coveredBy(rows, ARRIVAL.object_id, 'close', 'r')), [{ from_ms: 6000, to_ms: 7000 }, { from_ms: 20_000, to_ms: 22_000 }])
  equal(analysis.coveredBy(rows, CAR.object_id, 'survey'), [])
  // the same file name with other bytes is another original
  equal(analysis.coveredBy([row('survey', 0, 60_000, 'r', 'cyfile:new')], ARRIVAL.object_id, 'survey'), [])
  equal(subtract([0, 10], [[2, 3], [5, 20]]), [[0, 2], [3, 5]])
  equal(analysis.analysisId('o', 'close', 'r', []) === analysis.analysisId('o', 'close', 'r2', []), false)
})

Deno.test('a close look stands for the survey where it was taken', () => {
  const rows = [clip('far', 'survey', 0, 7000, [3000]), clip('look', 'survey', 7000, 14_000, [9000]), clip('turns', 'close', 7000, 10_000, [8100, 8600]), clip('waves', 'close', 10_000, 14_000, [12_000]), line('快看', 8100, 8600)]
  equal(analysis.findings(rows, ARRIVAL.object_id).map((f) => f.id), ['far', 'turns', '快看', 'waves'])
  equal(analysis.findings(rows, ARRIVAL.object_id, { from_ms: 0, to_ms: 7000 }).map((f) => f.id), ['far'])
})

Deno.test('a cut through a line is noticed when its times are the recogniser’s own', () => {
  const rows = [line('快看', 8100, 8600), line('整段', 0, 60_000, 'segment')]
  equal(analysis.cutLines(rows, ARRIVAL.object_id, 8300, 13_000).map((f) => f.id), ['快看'])
  equal(analysis.cutLines(rows, ARRIVAL.object_id, 8000, 13_000), [])
})
