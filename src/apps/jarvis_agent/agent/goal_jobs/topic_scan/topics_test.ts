// The Topic scan against a fake HomeStation answering kRPC on a local HTTP server, through the same SDK the job uses
// (hs.ts), and a fake `buckyos` for the notes. Run: deno test -A --no-config <this directory>

import { connect, toolsDir } from "./hs.ts";
import { material } from "./material.ts";
import { cliNotes, DESK, type Paper, topicScan } from "./topics.ts";

function assertEquals(actual: unknown, expected: unknown, message = "") {
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${message}\n  actual:   ${a}\n  expected: ${e}`);
}

function assert(ok: unknown, message: string) {
  if (!ok) throw new Error(message);
}

const HOUR = 3600 * 1000;
const DAY = 24 * HOUR;
const NOW = Date.parse("2026-11-30T15:10:00Z"); // 07:10 in Los Angeles
const PAPER: Paper = { workspace_id: "ws-paper", folder: "topic-th-ohtani" };

interface Item {
  obj_id: string;
  list?: string;
  admitted_at: number;
  opened_at?: number;
  tags?: string[];
  title?: string;
}

const card = (i: Item) => ({
  item: {
    objId: i.obj_id,
    object: { content: { title: i.title ?? i.obj_id, summary: `About ${i.title ?? i.obj_id}.`, text: `The text of ${i.obj_id}. `.repeat(400) }, source: { original_url: `https://news.example/${i.obj_id}`, name: "news-x" }, tags: i.tags ?? [] },
    sourceName: "News X",
    cover: { object: `cyfile:${i.obj_id}-cover`, file: { name: "cover.jpg", width: 1200, height: 675 } },
    media: [{ object: `cyfile:${i.obj_id}-cover` }, { object: `cyfile:${i.obj_id}-2`, file: null }],
    createdAt: i.admitted_at - HOUR,
  },
  stats: {},
});

/** The owner's HomeStation, as far as the job sees it: Threads with `follow`, their lists, the Inbox. */
class FakeHomeStation {
  threads: Record<string, unknown>[] = [];
  items: Item[] = [];
  calls: { method: string; params: Record<string, unknown> }[] = [];
  refuse: string | null = null;

  // deno-lint-ignore no-explicit-any
  answer(method: string, p: any): unknown {
    if (p.home !== "alice") throw Object.assign(new Error("homestation.agentNotAllowed: not this Agent's owner"), { code: "forbidden" });
    if (method === this.refuse) throw Object.assign(new Error(`${method}: the database is busy`), { code: "internal" });
    switch (method) {
      case "threads.list":
        return { threads: this.threads };
      case "threads.get":
        return { thread: this.threads.find((t) => t.id === p.id), rules: [], counts: {} };
      case "reading.list": {
        const list = this.items.filter((i) => i.list === p.list && i.admitted_at >= (p.since ?? 0));
        const page = list.slice(0, Math.min(50, p.limit ?? 8));
        return {
          objIds: page.map((i) => i.obj_id),
          total: list.length,
          cards: page.map(card),
          meta: Object.fromEntries(page.map((i) => [i.obj_id, { why: "rule", admitted_at: i.admitted_at, ...(i.opened_at ? { opened_at: i.opened_at } : {}) }])),
        };
      }
      case "inbox.search": {
        const words = String(p.query ?? "").toLowerCase().split(/\s+/).filter(Boolean);
        const items = this.items
          .filter((i) => !i.list && i.admitted_at >= (p.since ?? 0))
          .filter((i) => words.every((w) => (i.tags ?? []).some((t) => t.toLowerCase().includes(w)) || i.obj_id.includes(w)))
          .map((i) => ({ obj_id: i.obj_id, title: i.obj_id, at: i.admitted_at, tags: i.tags ?? [] }));
        return { items: items.slice(0, p.limit ?? 20) };
      }
      default:
        throw Object.assign(new Error(`unknown method ${method}`), { code: "unknown_method" });
    }
  }

