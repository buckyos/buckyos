// Shared settings of the README screenshot scripts. See README.md in this directory.
import { tmpdir } from 'node:os'
import { join } from 'node:path'

export const zone = process.env.BUCKYOS_TEST_ZONE_HOST || 'test.buckyos.io'
export const user = process.env.README_SHOTS_USER || 'emma'
export const workDir = process.env.README_SHOTS_DIR || join(tmpdir(), 'buckyos-readme-shots')
export const framesDir = join(workDir, 'frames')
// App instance of the demo user's Agent; its window on the desktop is `window-<agentApp>`.
export const agentApp = process.env.README_SHOTS_AGENT_APP || `${user}-jarvis.${zone}@${user}`

export function password() {
  const value = process.env.README_SHOTS_PASSWORD
  if (!value) {
    console.error(`Set README_SHOTS_PASSWORD to the password of the demo user "${user}" on ${zone}.`)
    process.exit(2)
  }
  return value
}
