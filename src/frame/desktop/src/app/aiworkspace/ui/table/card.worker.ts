import { validateCardNode, type CardArtifact, type CardInput, type CardNode } from '@controls/cardRenderer'
import { compileProgram } from './cardRuntime'

export type CardRequest = { source: string; artifact?: CardArtifact; preview: boolean; roles: string[]; inputs: string[] }
export type CardResult = { node: CardNode } | { error: string }

const message = (e: unknown) => (e instanceof Error ? e.message : String(e)).slice(0, 512)

async function prepare(source: string, artifact?: CardArtifact) {
  const hash = crypto.subtle && await crypto.subtle.digest('SHA-256', new TextEncoder().encode(source))
  const sourceHash = hash && Array.from(new Uint8Array(hash), b => b.toString(16).padStart(2, '0')).join('')
  if (!artifact || !sourceHash || artifact.sourceHash !== sourceHash) {
    const { buildProgram } = await import('./cardProgram')
    artifact = { version: 1, sourceHash, ops: buildProgram(source) }
  }
  return { source, render: compileProgram(artifact.ops), artifact: sourceHash ? artifact : undefined }
}

let compiled: Awaited<ReturnType<typeof prepare>> | undefined

self.onmessage = async ({ data }: MessageEvent<CardRequest>) => {
  const { source, roles, inputs } = data
  try {
    if (compiled?.source !== source) compiled = await prepare(source, data.artifact)
    const { render } = compiled
    const results = inputs.map((input): CardResult => {
      try {
        if (!input || input.length > 65536) throw new Error('render.jsx · input too large')
        const node = render(JSON.parse(input) as CardInput)
        return { node: validateCardNode(node, roles) }
      } catch (e) { return { error: message(e) } }
    })
    self.postMessage({ results, artifact: data.preview ? compiled.artifact : undefined })
  } catch (e) { self.postMessage({ error: message(e) }) }
}
self.postMessage({ ready: true })
