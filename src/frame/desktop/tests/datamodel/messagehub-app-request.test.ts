/// <reference types="vite/client" />
import { buckyos } from 'buckyos'
import { MessageHubApiStore } from '../../src/app/messagehub/api/store.ts'
import { appRequest } from '../../src/app/messagehub/datamodel/sessionApi.ts'

const owner = 'did:bns:me'
const agent = 'did:bns:jarvis'
const app = 'game'
const request = { appId: app, sessionId: 'match', requestId: 'move' }
const accepted = { request_id: 'move', status: 'accepted', message_id: 'mobjchat:1' }

function equal(actual: unknown, expected: unknown) {
  if (JSON.stringify(actual) !== JSON.stringify(expected)) throw Error(`Expected ${JSON.stringify(expected)}, received ${JSON.stringify(actual)}`)
}

Deno.test('only a verified app receipt can lead to a read of the Agent turn by message id', async () => {
  const saved = { getCurrentIdentity: buckyos.getCurrentIdentity, getAccountInfo: buckyos.getAccountInfo, getServiceRpcClient: buckyos.getServiceRpcClient }
  const calls: Array<[string, Record<string, unknown>]> = []
  let response: unknown = accepted
  let status = 'pending'
  buckyos.getCurrentIdentity = async () => ({ kind: 'anonymous' })
  buckyos.getAccountInfo = async () => ({ user_id: 'me', user_name: 'Me', session_token: 'test-only' })
  buckyos.getServiceRpcClient = (() => ({
    call: async (method: string, input: Record<string, unknown>) => {
      if (method === 'user.get') return { local_profile: { did: owner } }
      if (method === 'agent.list') return { agents: [{ agent_did: agent, agent_id: 'jarvis' }] }
      if (method === 'contact.list_contacts' || method === 'group.list_by_member') return []
      if (method === 'msg.list_sessions') return { items: [] }
      calls.push([method, input])
      if (method === 'msg.open_app_session') return {
        session: { owner, session_id: 'match', registered: true, lifecycle: 'active', peer_did: agent, binding: { kind: 'native', targetDid: agent }, created_at_ms: 1, updated_at_ms: 1 },
        created: true,
      }
      if (method === 'msg.send_app_request' || method === 'msg.get_app_request') {
        if (response instanceof Error) throw response
        return response
      }
      if (method === 'ui.message_status') {
        if (status === 'offline') throw Error('agent unavailable')
        return { status, private: 'never returned' }
      }
      throw Error(`Unexpected RPC ${method}`)
    },
  })) as unknown as typeof buckyos.getServiceRpcClient
  try {
    const store = new MessageHubApiStore()
    await store.initialize()
    const context = store.defaultContext()
    const target = { agentDid: agent, conversationKey: 'round', title: 'Title', memoryMode: 'no_write' as const }
    equal(await store.openAppSession(context, app, target), { sessionId: 'match', created: true })
    equal(calls.pop(), ['msg.open_app_session', { owner, app_id: app, peer_did: agent, title: 'Title', conversation_key: 'round', memory_mode: 'no_write' }])
    const message = { text: 'Black A1', attachments: ['file:abc'] }
    equal((await appRequest(owner, { ...request, message })).messageId, accepted.message_id)
    const key = { owner, session_id: 'match', app_id: app, request_id: 'move' }
    equal(calls.pop(), ['msg.send_app_request', { ...key, ...message }])
    for (const next of ['pending', 'running', 'waiting_user', 'completed', 'failed', 'offline']) {
      status = next
      const receipt = await store.appRequest(context, request)
      equal(receipt.status, next === 'pending' || next === 'offline' ? 'accepted' : next)
      equal(receipt.error, next === 'failed' ? 'execution_failed' : undefined)
      equal('private' in receipt, false)
      equal(calls.splice(0), [
        ['msg.get_app_request', key],
        ['ui.message_status', { peer_did: owner, session_id: 'match', msg_id: accepted.message_id }],
      ])
    }
    for (const [wire, expected] of [
      [{ request_id: 'move', status: 'not_found' }, ['not_found', undefined]],
      [{ ...accepted, status: 'failed', error: 'delivery_failed', retryable: false }, ['failed', 'delivery_failed']],
      [{ error: 'denied', retryable: false }, ['failed', 'denied']],
      [{ ...accepted, request_id: 'different' }, ['unknown', 'unavailable']],
      [new Error('network timeout'), ['unknown', 'unavailable']],
    ] as const) {
      response = wire
      const receipt = await store.appRequest(context, request)
      equal([receipt.status, receipt.error], expected)
      equal(calls.splice(0), [['msg.get_app_request', key]])
    }
  } finally {
    Object.assign(buckyos, saved)
  }
})