  serve() {
    return Deno.serve({ hostname: "127.0.0.1", port: 0, onListen() {} }, async (req) => {
      const body = await req.json();
      this.calls.push({ method: body.method, params: body.params });
      try {
        return Response.json({ result: this.answer(body.method, body.params), sys: [body.sys[0]] });
      } catch (err) {
        return Response.json({ error: (err as Error).message, code: (err as { code?: string }).code, sys: [body.sys[0]] });
      }
    });
  }
}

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

/** A `buckyos` that answers `aiws notes` from notes.json beside it (`[{author, updated_at}]`) and logs its arguments. */
async function fakeBuckyos(dir: string, notes: { author: string; updated_at: number }[]) {
  await Deno.mkdir(`${dir}/bin`, { recursive: true });
  await Deno.writeTextFile(`${dir}/bin/notes.json`, JSON.stringify(notes));
  const script = `#!/bin/sh
echo "$*" >> "${dir}/bin/args.log"
since=""; prev=""
for a in "$@"; do [ "$prev" = "--since" ] && since="$a"; prev="$a"; done
exec "${Deno.execPath()}" eval --quiet 'const s = Number(Deno.args[0]); const n = JSON.parse(Deno.readTextFileSync(Deno.args[1])).filter((x) => x.updated_at > s); console.log(JSON.stringify({ schema_version: 1, ok: true, data: { ok: true, notes: n }, meta: {} }));' "$since" "${dir}/bin/notes.json"
`;
  await Deno.writeTextFile(`${dir}/bin/buckyos`, script);
  await Deno.chmod(`${dir}/bin/buckyos`, 0o755);
  return `${dir}/bin/buckyos`;
}

async function setUp(hs: FakeHomeStation, notes: { author: string; updated_at: number }[] = []) {
  const server = hs.serve();
  const dir = await Deno.makeTempDir({ prefix: "topic-scan-test-" });
  const env: Record<string, string> = {
    BUCKYOS_APPCLIENT_SESSION_TOKEN: TOKEN,
    BUCKYOS_HOST_GATEWAY: "127.0.0.1",
    BUCKYOS_NODE_GATEWAY_PORT: String(server.addr.port),
    BUCKYOS_OWNER_USER_ID: "alice",
    BUCKYOS_APP_ID: "jarvis",
    OPENDAN_AGENT_DID: "did:bns:jarvis.alice",
  };
  await Deno.mkdir(`${dir}/data`);
  const buckyos = await fakeBuckyos(dir, notes);
  const connection = await connect(env, tools());
  return {
    env,
    dir,
    data: `${dir}/data`,
    log: async (thread: string, lines: Record<string, unknown>[]) => {
      await Deno.mkdir(`${dir}/data/${DESK}/${thread}`, { recursive: true });
      await Deno.writeTextFile(`${dir}/data/${DESK}/${thread}/log.jsonl`, lines.map((l) => JSON.stringify(l)).join("\n") + "\n");
    },
    run: (now = NOW) => topicScan({ call: connection.call, notes: cliNotes(env.OPENDAN_AGENT_DID, buckyos), dataDir: `${dir}/data`, now: () => now }),
    args: async () => (await Deno.readTextFile(`${dir}/bin/args.log`).catch(() => "")).trim().split("\n").filter(Boolean),
    close: async () => {
      await server.shutdown();
      await Deno.remove(dir, { recursive: true });
    },
  };
}

const morning = (patch: Record<string, unknown> = {}) => ({
  id: "th-ohtani",
  name: "Ohtani",
  query: "Shohei Ohtani",
  follow: {
    mode: "issue",
    template: "morning",
    kind: "reading",
    schedule: { cron: "0 7 * * *", timezone: "America/Los_Angeles" },
    since: NOW - 10 * DAY,
    ...patch,
  },
});

