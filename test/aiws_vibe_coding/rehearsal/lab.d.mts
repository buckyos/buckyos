type Json = any
export class Lab {
  dir: string
  state: string
  github(change?: Json): Json
  agent(...steps: Json[]): void
  calls(name: string): Json[]
  repo(path: string, base: string, files: Record<string, string>): void
  start(options: { port?: string; service: string; token: string; machines: { runtime_id: string; name: string; os?: string }[] }): Promise<this>
  binding(runtime_id: string, repos: string[]): Json
  work(id: string): string
  runJob(launch: Json, job: Json, artifacts: Json, store: string): Promise<Json>
  close(): void
}
