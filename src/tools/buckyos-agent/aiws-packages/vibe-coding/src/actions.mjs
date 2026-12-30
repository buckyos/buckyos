const github = (name, max_calls = 1) => ({ id: 'github.' + name, resource: 'github', version: 1, max_calls })
const tool = (resource = 'dev', max_calls = 1) => ({ id: 'external.run', resource, version: 1, max_calls })

export const commands = {
  status: [github('status', 50)],
  sync: [github('issues', 100)],
  scan: [github('pulls', 50), github('pull', 100)],
  project: [tool()],
  lifecycle: [tool()],
  read: [tool()],
  split: [tool()],
  start: [tool('dev', 40)],
  step: [tool('dev', 2)],
  verify: [tool()],
  deliver: [github('status', 41), tool('publish', 40), github('issue', 2), tool('proposal', 40)],
  audit: [github('pull'), tool()],
  back: [github('pull'), github('review')],
  test: [github('candidate'), { id: 'file.copy', resource: 'candidate', version: 1, max_calls: 1 }, tool('box')],
}
