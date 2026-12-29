import { taskName } from './task.mjs'
import { validRef, validSha } from './workflow.mjs'

export function legacyTask(record_id, r, siblings, hook) {
  const repo = siblings.find((item) => item.alias === r.repo)
  if (!repo || !validRef(repo.base) || !validRef(r.branch) || !validSha(r.base) || (r.head && !validSha(r.head)))
    throw Error('Check the original repository and branch for ' + record_id)
  const task = taskName({ 任务英文名: r.task_name, 仓库: r.repo, 分支: r.branch })
  const directory = 'tasks/' + task + '/' + repo.alias
  const list = [{ name: repo.alias, repo: repo.path, base: repo.base, branch: r.branch, sha: r.base, role: 'write', ...(r.head ? { head: r.head } : {}) }]
  const project = { legacy: true, version: 'legacy', worktree: record_id, originalTask: task, primary: repo.alias, entry: r.base,
    directory, device: r.device || '', hook: hook || '', siblings, repos: list }
  return project
}
