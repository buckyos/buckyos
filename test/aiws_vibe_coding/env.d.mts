type Json = any
export interface Config {
  zone: { host: string; address?: string; owner: Who; developer: Who; observer: Who; agent?: string }
  workspaces: {devices: string; flow: string}
  github: { org: string; repos: Record<'app' | 'sdk', { name: string; base: string }>; allow: string[]; reviewer_config_dir?: string }
  devices: Record<'ood1' | 'linux' | 'windows' | 'macos' | 'spare' | 'dv', { runtime: string; binding: {profile_id: string; executor_id?: string; node_did?: string; account: string; isolated: boolean; os: string; name?: string}; tool?: string; root?: string; commands: string[]; stop?: string[]; start?: string[] }>
  faults?: string[]
  dv_reset?: string[]
  archive: string
  rehearsal?: { note: string; answers: Record<string, string[]>; delay?: number }
}
export interface Who { user: string; password_file: string }
export interface Seen { ok: boolean; code: number | null; out: string; err: string }
export interface Issue { number: number; title: string; state: string; url: string; author: string; body: string }
export interface Pull extends Issue { draft: boolean; head: string; base: string; sha: string }
export function load(path?: string): Config
export function repoPath(config: Config, alias: 'app' | 'sdk'): string
export function runId(run: string | undefined): string
export function redact(text: string): string
export function command(argv: string[], more?: { input?: string; timeout?: number }): Seen
export function archive(config: Config, run: string): { dir: string; has(name: string): boolean; read(name: string): Json; write(name: string, value: unknown): void }
export class GitHub {
  constructor(config: Config)
  json(args: string[]): Json
  write(repo: string, args: string[], body?: string): string
  refused(repo: string): string[]
  git(cwd: string, args: string[]): string
  clone(repo: string, dir: string): void
  push(repo: string, dir: string, branch: string): void
  issues(repo: string): Issue[]
  pulls(repo: string): Pull[]
}
