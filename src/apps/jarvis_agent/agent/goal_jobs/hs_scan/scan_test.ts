// The scan against a fake HomeStation and a model stub, both answering kRPC on a local HTTP server, through the same
// SDK and model client the job uses (hs.ts). Run: deno test -A --no-config <this directory>
//
// A copy of this directory outside the source tree finds the buckyos-agent commands as the job does (hs.ts).

import { connect, toolsDir } from "./hs.ts";
import { BATCH, DAILY_ITEMS, MODEL, type Pending, type PendingItem, type PendingRule, scan, SCHEMA } from "./scan.ts";

function assertEquals(actual: unknown, expected: unknown, message = "") {
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${message}\n  actual:   ${a}\n  expected: ${e}`);
}

function assert(ok: unknown, message: string) {
  if (!ok) throw new Error(message);
}

const DAY = 86_400_000;
const NOW = Date.UTC(2026, 10, 29, 9, 0, 0);

interface ModelCall {
  system: string;
  input: {
    criteria: { rule: string; criterion: string; not_these?: string[] }[];
    items: { id: string; title: string; check: string[]; relate: boolean }[];
    events: { id: string; title: string }[];
    recent: { id: string; title: string }[];
  };
  request: Record<string, unknown>;
}

type Answer = (call: ModelCall) => unknown;

/** The owner's HomeStation, as far as the scan sees it: rules, an Inbox, verdicts, relations, events. */
class FakeHomeStation {
  rules = new Map<string, PendingRule & { when: string[] }>();
  inbox: Omit<PendingItem, "rules" | "relate">[] = [];
  verdicts = new Map<string, { rev: number; hit: boolean; why: string }>();
  seen = new Set<string>();
  relations: unknown[] = [];
  events: { id: string; title: string; summary: string; members: unknown[] }[] = [];
  contextEvents: { id: string; title: string; summary: string; updated_at: number }[] = [];
  recent: { obj_id: string; title: string; source: string; at: number }[] = [];
  calls: { path: string; method: string; params: Record<string, unknown> }[] = [];
  modelCalls: ModelCall[] = [];
  /** Runs after every `scan.pending` (a rule changed by its owner meanwhile). */
  afterPending: (() => void) | null = null;
  /** What `scan.put` does not take (a HomeStation that forgets). */
  forgetful = false;
  answer: Answer = () => ({ items: [], events: [] });
  usage = { input_tokens: 800, output_tokens: 100, total_tokens: 900 };

  rule(id: string, criterion: string, when: string[], rev = 1, negatives: string[] = []) {
    this.rules.set(id, { id, rev, criterion, negatives, when });
  }

  item(n: number, title: string, patch: Partial<PendingItem> = {}) {
    this.inbox.push({ obj_id: `cyfeed:${n}`, title, summary: `${title}.`, text: `Text of ${title}.`, source: "Example News", tags: [], at: NOW - n * 60_000, ...patch });
  }

  pending(limit: number): Pending {
    const items: PendingItem[] = [];
    for (const entry of this.inbox) {
      const rules = [...this.rules.values()]
        .filter((rule) => rule.when.includes(entry.obj_id) && this.verdicts.get(`${entry.obj_id}|${rule.id}`)?.rev !== rule.rev)
        .map((rule) => rule.id);
      const relate = !this.seen.has(entry.obj_id);
      if (rules.length || relate) items.push({ ...entry, rules, relate });
    }
    return {
      rules: [...this.rules.values()].map(({ when: _, ...rule }) => rule),
      items: items.slice(0, limit),
      context: { events: this.contextEvents, recent: this.recent },
      pending: items.length,
    };
  }

  // deno-lint-ignore no-explicit-any
  homestation(method: string, p: any): unknown {
    if (p.home !== "alice") throw Object.assign(new Error("homestation.agentNotAllowed: not this Agent's owner"), { code: "forbidden" });
    switch (method) {
      case "scan.pending": {
        const page = this.pending(Math.min(30, p.limit));
        this.afterPending?.();
        return page;
      }
      case "scan.put": {
        let written = 0;
        for (const v of p.verdicts) {
          if (this.forgetful || this.rules.get(v.rule_id)?.rev !== v.rev) continue;
          this.verdicts.set(`${v.obj_id}|${v.rule_id}`, { rev: v.rev, hit: v.hit, why: v.why });
          written += 1;
        }
        if (!this.forgetful) for (const obj of p.seen) this.seen.add(obj);
        return { written, admitted: p.verdicts.filter((v: { hit: boolean }) => v.hit).length };
      }
      case "relations.put":
        this.relations.push(...p.relations);
        return { written: p.relations.length };
      case "events.put":
        return {
          events: p.events.map((e: { id?: string; title: string; summary: string; members: unknown[] }) => {
            const id = e.id ?? `e-${this.events.length + 1}`;
            this.events.push({ id, title: e.title, summary: e.summary, members: e.members });
            return { id, title: e.title };
          }),
        };
      case "rules.list":
        return { rules: [...this.rules.values()] };
      default:
        throw Object.assign(new Error(`unknown method ${method}`), { code: "unknown_method" });
    }
  }

  // deno-lint-ignore no-explicit-any
  aicc(method: string, p: any): unknown {
    if (method !== "helper.llm_chat") throw new Error(`unknown AICC method ${method}`);
    const text = (role: string) => p.messages.find((m: { role: string }) => m.role === role).content[0].text;
    const call: ModelCall = { system: text("system"), input: JSON.parse(text("user")), request: p };
    this.modelCalls.push(call);
    return { status: "succeeded", message: { content: [{ type: "text", text: JSON.stringify(this.answer(call)) }] }, usage: this.usage };
  }

  serve() {
    return Deno.serve({ hostname: "127.0.0.1", port: 0, onListen() {} }, async (req) => {
      const path = new URL(req.url).pathname;
      const body = await req.json();
      this.calls.push({ path, method: body.method, params: body.params });
      try {
        const result = path === "/kapi/aicc" ? this.aicc(body.method, body.params) : this.homestation(body.method, body.params);
        return Response.json({ result, sys: [body.sys[0]] });
      } catch (err) {
        return Response.json({ error: (err as Error).message, code: (err as { code?: string }).code, sys: [body.sys[0]] });
      }
    });
  }

  hsCalls(method: string) {
    return this.calls.filter((c) => c.path === "/kapi/homestation" && c.method === method).map((c) => c.params);
  }
}

// The tools of this source tree when there is one, else those of this machine (hs.ts).
function tools(): string {
  const tree = decodeURIComponent(new URL("../../../../../tools/buckyos-agent", import.meta.url).pathname);
  try {
    if (Deno.statSync(`${tree}/lib/model.ts`).isFile) return tree;
  } catch {
    // not in the source tree
  }
  return toolsDir();
}

const TOKEN = `${btoa('{"alg":"EdDSA"}').replace(/=+$/, "")}.${btoa('{"sub":"jarvis","appid":"jarvis"}').replace(/=+$/, "")}.sig`;

async function setUp(hs: FakeHomeStation, extra: Record<string, string> = {}) {
  const server = hs.serve();
  const dir = await Deno.makeTempDir({ prefix: "hs-scan-test-" });
  const env: Record<string, string> = {
    BUCKYOS_APPCLIENT_SESSION_TOKEN: TOKEN,
    BUCKYOS_HOST_GATEWAY: "127.0.0.1",
    BUCKYOS_NODE_GATEWAY_PORT: String(server.addr.port),
    BUCKYOS_OWNER_USER_ID: "alice",
    BUCKYOS_APP_ID: "jarvis",
    OPENDAN_USAGE_LOG: `${dir}/usage.jsonl`,
    OPENDAN_JOB_RUN_ID: "run-1",
    ...extra,
  };
  await Deno.mkdir(`${dir}/data`);
  const connection = await connect(env, tools());
  return {
    env,
    dir,
    data: `${dir}/data`,
    connection,
    run: (patch: { now?: number } = {}) =>
      scan({ call: connection.call, model: connection.model, dataDir: `${dir}/data`, now: () => patch.now ?? NOW, runId: "run-1" }),
    close: async () => {
      await server.shutdown();
      await Deno.remove(dir, { recursive: true });
    },
  };
}

Deno.test("a batch: verdicts per criterion, relations, an event there is and a new one, written back", async () => {
  const hs = new FakeHomeStation();
  hs.rule("r-ai", "News about the regulation of AI models", ["cyfeed:1", "cyfeed:2"], 3, ["A new phone"]);
  hs.item(1, "EU passes the AI act");
  hs.item(2, "A new AI chip");
  hs.item(3, "Parliament votes on the AI act");
  hs.contextEvents = [{ id: "e-old", title: "The AI act", summary: "The EU's law on AI.", updated_at: NOW - DAY }];
  hs.recent = [{ obj_id: "cyfeed:9", title: "AI act draft published", source: "Other News", at: NOW - 2 * DAY }, {
    obj_id: "cyfeed:3",
    title: "Parliament votes on the AI act",
    source: "Example News",
    at: NOW,
  }];
  hs.answer = (call) => {
    assertEquals(call.input.criteria, [{ rule: "R1", criterion: "News about the regulation of AI models", not_these: ["A new phone"] }]);
    assertEquals(call.input.items.map((i) => [i.id, i.check, i.relate]), [["i1", ["R1"], true], ["i2", ["R1"], true], ["i3", [], true]]);
    assertEquals(call.input.events, [{ id: "E1", title: "The AI act", summary: "The EU's law on AI." }]);
    assertEquals(call.input.recent.map((r) => r.id + " " + r.title), ["p1 AI act draft published"], "a batch item is no recent one");
    return {
      items: [
        { id: "i1", verdicts: [{ rule: "R1", hit: true, why: "It is the EU's law on AI models." }], relations: [{ to: "p1", kind: "follow_up", why: "The draft was passed." }] },
        { id: "i2", verdicts: [{ rule: "R1", hit: false, why: "A chip, no regulation." }, { rule: "R9", hit: true, why: "no such rule" }], relations: [{ to: "i2", kind: "same_event", why: "itself" }] },
        { id: "i3", verdicts: [{ rule: "R1", hit: true, why: "not asked for this item" }], relations: [{ to: "i1", kind: "same_event", why: "The same vote." }, { to: "i1", kind: "follow_up", why: "a second one of the pair" }] },
      ],
      events: [
        { event: "E1", title: "The AI act", summary: "The EU's law on AI is passed.", members: [{ item: "i1", adds: "It passed." }, { item: "i3", adds: "How the parliament voted." }] },
        { event: "", title: "AI chips", summary: "Only one item.", members: [{ item: "i2", adds: "A chip." }] },
        { event: "E7", title: "No such event", summary: "", members: [{ item: "i2", adds: "x" }] },
      ],
    };
  };
  const t = await setUp(hs);
  try {
    const outcome = await t.run();
    assertEquals(outcome.metrics, { scanned: 3, hits: 1, relations: 2, events: 1, tokens: 900, pending: 0, stop: "done" });
    assertEquals([outcome.code, outcome.kind], [0, undefined]);
    assertEquals(hs.hsCalls("scan.pending")[0], { limit: BATCH, home: "alice" }, "every call names the owner's home");
    assertEquals(hs.hsCalls("relations.put")[0].relations, [
      { a: "cyfeed:1", b: "cyfeed:9", kind: "follow_up", why: "The draft was passed." },
      { a: "cyfeed:3", b: "cyfeed:1", kind: "same_event", why: "The same vote." },
    ]);
    assertEquals(hs.hsCalls("events.put")[0].events, [{
      id: "e-old",
      title: "The AI act",
      summary: "The EU's law on AI is passed.",
      members: [{ obj_id: "cyfeed:1", adds: "It passed." }, { obj_id: "cyfeed:3", adds: "How the parliament voted." }],
    }], "a new event of one item and an unknown event are dropped");
    assertEquals(hs.hsCalls("scan.put")[0], {
      verdicts: [
        { rule_id: "r-ai", rev: 3, obj_id: "cyfeed:1", hit: true, why: "It is the EU's law on AI models." },
        { rule_id: "r-ai", rev: 3, obj_id: "cyfeed:2", hit: false, why: "A chip, no regulation." },
      ],
      seen: ["cyfeed:1", "cyfeed:2", "cyfeed:3"],
      home: "alice",
    });
    const request = hs.modelCalls[0].request as { logical_model: string; response_format: { type: string; json_schema: { schema: unknown; strict: boolean } }; policy: unknown };
    assertEquals([request.logical_model, request.response_format.type, request.response_format.json_schema.strict, request.policy], [MODEL, "json_schema", true, { no_fallback: true }]);
    assertEquals(request.response_format.json_schema.schema, SCHEMA);
    const usage = (await Deno.readTextFile(t.env.OPENDAN_USAGE_LOG)).trim().split("\n").map((l) => JSON.parse(l));
    assertEquals(usage.map((u) => [u.run_id, u.total_tokens]), [["run-1", 900]], "the tokens go to the goal's usage");
    const day = JSON.parse(await Deno.readTextFile(`${t.data}/state.json`));
    assertEquals([day.day, day.items, day.tokens], ["2026-11-29", 3, 900]);
  } finally {
    await t.close();
  }
});

Deno.test("budget: what the goal's budget allowed is written, the rest waits, and the run passes", async () => {
  const hs = new FakeHomeStation();
  for (let n = 1; n <= 40; n++) hs.item(n, `Item ${n}`);
  hs.answer = () => ({ items: [], events: [] });
  const t = await setUp(hs, { OPENDAN_MODEL_BUDGET: "500" });
  try {
    const outcome = await t.run();
    assertEquals(hs.modelCalls.length, 1, "the second batch finds the budget used up before asking");
    assertEquals(outcome.metrics, { scanned: 30, hits: 0, relations: 0, events: 0, tokens: 900, pending: 10, stop: "budget" });
    assertEquals([outcome.code, outcome.kind], [0, undefined]);
    assertEquals(hs.seen.size, 30);
    assert(outcome.summary.includes("model budget"), outcome.summary);
  } finally {
    await t.close();
  }
  const none = new FakeHomeStation();
  none.item(1, "Item 1");
  const zero = await setUp(none, { OPENDAN_MODEL_BUDGET: "0" });
  try {
    const outcome = await zero.run();
    assertEquals([none.modelCalls.length, outcome.metrics.stop, outcome.metrics.pending, outcome.code], [0, "budget", 1, 0]);
    assertEquals(none.hsCalls("scan.put").length, 0);
  } finally {
    await zero.close();
  }
});

Deno.test("a rule changed while its batch was asked: the stale verdict is not taken, the item is asked again", async () => {
  const hs = new FakeHomeStation();
  hs.rule("r-1", "Football transfers", ["cyfeed:1"]);
  hs.item(1, "A striker moves to Madrid");
  hs.afterPending = () => {
    hs.rule("r-1", "Transfers of Real Madrid", ["cyfeed:1"], 2);
    hs.afterPending = null;
  };
  hs.answer = (call) => ({
    items: [{ id: "i1", verdicts: [{ rule: "R1", hit: true, why: `by: ${call.input.criteria[0].criterion}` }], relations: [] }],
    events: [],
  });
  const t = await setUp(hs);
  try {
    const outcome = await t.run();
    assertEquals(hs.modelCalls.map((c) => c.input.criteria[0].criterion), ["Football transfers", "Transfers of Real Madrid"]);
    assertEquals(hs.hsCalls("scan.put").map((p) => (p.verdicts as { rev: number }[]).map((v) => v.rev)), [[1], [2]]);
    assertEquals(hs.verdicts.get("cyfeed:1|r-1"), { rev: 2, hit: true, why: "by: Transfers of Real Madrid" });
    assertEquals([outcome.metrics.stop, outcome.metrics.pending, outcome.code], ["done", 0, 0]);
  } finally {
    await t.close();
  }
});

Deno.test("daily cap: a run asks only for what is left of today's items, stops at the cap, and the next day goes on", async () => {
  const hs = new FakeHomeStation();
  for (let n = 1; n <= 5; n++) hs.item(n, `Item ${n}`);
  const t = await setUp(hs);
  try {
    await Deno.writeTextFile(`${t.data}/state.json`, JSON.stringify({ schema: "hs-scan.state/1", day: "2026-11-29", items: DAILY_ITEMS - 2, tokens: 0 }));
    const capped = await t.run();
    assertEquals(hs.hsCalls("scan.pending").map((p) => p.limit), [2], "only what is left of today's items");
    assertEquals(capped.metrics, { scanned: 2, hits: 0, relations: 0, events: 0, tokens: 900, pending: 3, stop: "daily_items" });
    assertEquals(capped.code, 0);
    const again = await t.run();
    assertEquals([hs.modelCalls.length, again.metrics.stop, again.metrics.pending, again.metrics.scanned], [1, "daily_items", 3, 0], "no model call at the cap");
    assertEquals(hs.hsCalls("scan.pending").map((p) => p.limit), [2, 1], "a run that stops at once still looks at what waits");
    const tomorrow = await t.run({ now: NOW + DAY });
    assertEquals([tomorrow.metrics.stop, tomorrow.metrics.scanned, tomorrow.metrics.pending], ["done", 3, 0]);
    const day = JSON.parse(await Deno.readTextFile(`${t.data}/state.json`));
    assertEquals([day.day, day.items], ["2026-11-30", 3]);
  } finally {
    await t.close();
  }
  const tokens = new FakeHomeStation();
  tokens.item(1, "Item 1");
  const u = await setUp(tokens);
  try {
    await Deno.writeTextFile(`${u.data}/state.json`, JSON.stringify({ schema: "hs-scan.state/1", day: "2026-11-29", items: 0, tokens: 600_000 }));
    const outcome = await u.run();
    assertEquals([tokens.modelCalls.length, outcome.metrics.stop, outcome.metrics.pending], [0, "daily_tokens", 1]);
  } finally {
    await u.close();
  }
});

Deno.test("failures: a HomeStation that does not take what it was given, an Agent it refuses, a model it cannot use", async () => {
  const hs = new FakeHomeStation();
  hs.item(1, "Item 1");
  hs.forgetful = true;
  const t = await setUp(hs);
  try {
    const outcome = await t.run();
    assertEquals([hs.modelCalls.length, outcome.metrics.stop, outcome.kind, outcome.code], [1, "failed", "program", 1], outcome.summary);
    assert(outcome.summary.includes("scan.put did not take them"), outcome.summary);
  } finally {
    await t.close();
  }
  const other = new FakeHomeStation();
  const u = await setUp(other, { BUCKYOS_OWNER_USER_ID: "bob" });
  try {
    const outcome = await u.run();
    assertEquals([outcome.metrics.stop, outcome.kind, outcome.code, outcome.metrics.pending], ["failed", "auth", 1, null], outcome.summary);
  } finally {
    await u.close();
  }
  const garbled = new FakeHomeStation();
  garbled.item(1, "Item 1");
  garbled.answer = () => "not json";
  const v = await setUp(garbled);
  try {
    const outcome = await v.run();
    assertEquals([garbled.modelCalls.length, outcome.kind, outcome.code], [2, "program", 1], "asked twice, then a program failure");
    assertEquals(garbled.hsCalls("scan.put").length, 0);
  } finally {
    await v.close();
  }
  const noModel = new FakeHomeStation();
  noModel.item(1, "Item 1");
  noModel.aicc = () => {
    throw Object.assign(new Error("no permitted model is available for this request (resource_not_permitted)"), { code: "resource_not_permitted" });
  };
  const w = await setUp(noModel);
  try {
    const outcome = await w.run();
    assertEquals([outcome.metrics.stop, outcome.kind, outcome.code], ["model_config", "budget", 1], outcome.summary);
  } finally {
    await w.close();
  }
});

Deno.test("the job's command line prints its result line, and hs.ts calls the owner's HomeStation for the goal", async () => {
  const hs = new FakeHomeStation();
  hs.item(1, "Item 1");
  hs.rule("r-1", "Anything", ["cyfeed:1"]);
  hs.answer = () => ({ items: [{ id: "i1", verdicts: [{ rule: "R1", hit: true, why: "yes" }], relations: [] }], events: [] });
  const t = await setUp(hs);
  try {
    const job = JSON.parse(await Deno.readTextFile(new URL("./job.json", import.meta.url)));
    assertEquals([job.id, job.every_secs, job.timeout_secs <= 600, job.command[0]], ["hs-scan", 600, true, "deno"]);
    const dir = decodeURIComponent(new URL(".", import.meta.url).pathname).replace(/\/$/, "");
    const args = job.command.slice(1).map((w: string) => w.replace("{dir}", dir));
    const env = { ...t.env, BUCKYOS_ROOT: `${t.dir}/no-root` };
    const out = await new Deno.Command(Deno.execPath(), { args, cwd: t.data, env, stdout: "piped", stderr: "piped" }).output();
    const lines = new TextDecoder().decode(out.stdout).trim().split("\n");
    const result = JSON.parse(lines[lines.length - 1]);
    assertEquals([out.code, result.metrics.scanned, result.metrics.hits, result.metrics.stop], [0, 1, 1, "done"], new TextDecoder().decode(out.stderr));
    const cli = await new Deno.Command(Deno.execPath(), {
      args: ["run", "--no-config", "-A", `${dir}/hs.ts`, "rules.list", '{"list":"feed"}'],
      env,
      stdout: "piped",
      stderr: "piped",
    }).output();
    assertEquals(cli.code, 0, new TextDecoder().decode(cli.stderr));
    assertEquals(JSON.parse(new TextDecoder().decode(cli.stdout)).rules.map((r: { id: string }) => r.id), ["r-1"]);
    assertEquals(hs.hsCalls("rules.list"), [{ list: "feed", home: "alice" }]);
  } finally {
    await t.close();
  }
});