Deno.test("an issue Topic: its due and next issue, what is new since the last one, the notes on its paper", async () => {
  const hs = new FakeHomeStation();
  const lastIssue = Date.parse("2026-11-29T15:20:00Z");
  hs.threads = [
    morning({ paper: PAPER, last: { at: lastIssue, key: "20261129-0700", canvas_id: "c-1129", url: "https://aiws/x" } }),
    { id: "th-rain", name: "Rain", query: "rain", follow: null },
  ];
  hs.items = [
    { obj_id: "cyfeed:old", list: "th-ohtani", admitted_at: lastIssue - HOUR, opened_at: lastIssue },
    { obj_id: "cyfeed:a", list: "th-ohtani", admitted_at: lastIssue + HOUR },
    { obj_id: "cyfeed:b", list: "th-ohtani", admitted_at: lastIssue + 2 * HOUR, opened_at: lastIssue + 3 * HOUR },
    { obj_id: "cyfeed:found", admitted_at: lastIssue + 4 * HOUR, tags: ["topic:th-ohtani"] },
    { obj_id: "cyfeed:other", admitted_at: lastIssue + 4 * HOUR, tags: ["topic:th-ohtani-x"] },
    { obj_id: "cyfeed:rain", list: "th-rain", admitted_at: lastIssue + HOUR },
  ];
  const t = await setUp(hs, [
    { author: "did:bns:alice", updated_at: lastIssue + 5 * HOUR },
    { author: "did:bns:jarvis.alice", updated_at: lastIssue + 5 * HOUR },
    { author: "did:bns:alice", updated_at: lastIssue - HOUR },
  ]);
  try {
    const outcome = await t.run();
    assertEquals([outcome.code, outcome.kind, outcome.metrics.followed], [0, undefined, 1], outcome.summary);
    assertEquals(outcome.metrics.topics, [{
      thread: "th-ohtani",
      name: "Ohtani",
      mode: "issue",
      template: "morning",
      paper: PAPER,
      last_at: lastIssue,
      keys: ["20261129-0700"],
      new: 3,
      unread: 1,
      items: 3,
      notes: 1,
      due: { key: "20261130-0700", at: Date.parse("2026-11-30T15:00:00Z") },
      next: { key: "20261201-0700", at: Date.parse("2026-12-01T15:00:00Z") },
      key: "20261130-0700",
    }]);
    assert(outcome.summary.includes("th-ohtani (issue, due 20261130-0700, 3 new, 1 note(s))"), outcome.summary);
    assertEquals(await t.args(), [`aiws notes ${PAPER.folder} --workspace ${PAPER.workspace_id} --since ${lastIssue}`]);
    const reads = hs.calls.filter((c) => c.method === "reading.list").map((c) => c.params);
    assertEquals(reads, [{ list: "th-ohtani", since: lastIssue, limit: 50, home: "alice" }, { list: "th-ohtani", limit: 50, home: "alice" }]);

    // The goal skipped today's issue and wrote it down; its log is newer than follow.last.
    await t.log("th-ohtani", [{ key: "20261129-0700", at: lastIssue, mode: "issue" }, { key: "20261130-0700", at: NOW, mode: "issue", skipped: "nothing new" }, { note: "no key" }]);
    const after = (await t.run(NOW + 60_000)).metrics.topics![0];
    assertEquals([after.last_at, after.keys, after.new, after.notes], [NOW, ["20261129-0700", "20261130-0700"], 0, 0]);

    // A look at the notes alone: the notes start again from it, what is new does not.
    hs.items.push({ obj_id: "cyfeed:c", list: "th-ohtani", admitted_at: NOW + HOUR });
    await Deno.writeTextFile(`${t.dir}/bin/notes.json`, JSON.stringify([{ author: "did:bns:alice", updated_at: NOW + 2 * HOUR }]));
    await t.log("th-ohtani", [{ key: "20261130-0700", at: NOW, mode: "issue", skipped: "nothing new" }, { at: NOW + 3 * HOUR, mode: "notes", notes_seen: 1 }]);
    const looked = (await t.run(NOW + 4 * HOUR)).metrics.topics![0];
    assertEquals([looked.last_at, looked.keys, looked.new, looked.notes], [NOW, ["20261130-0700", "20261129-0700"], 1, 0]);
  } finally {
    await t.close();
  }
});

