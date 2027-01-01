// Shows, starts or stops the demo user's Agent. Usage: node agent.mjs [status|start|stop]
import { createHash } from 'node:crypto'
import { zone, user, password, agentApp } from './env.mjs'

// Development Zones use a certificate the local machine does not trust.
process.env.NODE_TLS_REJECT_UNAUTHORIZED = '0'

const action = process.argv[2] || 'status'
if (!['status', 'start', 'stop'].includes(action)) throw new Error('Usage: node agent.mjs [status|start|stop]')

async function rpc(method, params, token) {
  const seq = Date.now()
  const response = await fetch(`https://${zone}/kapi/control-panel`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ method, params, sys: token ? [seq, token] : [seq] }),
  })
  const body = await response.json().catch(() => ({ error: `HTTP ${response.status}` }))
  if (body.error) throw new Error(`${method}: ${JSON.stringify(body.error)}`)
  return body.result
}

const sha = (text) => createHash('sha256').update(text, 'utf8').digest('base64')
const nonce = Date.now()
const session = await rpc('auth.login', {
  username: user,
  password: sha(`${sha(`${password()}${user}.buckyos`)}${nonce}`),
  appid: 'control-panel',
  target: { kind: 'system', service_id: 'control-panel' },
  login_nonce: nonce,
})
const token = session.session_token
if (!token) throw new Error('auth.login returned no session_token')

if (action !== 'status') {
  const result = await rpc(`apps.${action}`, { selector: agentApp, idempotency_key: `readme-shots-${action}-${nonce}` }, token)
  console.log(`${action}:`, JSON.stringify(result))
}
const status = await rpc('apps.status', { selector: agentApp }, token)
console.log('status:', JSON.stringify({
  app: status.app_instance_id,
  state: status.deployment?.nodes?.map((node) => node.instance_state),
  healthy: status.deployment?.healthy,
  actions: status.available_actions,
}))
