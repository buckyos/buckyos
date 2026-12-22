/* The sample of the requirement (notepads/buckyos_智能视频剪辑工作需求.md §4.3 and §5): one story, its local change, and
 * the first one with a dissolve. TODO §3.2 lists what each has to come to. */

import { CUT, DEFAULT_LIMITS, DEFAULT_OUTPUT, type FileRef, type Shot, type Story } from '../model.ts'

const file = (n: number, name: string): FileRef => ({ entity_id: 'vs-raw', member: name, object_id: `cyfile:${String(n).repeat(64)}` })
export const CAR = file(1, '车上.mp4')
export const ARRIVAL = file(2, '到达.mp4')
export const RETURN = file(3, '返程.mp4')
export const MUSIC = file(4, '配乐.m4a')
/** The measured lengths of the three originals. */
export const LENGTHS = new Map([[CAR.object_id, 20_000], [ARRIVAL.object_id, 60_000], [RETURN.object_id, 30_000]])

const shot = (id: string, title: string, source: FileRef, from: number, to: number, text: string, reason: string, more: Partial<Shot> = {}): Shot => ({
  id, title, kind: 'footage', source, in_ms: from * 1000, out_ms: to * 1000, text, reason, join: CUT, sound: { mode: 'keep' }, ...more,
})

export function first(): Story {
  return {
    id: 'pyramid', title: '终于看到了', summary: '给没同行的家人看。先听孩子一路上在问什么，等他站住了，再跟着他的目光看过去。',
    shots: [
      shot('car', '还有多久？', CAR, 6, 10, '车窗外飞过的景色。', '让家里人先听见熟悉的声音。', { sound_note: '“到了没有”' }),
      shot('look', '他先看见了', ARRIVAL, 8, 13, '孩子停下脚步，抬头，回身招手。', '画面在他脸上多停一会儿，先不露出金字塔。', { sound_note: '“快看”' }),
      shot('view', '顺着手指望过去', ARRIVAL, 16, 23, '镜头移到金字塔全景。', '观众这时才知道他刚才为什么停下。', { reveal: false }),
      shot('people', '人有多小，金字塔就有多大', ARRIVAL, 31, 36, '石阶前走过的游客。', '让大家自己看出比例。'),
      shot('back', '一起走回去', RETURN, 12, 21, '一家人的背影慢慢走远。', '结尾回到这趟旅行里的人。', { sound_note: '脚步声' }),
    ],
    tracks: [{ id: 'music', kind: 'music', title: '配乐', file: MUSIC, in_ms: 0, from: { shot: 'view', offset_ms: 0 }, gain_db: -12, fade_in_ms: 500, fade_out_ms: 3000, duration_ms: 25_000 }],
    events: [{ id: 'tour', shot: 'view', offset_ms: 0, target: { entity_id: 'tour' } }],
    output: { ...DEFAULT_OUTPUT }, limits: { ...DEFAULT_LIMITS },
  }
}

const change = (story: Story, id: string, patch: Partial<Shot>): Story => ({ ...story, shots: story.shots.map((s) => (s.id === id ? { ...s, ...patch } : s)) })

/** “最后走路那段短两秒，孩子回头那儿多留两秒。” */
export function longerLook(): Story {
  return change(change(first(), 'look', { out_ms: 15_000 }), 'back', { in_ms: 14_000 })
}

/** One second of dissolve between the look and the view. */
export function dissolved(): Story {
  return change(first(), 'view', { join: { type: 'dissolve', ms: 1000 } })
}
