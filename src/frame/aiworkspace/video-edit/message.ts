/* What the Agent is told of a request (notepads/smart-video-editing-todo.md §3.3): the person's words for them to read
 * again, and where the request is. The request itself is the row; this only points to it, so that sending it twice asks
 * for nothing twice. */

import type { JobKind } from './studio.ts'

export const REQUEST_HEADER = '[video_edit request]'

export function requestMessage({ id, workspace, kind, title, words, zh }: { id: string; workspace: string; kind: JobKind; title: string; words: string; zh: boolean }): string {
  const what = zh ? { story: '写一个故事', revise: '改这个故事', film: '生成成片' }[kind] : { story: 'Write a story', revise: 'Change this story', film: 'Make the film' }[kind]
  return [
    `${REQUEST_HEADER} ${id}`,
    `${what}${title ? (zh ? `：${title}` : `: ${title}`) : ''}`, ...(words.trim() ? [zh ? `「${words.trim()}」` : `“${words.trim()}”`] : []),
    '',
    `Create one work session for it: --key video-edit-${id} --cmd-skill video_edit --behavior work_simple --model ${kind === 'film' ? 'llm.chat' : 'llm.write'} --workspace none. Its first command: video_edit take ${id} --workspace ${workspace}`,
    'That command prints what may be used and generated. Pass on no limits of your own.',
  ].join('\n')
}