Deno.test("an issue Topic followed after today's issue time: nothing is due until the next one", async () => {
  const hs = new FakeHomeStation();
  // Following began at 07:05 in Los Angeles, after the 07:00 issue of the day.
  hs.threads = [morning({ since: NOW - 5 * 60_000 })];
  const t = await setUp(hs);
  try {
    const topic = (await t.run()).metrics.topics![0];
    assertEquals([topic.due, topic.key], [null, null]);
    assertEquals(topic.next, { key: "20261201-0700", at: Date.parse("2026-12-01T15:00:00Z") });
    const tomorrow = (await t.run(Date.parse("2026-12-01T15:10:00Z"))).metrics.topics![0];
    assertEquals(tomorrow.due, { key: "20261201-0700", at: Date.parse("2026-12-01T15:00:00Z") });
  } finally {
    await t.close();
  }
});

Deno.test("a living Topic: the key of an update now, the first update before any, nothing new after one", async () => {
  const hs = new FakeHomeStation();
  const since = NOW - 3 * DAY;
  hs.threads = [{ id: "th-season", name: "Dodgers season", follow: { mode: "living", template: "season", kind: "reading", since } }];
  hs.items = [
    { obj_id: "cyfeed:1", list: "th-season", admitted_at: since - DAY },
    { obj_id: "cyfeed:2", list: "th-season", admitted_at: since - HOUR },
  ];
  const t = await setUp(hs);
  try {
    const first = (await t.run()).metrics.topics![0];
    assertEquals([first.mode, first.new, first.items, first.key, first.due, first.next, first.paper, first.notes], ["living", 0, 2, "20261127-1410", null, null, null, null], "before any update the newest item names it");
    assertEquals(await t.args(), [], "no paper, no notes asked");
    await t.log("th-season", [{ key: first.key, at: NOW - HOUR, mode: "living" }]);
    hs.items.push({ obj_id: "cyfeed:3", list: "th-season", admitted_at: NOW - 30 * 60_000 }, { obj_id: "cyfeed:4", admitted_at: NOW - 20 * 60_000, tags: ["topic:th-season"] });
    const later = (await t.run()).metrics.topics![0];
    assertEquals([later.new, later.key, later.last_at, later.keys], [2, "20261130-1450", NOW - HOUR, ["20261127-1410"]], "the newest new item, the Inbox's too");
    await t.log("th-season", [{ key: first.key, at: NOW - HOUR, mode: "living" }, { key: later.key, at: NOW, mode: "living" }]);
    const quiet = (await t.run(NOW + 60_000)).metrics.topics![0];
    assertEquals([quiet.new, quiet.key], [0, null]);
  } finally {
    await t.close();
  }
});

