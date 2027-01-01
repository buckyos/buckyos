// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Json = any

export interface Machine { runtime_id: string; name: string; os: 'linux' | 'macos' | 'windows'; default?: boolean }
export interface Hub { repos: Record<string, { issues: Json[]; pulls: Json[] }>; failing: string }

export class Lab {
  dir: string
  started: { runtime_id: string; words: string[]; op_id: string }[]
  constructor(machines: Machine[])
  home(runtime_id: string): string
  work(runtime_id: string): string
  origin(name: string): string
  github(change: (hub: Hub) => void): void
  repo(name: string, base: string, files: Record<string, string>): void
  start(given: { port: string | number; service: string; token: string }): Promise<this>
  close(): void
}
