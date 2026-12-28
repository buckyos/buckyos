// Job `topic-scan` of the HomeStation goal (job.json beside it): one look at the followed Topics (topics.ts). Its
// working directory is the job's `data/`, the goal's desk; the last line of stdout is the result line (Agent State
// Protocol §9.9).

import { connect } from "./hs.ts";
import { cliNotes, failure, topicScan } from "./topics.ts";

async function run() {
  let hs;
  try {
    hs = await connect();
  } catch (err) {
    const missing = /no buckyos-agent commands|names no buckyos SDK|Module not found/.test((err as Error)?.message ?? "");
    return failure("the Agent's runtime", err, missing ? "program" : "transient");
  }
  return await topicScan({ call: hs.call, notes: cliNotes(Deno.env.get("OPENDAN_AGENT_DID")), dataDir: Deno.cwd() });
}

const outcome = await run();
console.log(JSON.stringify({ summary: outcome.summary, ...(outcome.kind ? { kind: outcome.kind } : {}), metrics: outcome.metrics }));
Deno.exit(outcome.code);
