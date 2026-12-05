/**
 * 被测环境的配置：哪次执行、哪几个 Zone、每个 Zone 的入口和账号、样本在哪里。
 *
 * 配置文件默认是 e2e/release.env.json（不进仓库，格式见 release.env.example.json），可用 RTP_ENV 指到别处。
 * 每次运行只面向一个 Zone（RTP_ZONE，默认 Z1）；双 Zone 的用例另用 RTP_PEER 指定对端（默认 Z2，没有就用本 Zone）。
 */
import { existsSync, readFileSync } from 'node:fs'
import { dirname, isAbsolute, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

export interface Account {
  user: string
  password: string
}

/** Zone 内用户的角色，对应计划 §5.3：所有者、两个普通用户、一个受限用户。 */
export type Role = 'owner' | 'user1' | 'user2' | 'limited'

export interface ZoneEnv {
  /** 用户访问这个 Zone 的地址，例如 https://alice.web3.buckyos.ai */
  url: string
  /** 平台和形态，写进结果，例如 “Windows amd64 Desktop Lite” */
  platform?: string
  /** 连接方式，例如 “SN 二级域名 + SN 中转” */
  link?: string
  /** 只在开发环境的自签证书上设为 true；被测的正式 Zone 必须是 false */
  insecure?: boolean
  /** Chromium 的 --host-resolver-rules，只给没有公网 DNS 的开发环境用 */
  resolve?: string
  accounts: Partial<Record<Role, Account>>
  /** 已经建好的 Agent 的显示名；不填时用例按向导新建 */
  agent?: string
  /** 结论记在计划的哪个环境上：升级机 U1～U5 记 Z1～Z5，迁移来源 L1 记“迁移目标机”。不填就是 zones 里的键 */
  slot?: string
  /** 这个 Zone 分到的测试内容语言（environment.md §2.8）：Z3 是 zh，Z5 是 ja，不填是 en。问天气这类每个 Zone 都做的提问用它 */
  lang?: ContentLang
}

/** 测试内容的语言：英文为主，中文为辅，部分日文 */
export type ContentLang = 'en' | 'zh' | 'ja'

export interface RunEnv {
  /** 被测版本的 CI 运行编号，决定结果写到 runs/<run>/ */
  run: string
  /** 样本根目录（samples/manifest.json 里的路径相对它）；相对路径相对配置文件 */
  samples?: string
  zones: Record<string, ZoneEnv>
  /** 其它凭据：Telegram、Google、AI Provider 等，由用到它的用例自己读 */
  extra?: Record<string, unknown>
}

const here = dirname(fileURLToPath(import.meta.url))
export const planDir = resolve(here, '../..')
export const e2eDir = resolve(here, '..')

function load(): { env: RunEnv; file: string } {
  const file = resolve(process.env.RTP_ENV || resolve(e2eDir, 'release.env.json'))
  if (!existsSync(file)) {
    throw new Error(`没有找到环境配置 ${file}：复制 release.env.example.json 改成被测环境的值，或用 RTP_ENV 指定`)
  }
  const env = JSON.parse(readFileSync(file, 'utf8')) as RunEnv
  if (process.env.RTP_RUN) env.run = process.env.RTP_RUN
  if (!env.run) throw new Error(`${file} 没有写 run（被测版本的 CI 运行编号）`)
  return { env, file }
}

const loaded = load()
export const runEnv = loaded.env
export const envFile = loaded.file

export const zoneKey = process.env.RTP_ZONE || 'Z1'
export const peerKey = process.env.RTP_PEER || (runEnv.zones.Z2 && zoneKey !== 'Z2' ? 'Z2' : zoneKey === 'Z2' && runEnv.zones.Z1 ? 'Z1' : zoneKey)

export function zoneOf(key: string): ZoneEnv {
  const zone = runEnv.zones[key]
  if (!zone) throw new Error(`环境配置里没有 Zone ${key}`)
  return { ...zone, url: zone.url.replace(/\/+$/, '') }
}

export const zone = zoneOf(zoneKey)
export const peer = zoneOf(peerKey)
export const runDir = resolve(planDir, 'runs', runEnv.run)

export function samplesRoot(): string {
  const root = runEnv.samples || resolve(planDir, 'samples/data')
  return isAbsolute(root) ? root : resolve(dirname(envFile), root)
}

/** 一个账号；配置里没有时抛错，让用例记为 NOT_RUN 而不是悄悄换人。 */
export function accountOf(role: Role, key = zoneKey): Account {
  const account = zoneOf(key).accounts[role]
  if (!account) throw new Error(`Zone ${key} 没有配置 ${role} 账号`)
  return account
}

export function hasAccount(role: Role, key = zoneKey): boolean {
  return Boolean(runEnv.zones[key]?.accounts?.[role])
}

/** 这个 Zone 的主机名，例如 alice.web3.buckyos.ai */
export function hostOf(key = zoneKey): string {
  return new URL(zoneOf(key).url).host
}

/** 这个 Zone 分到的测试内容语言 */
export const zoneLang: ContentLang = zone.lang ?? 'en'

/** 按这个 Zone 的内容语言选一句话 */
export function inZoneLang(texts: Record<ContentLang, string>): string {
  return texts[zoneLang]
}

/**
 * 问天气的城市：环境变量 RTP_WEATHER_CITY，格式“英文名/中文名/日文名”，默认 Tokyo/东京/東京。
 * 提问用 Zone 的内容语言里的名字，回答里出现任何一个名字都算说到了这个城市。
 */
export const weatherCity = (() => {
  const [en, zh = en, ja = zh] = (process.env.RTP_WEATHER_CITY || 'Tokyo/东京/東京').split('/').map(name => name.trim())
  const names = [...new Set([en, zh, ja])].map(name => name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'))
  return { en, zh, ja, name: { en, zh, ja }[zoneLang], re: new RegExp(names.join('|'), 'i') }
})()
