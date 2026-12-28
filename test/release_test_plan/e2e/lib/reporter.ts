/**
 * 把 Playwright 的结果折算成计划的结论（§3.2），写到 runs/<run>/auto/<zone>-<device>-<时间>.json，供 rtp.py report 汇总。
 *
 * passed → PASS；带 review 标注的 → REVIEW（证据要人看，报告里算 INCONCLUSIVE，直到 manual.md 里有人给出结论）
 * failed / timedOut / interrupted → FAIL（执行的人确认是环境原因的，在 manual.md 里改成 INCONCLUSIVE）
 * skipped → 标注里写的 NOT_RUN、INCONCLUSIVE 或 NA（这个访问端不适用，不参与结论），没写就是 NOT_RUN
 */
import { mkdirSync, writeFileSync } from 'node:fs'
import { relative, resolve } from 'node:path'
import type { FullConfig, Reporter, TestCase, TestResult } from '@playwright/test/reporter'
import { peerKey, planDir, runDir, runEnv, zoneKey, zoneOf } from './env.ts'

const CASE_ID = /^((?:[A-Z]+-\d+|SMOKE-\d+)(?:\.[0-9a-z]+)?)\s/
const ITEM_OF_CASE = /^([A-Z]+-\d+)/

interface Row {
  case: string
  title: string
  file: string
  items: string[]
  zone: string
  peer: string
  /** 结论记在计划的哪个环境上（zones 里配的 slot，没配就是 zone） */
  slot: string
  peerSlot: string
  platform: string
  device: string
  result: 'PASS' | 'FAIL' | 'INCONCLUSIVE' | 'NOT_RUN' | 'REVIEW' | 'NA'
  reason?: string
  review?: string[]
  durationMs: number
  timings: Array<Record<string, unknown>>
  evidence: string[]
  error?: string
  startedAt: string
}

export default class ReleaseReporter implements Reporter {
  private rows: Row[] = []
  private started = new Date()

  onBegin(_config: FullConfig) {
    this.started = new Date()
  }

  onTestEnd(test: TestCase, result: TestResult) {
    const title = test.title
    const match = CASE_ID.exec(title)
    const caseId = match ? match[1] : `UNNAMED:${title}`
    // 运行时加的注解（rt.timing、rt.review…）在 test.annotations 和 result.annotations 里各有一份，去掉重复的
    const seen = new Set<string>()
    const annotations = [...test.annotations, ...(result.annotations ?? [])].filter(a => {
      const key = `${a.type}\u0000${a.description ?? ''}`
      if (seen.has(key)) return false
      seen.add(key)
      return true
    })
    const items = new Set<string>()
    const own = ITEM_OF_CASE.exec(caseId)
    if (own && !caseId.startsWith('SMOKE-')) items.add(own[1])
    for (const a of annotations) if (a.type === 'covers' && a.description) items.add(a.description)
    const review = annotations.filter(a => a.type === 'review').map(a => a.description ?? '')
    const verdict = annotations.filter(a => a.type === 'verdict').map(a => a.description ?? '').pop()
    let outcome: Row['result']
    let reason: string | undefined
    if (result.status === 'passed') outcome = review.length ? 'REVIEW' : 'PASS'
    else if (result.status === 'skipped') {
      const [kind, ...rest] = (verdict ?? 'NOT_RUN: ').split(':')
      outcome = kind === 'INCONCLUSIVE' ? 'INCONCLUSIVE' : kind === 'NA' ? 'NA' : 'NOT_RUN'
      reason = rest.join(':').trim() || annotations.find(a => a.type === 'skip')?.description
    } else outcome = 'FAIL'
    const env = annotations.find(a => a.type === 'env')?.description
    const device = env ? (JSON.parse(env).device as string) : test.parent.project()?.name ?? ''
    this.rows.push({
      case: caseId,
      title,
      file: relative(planDir, test.location.file),
      items: [...items],
      zone: zoneKey,
      peer: peerKey,
      slot: zoneOf(zoneKey).slot ?? zoneKey,
      peerSlot: runEnv.zones[peerKey]?.slot ?? peerKey,
      platform: zoneOf(zoneKey).platform ?? '',
      device,
      result: outcome,
      reason,
      review: review.length ? review : undefined,
      durationMs: result.duration,
      timings: annotations.filter(a => a.type === 'timing').map(a => JSON.parse(a.description ?? '{}')),
      evidence: result.attachments.filter(a => a.path).map(a => relative(runDir, a.path!)),
      error: result.error?.message?.split('\n').slice(0, 6).join('\n'),
      startedAt: result.startTime.toISOString(),
    })
  }

  onEnd() {
    if (!this.rows.length) return
    const dir = resolve(runDir, 'auto')
    mkdirSync(dir, { recursive: true })
    const devices = [...new Set(this.rows.map(r => r.device))].join('+')
    const stamp = this.started.toISOString().replace(/[-:]/g, '').replace(/\..*/, '')
    const file = resolve(dir, `${zoneKey}-${devices}-${stamp}.json`)
    writeFileSync(file, JSON.stringify({ run: runEnv.run, zone: zoneKey, startedAt: this.started.toISOString(), rows: this.rows }, null, 2))
    console.log(`[release] ${this.rows.length} 条结果写入 ${relative(planDir, file)}`)
  }
}