Deno.test("what cannot be read: a schedule the job cannot use, a list HomeStation fails, notes that fail, an Agent refused", async () => {
  const hs = new FakeHomeStation();
  hs.threads = [
    morning({ schedule: { cron: "0 7 * * *", timezone: "Mars/Olympus" }, paper: PAPER }),
    { ...morning(), id: "th-b", follow: { ...morning().follow, schedule: { cron: "@daily", timezone: "UTC" } } },
  ];
  const t = await setUp(hs);
  try {
    await Deno.writeTextFile(`${t.dir}/bin/notes.json`, "not json");
    const outcome = await t.run();
    const [a, b] = outcome.metrics.topics!;
    assertEquals([outcome.code, a.due, a.new, a.notes, b.due, b.new], [0, null, 0, null, null, 0], outcome.summary);
    assert(a.error!.startsWith("schedule: ") && a.error!.includes("Mars/Olympus") && a.error!.includes("notes: buckyos aiws notes exited"), a.error!);
    assert(b.error!.includes('schedule: no cron the job reads ("@daily")'), b.error!);
    hs.refuse = "reading.list";
    const busy = await t.run();
    assertEquals([busy.code, busy.kind, busy.metrics.topics!.map((x) => x.new)], [1, "transient", [null, null]], busy.summary);
    assert(busy.metrics.topics![0].error!.includes("reading.list: the database is busy"), busy.metrics.topics![0].error!);
  } finally {
    await t.close();
  }
  const other = await setUp(new FakeHomeStation());
  try {
    const refused = await topicScan({
      call: (await connect({ ...other.env, BUCKYOS_OWNER_USER_ID: "bob" }, tools())).call,
      notes: () => Promise.resolve(0),
      dataDir: other.data,
    });
    assertEquals([refused.code, refused.kind, refused.metrics], [1, "auth", { followed: 0, topics: null }], refused.summary);
  } finally {
    await other.close();
  }
});

Deno.test("the job's command line prints its result line, with the notes from `buckyos` on PATH", async () => {
  const hs = new FakeHomeStation();
  hs.threads = [morning({ paper: PAPER, last: { at: NOW - DAY, key: "20261129-0700", canvas_id: "c" } })];
  const t = await setUp(hs, [{ author: "did:bns:bob", updated_at: NOW - HOUR }]);
  try {
    const job = JSON.parse(await Deno.readTextFile(new URL("./job.json", import.meta.url)));
    assertEquals([job.id, job.every_secs, job.timeout_secs <= 600, job.command[0]], ["topic-scan", 900, true, "deno"]);
    const dir = decodeURIComponent(new URL(".", import.meta.url).pathname).replace(/\/$/, "");
    const args = job.command.slice(1).map((w: string) => w.replace("{dir}", dir));
    const env = { ...t.env, BUCKYOS_ROOT: `${t.dir}/no-root`, PATH: `${t.dir}/bin:${Deno.env.get("PATH") ?? ""}` };
    const out = await new Deno.Command(Deno.execPath(), { args, cwd: t.data, env, stdout: "piped", stderr: "piped" }).output();
    const lines = new TextDecoder().decode(out.stdout).trim().split("\n");
    const result = JSON.parse(lines[lines.length - 1]);
    assertEquals([out.code, result.metrics.followed, result.metrics.topics[0].notes, result.metrics.topics[0].keys], [0, 1, 1, ["20261129-0700"]], new TextDecoder().decode(out.stderr));
    assert(typeof result.summary === "string" && !("kind" in result), JSON.stringify(result));
  } finally {
    await t.close();
  }
});

