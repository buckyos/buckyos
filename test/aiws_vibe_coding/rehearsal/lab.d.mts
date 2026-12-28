type Json = any
export class Lab {
  dir: string
  state: string
  github(change?: Json): Json
  agent(...steps: Json[]): void
  calls(name: string): Json[]
  repo(path: string, base: string, files: Record<string, string>): void
  start(options: { binary?: string; port?: string; service: string; token: string; machines: { runtime_id: string; name: string }[] }): Promise<this>
  work(id: string): string
  close(): void
}
