// Job `hs-scan` of the HomeStation goal (job.json beside it): one run of the Inbox scan (scan.ts). Its working
// directory is the job's `data/`; the last line of stdout is the result line (Agent State Protocol §9.9).

import { connect } from "./hs.ts";
import { failure, scan } from "./scan.ts";

async function run() {
  let hs;
  try {
    hs = await connect();
  } catch (err) {
    const missing = /no buckyos-agent commands|names no buckyos SDK|Module not found/.test((err as Error)?.message ?? "");
    return failure("the Agent's runtime", err, missing ? "program" : "transient");
  }
  return await scan({ call: hs.call, model: hs.model, dataDir: Deno.cwd(), runId: Deno.env.get("OPENDAN_JOB_RUN_ID") });
}

const outcome = await run();
console.log(JSON.stringify({ summary: outcome.summary, ...(outcome.kind ? { kind: outcome.kind } : {}), metrics: outcome.metrics }));
Deno.exit(outcome.code);
