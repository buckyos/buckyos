// The products and events the owner looked at in this Agent's browser (`browser.things`, Agent Browser Protocol
// §7.3) made records of `_found`, section `page`, the way `site capture` takes a product or an event page (S9).

import { captureRecord } from "./capture.ts";
import type { CaptureEnv, CaptureReport } from "./capture.ts";
import { nodeRecords } from "./jsonld.ts";
import { SiteError } from "./types.ts";

/** What `browser.things` lists of a page. */
export interface Thing {
  url: string;
  title?: string;
  lang?: string;
  site_name?: string;
  at_ms: number;
  nodes: unknown[];
}

export interface ThingsAnswer {
  enabled: boolean;
  things: Thing[];
}

export interface ThingsReport {
  /** The pages looked at since the last run. */
  pages: number;
  records: { url: string; type: string; act: string | null; title: string; summary: string; homestation: string }[];
  /** Pages whose nodes the library takes no record of, and pages that failed. */
  skipped: { url: string; reason: string }[];
  /** Up to when the pages were taken: the next run asks from there. */
  seen_until: number;
  /** HomeStation was not reached for some: the run is to be repeated. */
  transient: boolean;
}

const MAX_SITE_NAME = 80;

export type ThingsEnv = Pick<CaptureEnv, "bucket" | "spider" | "net" | "resize" | "homestation" | "now" | "log">;

/** One record a page, its first product or event, as `site capture` takes it. */
export async function takeThings(env: ThingsEnv, things: Thing[], since: number): Promise<ThingsReport> {
  const report: ThingsReport = { pages: 0, records: [], skipped: [], seen_until: since, transient: false };
  for (const thing of [...things].sort((a, b) => a.at_ms - b.at_ms)) {
    if (thing.at_ms <= since) continue;
    report.pages += 1;
    const draft = nodeRecords(thing.nodes ?? [], thing.url, thing.lang)[0];
    if (!draft) {
      report.skipped.push({ url: thing.url, reason: "no product or event the library takes a record of" });
    } else {
      const site = (thing.site_name?.trim() || new URL(thing.url).hostname.replace(/^www\./, "")).slice(0, MAX_SITE_NAME);
      let taken: CaptureReport;
      try {
        taken = await captureRecord(env, thing.url, site, draft, "browser");
      } catch (err) {
        if (!(err instanceof SiteError) || err.kind !== "program") throw err;
        report.skipped.push({ url: thing.url, reason: err.message });
        report.seen_until = thing.at_ms;
        continue;
      }
      const hs = taken.homestation;
      if ("error" in hs && !hs.refused) {
        // Taken again next time: the record is there, unchanged, and is handed over then.
        report.transient = true;
        env.log(`${thing.url}: not handed to HomeStation: ${hs.error}`);
        break;
      }
      report.records.push({
        url: thing.url,
        type: draft.type,
        act: taken.record?.act ?? null,
        title: taken.title,
        summary: taken.record?.summary ?? "",
        homestation: "error" in hs ? `refused: ${hs.error}` : hs.state,
      });
    }
    report.seen_until = thing.at_ms;
  }
  return report;
}

export function describeThings(report: ThingsReport, enabled: boolean): string {
  const acts = report.records.filter((record) => record.act);
  const lines = [
    `${report.pages} page(s) with products or events looked at, ${acts.length} record act(s), ${
      report.records.length - acts.length
    } unchanged, ${report.skipped.length} skipped${enabled ? "" : "; the user switched the recording of visits off"}`,
    ...acts.map((record) => `${record.act} ${record.type}  ${record.title}${record.summary ? `  (${record.summary})` : ""}  ${record.url}`),
    ...report.skipped.map((skip) => `skipped ${skip.url}: ${skip.reason}`),
    ...(report.transient ? ["HomeStation was not reached: the rest is taken next time"] : []),
  ];
  return lines.join("\n");
}