Deno.test("material.ts: a Topic's items short enough to read, its tagged Inbox items, Inbox items by words", async () => {
  const hs = new FakeHomeStation();
  hs.threads = [morning()];
  hs.items = [
    { obj_id: "cyfeed:a", list: "th-ohtani", admitted_at: NOW - 2 * HOUR, opened_at: NOW - HOUR, title: "Ohtani signs again" },
    { obj_id: "cyfeed:b", list: "th-ohtani", admitted_at: NOW - HOUR, title: "Ohtani pitches" },
    { obj_id: "cyfeed:found", admitted_at: NOW - HOUR, tags: ["topic:th-ohtani"] },
    { obj_id: "cyfeed:dodgers", admitted_at: NOW - HOUR, tags: ["dodgers"] },
  ];
  const t = await setUp(hs);
  try {
    const call = (await connect(t.env, tools())).call;
    const got = await material(call, "th-ohtani", { query: "dodgers" });
    assertEquals([got.thread.id, got.thread.follow.template, got.total], ["th-ohtani", "morning", 2]);
    assertEquals(got.items[0], {
      obj_id: "cyfeed:a",
      title: "Ohtani signs again",
      summary: "About Ohtani signs again.",
      source: "News X",
      url: "https://news.example/cyfeed:a",
      joined: NOW - 2 * HOUR,
      opened_at: NOW - HOUR,
      published_at: NOW - 3 * HOUR,
      pictures: [{ object: "cyfile:cyfeed:a-cover", width: 1200, height: 675 }, { object: "cyfile:cyfeed:a-2" }],
    });
    assertEquals([got.items[1].opened_at, got.items[1].text], [undefined, undefined]);
    assertEquals(got.inbox.map((i) => i.obj_id), ["cyfeed:found", "cyfeed:dodgers"]);
    const since = await material(call, "th-ohtani", { since: NOW - 90 * 60_000, text: true, limit: 1 });
    assertEquals([since.total, since.items.length, String(since.items[0].text).length], [1, 1, 3000]);
    const dir = decodeURIComponent(new URL(".", import.meta.url).pathname).replace(/\/$/, "");
    const cli = await new Deno.Command(Deno.execPath(), { args: ["run", "--no-config", "-A", `${dir}/material.ts`, "th-ohtani", "--limit", "1"], env: t.env, stdout: "piped", stderr: "piped" }).output();
    assertEquals(cli.code, 0, new TextDecoder().decode(cli.stderr));
    assertEquals(JSON.parse(new TextDecoder().decode(cli.stdout)).items.map((i: { obj_id: string }) => i.obj_id), ["cyfeed:a"]);
    const usage = await new Deno.Command(Deno.execPath(), { args: ["run", "--no-config", "-A", `${dir}/material.ts`, "th-ohtani", "--since"], env: t.env, stdout: "piped" }).output();
    assertEquals(usage.code, 2);
  } finally {
    await t.close();
  }
});

Deno.test("search.mjs and page.mjs: the result links of an engine's page, or what it shows instead; a page's HTML", async () => {
  const search = (await import("./search.mjs")).default;
  const fakePage = (at: string, anchors: { href: string; text: string }[], body = "") => ({
    goto: () => Promise.resolve(),
    url: () => at,
    title: () => Promise.resolve("results"),
    innerText: () => Promise.resolve(body),
    content: () => Promise.resolve("<html>page</html>"),
    $$eval: (_: string, fn: (as: { href: string; innerText: string }[]) => unknown) => Promise.resolve(fn(anchors.map((a) => ({ href: a.href, innerText: a.text })))),
  });
  const ddg = fakePage("https://html.duckduckgo.com/html/?q=ohtani", [
    { href: "https://duckduckgo.com/l/?uddg=https%3A%2F%2Fnews.example%2Fohtani-signs&rut=x", text: "Ohtani signs a new contract with the Dodgers" },
    { href: "https://duckduckgo.com/l/?uddg=https%3A%2F%2Fnews.example%2Fohtani-signs&rut=y", text: "Ohtani signs a new contract with the Dodgers" },
    { href: "https://duckduckgo.com/settings", text: "Settings of the search engine page" },
    { href: "https://other.example/x", text: "short" },
    { href: "https://mlb.example/news/ohtani", text: "  Ohtani   pitches seven innings  " },
  ]);
  assertEquals(await search({ page: ddg, args: { url: "x" } }), {
    url: "https://html.duckduckgo.com/html/?q=ohtani",
    title: "results",
    results: [{ url: "https://news.example/ohtani-signs", title: "Ohtani signs a new contract with the Dodgers" }, { url: "https://mlb.example/news/ohtani", title: "Ohtani pitches seven innings" }],
  });
  const blocked = await search({ page: fakePage("https://www.bing.com/search?q=x", [], "Please   solve the challenge below"), args: { url: "x" } });
  assertEquals([blocked.results, blocked.text], [[], "Please solve the challenge below"]);
  const page = (await import("./page.mjs")).default;
  assertEquals(await page({ page: fakePage("https://a.example/", []), args: { url: "https://a.example/" } }), { url: "https://a.example/", html: "<html>page</html>" });
});
