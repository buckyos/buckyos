// site — the Spider library of the user this Agent works for.
// 配方骨架同 gen_image.ts：库在 HomeStation 声明的用户桶 `user/homestation/<user>/spider` 里，
// 规则见 design/opendan/protocol/Personal Site Protocol.md（Spider Library Protocol），读写和流水线在 lib/site/。

import { portableName } from "buckyos";
import { agentServiceAccess, callAgentService, serviceError } from "../lib/agent_service.ts";
import { bailArgError, consumeCommon, flagInt, parseArgvOrExit, requireString } from "../lib/cli.ts";
import { aiccModel, MeteredModel } from "../lib/model.ts";
import { contentTypeOf, errorCode } from "../lib/reflow.ts";
import { initRuntime } from "../lib/runtime.ts";
import type { AiccRuntime } from "../lib/runtime.ts";
import {
  emit,
  emitAndExit,
  errorResult,
  EXIT_AICC_FAILED,
  EXIT_ARG_ERROR,
  EXIT_IO_FAILED,
  EXIT_SUCCESS,
  successResult,
} from "../lib/result.ts";
import type { JsonValue } from "../lib/types.ts";
import { captureArticle, savedPage } from "../lib/site/capture.ts";
import type { CaptureReport, SavedPage } from "../lib/site/capture.ts";
import { agentBrowser, Net, recordedBrowser } from "../lib/site/extract.ts";
import { describeRule, describeRuleTest, feedRule, homestation, hsSourcesReport } from "../lib/site/homestation.ts";
import type { HomeStation, Rule } from "../lib/site/homestation.ts";
import { findResize } from "../lib/site/images.ts";
import { dirStore } from "../lib/site/local.ts";
import { getSource, putSource, readSourcePackage, removeSource, sourceEntry } from "../lib/site/packages.ts";
import { syncSource } from "../lib/site/pipeline.ts";
import { PreviewError, servePreview } from "../lib/site/preview.ts";
import type { Preview } from "../lib/site/preview.ts";
import type { SyncReport } from "../lib/site/pipeline.ts";
import { compactReading, recentReading } from "../lib/site/reading.ts";
import { createReader, recordedReader } from "../lib/site/read.ts";
import type { RecordReader } from "../lib/site/read.ts";
import {
  articleAddress,
  displayState,
  isAppInstanceId,
  isSourceId,
  MAX_GARDENS,
  MAX_UPGRADES,
  SiteBucket,
  sourceOfUrl,
} from "../lib/site/store.ts";
import type { SiteStore } from "../lib/site/store.ts";
import { createTranslator } from "../lib/site/translate.ts";
import { describeThings, takeThings } from "../lib/site/things.ts";
import type { ThingsAnswer, ThingsReport } from "../lib/site/things.ts";
import { describeVisits } from "../lib/site/visits.ts";
import type { VisitsAnswer } from "../lib/site/visits.ts";
import { FOUND_SOURCE, SiteError, SPIDER_KEY, SPIDER_SCHEMA, spiderBucketId } from "../lib/site/types.ts";
import type { Feed, Garden, SourceEntry, SourceState, Spider, Upgrade } from "../lib/site/types.ts";

const TOOL = "site";
const DEFAULT_TIME_LIMIT_S = 480;
const TRY_LIMIT = 3;
const FIXTURES_DIR = "fixtures";
const FIXTURES_INDEX = "index.json";

export const HELP = `Usage: site <subcommand> [args]

The Spider library of the user this Agent works for: the websites the user
reads, fetched by a program per source, translated into the library's
language and handed to the user's HomeStation, whether or not anything is
running. Gardens (the user's own garden Apps) read the sources granted to
them through HomeStation. Everything is in the user's bucket
user/homestation/<user>/spider; the contract is
design/opendan/protocol/Personal Site Protocol.md (Spider Library Protocol).

  site init [--language ..] [--topics a,b,c] [--owner-did <did>]
                                    make the library (spider.json); one that exists is left as it is
  site status [--json]              every source with its state and last sync, the gardens, open
                                    upgrade requests
  site match <url>                  an article of the library, the source the URL belongs to, or
                                    neither
  site config get [<path>]          read spider.json or one field of it
  site config set <path> <json>     change one field: language, topics, sources.<id>.<field>,
                                    reading.enabled, limits.<name>, maintainer
  site source put <dir> [--state preparing|active|failed] [--note ..] [--for ..] [--goal <goal_id>]
                                    check the source package in <dir>, store it as the next
                                    version and update its entry in spider.json. A new entry says
                                    who added it: goal:<goal_id> with --goal (or $OPENDAN_GOAL_ID),
                                    else work:<session> or session:<session>. --for: what it was
                                    added for, one line (the topic a goal added it for); --note:
                                    why it failed
  site source list                  the sources, their package versions, who added them and what for
  site source get <id> <dir>        copy the current package of a source into <dir> (new or empty)
  site source rm <id>               take a source out of the library and of every garden, and remove
                                    its package and feed
  site garden grant <AppInstanceId> --sources a,b [--login] [--title ..]
                                    let a garden App of the user read these sources, instead of
                                    what it had. The App is installed for the user and its AppDoc
                                    categories declare garden (["web", "garden"]). The App: its
                                    AppInstanceId (garden-news.<owner>.bns.did@<user>), its AppId,
                                    its AppDID (did:bns:garden-news.<owner>) or, for a did:bns:
                                    owner, its name (garden-news). --login: its visitors other than
                                    the user may also read the sources that need the user's login.
                                    At most ${MAX_GARDENS} gardens. A source that brings in orders,
                                    mails or the user's calendar is never granted. Only when the
                                    user asked for it
  site garden revoke <AppInstanceId>
                                    the garden reads nothing any more (also when its App is gone)
  site garden ls                    the gardens and what each may read; the user's garden Apps
                                    with no grant, and grants whose App is not a garden any more
  site try <dir> [--limit 3] [--no-translate] [--fixtures] [--record] [--out <dir>]
                                    run the package without the bucket: extract, check, records,
                                    images and translation into a local directory, and say what
                                    the check found. --fixtures: ctx.read and ctx.browser answer
                                    with what is kept in fixtures/read/ and fixtures/browser/;
                                    --record keeps their answers there
  site sync <source> [--dir <package>] [--time-limit <seconds>] [--no-translate]
                                    one full sync of a source; without --dir the package comes
                                    from the bucket
  site capture <url> [--file <page>] [--tags a,b] [--no-translate]
                                    one public page found outside the sources (a search result):
                                    its text (the first 12000 characters), translated, stored as an
                                    article of the reserved source _found and handed to the user's
                                    HomeStation, --tags in its FeedObject besides its topics (at
                                    most 13, 64 characters each). The same address again gives the
                                    article stored, or its next version when the page changed or a
                                    tag is new; the article of a source stays as it is (stored:
                                    source). No article text: fails as program; open the page with
                                    agent-browser and give what agent-browser run printed for a
                                    script that returns { url: page.url(), html: await
                                    page.content() } (or the HTML) with --file. A page behind a
                                    sign-in or a paywall fails as auth: it is not captured. Articles
                                    of _found are kept 30 days (180 when read) and as long as
                                    HomeStation holds them. A page whose JSON-LD says it is a
                                    product or an event becomes a record of _found instead
                                    (section page; the same page again: changed only when the
                                    thing changed, e.g. its price), handed over with the record
  site preview <garden dir> [--data <dir>] [--port <n>]
                                    serve the garden's web/ on this machine, with the data of
                                    --data (what site try wrote) or of the bucket, the way
                                    HomeStation's read API gives it
  site upgrade open <id> --title .. --summary .. --file <path> [--source <id>] [--goal <id>]
  site upgrade close <id>           the upgrade was made; the notification the Goal sent for it
                                    (key upgrade:<goal_id>:<id>) is withdrawn as resolved
  site upgrade dismiss <id>         the user said no to it
  site upgrade list                 upgrade requests: what a Goal asks the user to have rebuilt
  site reading [--days 7] [--json]  what the user read lately
  site reading --compact            fold the reports of the garden pages into reading.json; several
                                    reports of one opening (same article, same opened_at) count
                                    as one
  site visits [--days 7] [--json]   what the user looked at in this Agent's browser: per host and
                                    per page (address without query, title), visits, time spent,
                                    last time; says when the user switched the recording off
  site things [--days 7]            the products and events the user looked at in this Agent's
                                    browser (schema.org JSON-LD of the pages, recorded with the
                                    visits and under their switch) as records of _found, section
                                    page, one a page, as site capture takes such a page; the first
                                    run takes the last days, each run after from where the one
                                    before ended
  site hs-sources [--json]          the sources the user's HomeStation fetches by itself (RSS,
                                    websites), and those failing for more than 6 hours
  site rules ls [--list feed|th-<id>] [--json]
                                    the filtering rules of the user's HomeStation: which objects of
                                    its Inbox go into the default Feed (feed) or an AI Thread
                                    (th-<id>)
  site rules put <file|->           store a rule, a JSON object (- reads it from stdin):
                                    { id?, list, when: { sources?, publishers?, tags_all?, tags_any?,
                                    keywords_any?, exclude_keywords?, within_days? },
                                    scan?: { criterion } }; without id it is a new one. Says how
                                    many objects it took in now
  site rules test <file|->          what the rule would take in now and how many wait for a scan;
                                    nothing is written
  site rules rm <id>                remove a rule; what it took in stays where it is
  site rules feed <source>          everything of a source goes into the default Feed: one rule,
                                    unless there is one that does it already

A source package is a directory:
  source.json   { "schema": "buckyos.site.source/1", "id": "news-example-com", "title": "..",
                  "home_url": "https://news.example.com/", "match": [ { "host": "news.example.com" } ],
                  "lang": "ja", "kind": "news" | "blog" | "forum", "needs": "http" | "browser" | "login",
                  "every_secs": 1800, "max_new": 20, "keep_days": 30, "comments": 10,
                  "check": { "min_chars": 200, "median_ratio": 0.3, "max_replacement": 0.01 } }
                the four numbers and check are optional
  extract.ts    export default async function extract(ctx) -> { list, items, state?, records?, sections? }
                ctx: source, state, limit, known(url), log(text),
                     fetch(url, { conditional?, headers? }) -> { status, url, text, notModified, headers },
                     html(text), xml(text), blocks(element, baseUrl) -> { blocks, links },
                     feed(text) -> [ { url, title, published_at?, summary?, image?, content_html?,
                                       comments_url? } ]   RSS 1.0 / 2.0 and Atom,
                     browser(url | null, "script.mjs", args?)   only when needs is browser or login,
                     jsonld(doc, baseUrl?) -> [record]   schema.org Product / Offer / Event of a page,
                     ics(text) -> [record]   the VEVENTs of an iCalendar file,
                     mail(raw) -> record   a mail from its original (RFC 5322),
                     read(type, element | text) -> record   a model reads one product | order |
                       event | email (tokens count against limits.model_tokens_per_day; when
                       they are used up it throws budget)
                list: every entry the source lists now, { url, title, published_at?, summary?, image? }
                items: the articles fetched now, at most ctx.limit, none that ctx.known(url) says
                       the library has: { url, title, lang?, published_at?, byline?, summary?,
                       blocks: [ { type: "p"|"h2"|"h3"|"quote"|"li"|"code", text } | { type: "img", url, alt? }
                                 | { type: "table", rows } ], comments?: [ { author?, at?, text } ],
                       links?: [ { url, text } ] }
                records: what was seen as things, [ { type: "product"|"order"|"event"|"email",
                       section: "page"|"search"|"cart"|"wishlist"|"orders"|"calendar"|"listing"|
                       "inbox"|"sent", data (the noun's JSON: cyprod / cyorder / cyevent / cymail
                       of CYFS 标准对象, money in minor units, pictures as URLs in images),
                       images?, body_blocks?, raw? (a mail's original), documents? (an order's
                       { kind, url | content_base64, number?, issued_on?, name?, mime? }),
                       gone? (the source says it is gone), via? } ]
                sections: [ { section, complete: true, window?: { from, to } } ]: the places listed
                       completely this time; a thing seen there before and missing now is removed
                       (a calendar only within window; search, orders, inbox, sent never)
                to fail: throw new SiteError("auth" | "transient" | "program", message)
                it imports nothing but files of the package
  fixtures/     real pages for site try --fixtures; index.json maps each URL to its file
                (site try --record writes both); read/ and browser/ keep the answers of
                ctx.read and ctx.browser
  NOTES.md      how the source is read, how to check it, what goes wrong

A sync publishes an article only when it passed the check (a title, a body that is long enough
and not garbled, not the same as two others), its images are stored and it is translated. When
more than half of a run fails the check, or a list that had entries is empty, nothing is
published and the source shows as failed. What was fetched and could not be published yet
(translation budget used up, no model, a translation that went wrong, an image that did not come,
time) waits in the working directory and is published by a later sync. Every article published
is handed to the user's HomeStation (capture.put), which files it in its Inbox; what HomeStation
did not take waits in the working directory and goes first next time. The daily clean-up keeps
the articles HomeStation still holds or whose pictures it still shows (capture.held); what the
Agent may not delete is set to expire instead.

A record is one thing (a product, an order, an event, a mail): _data/r/<type>/<id>.json keeps its
chains (source and section), its latest version and up to 200 versions; its files are under
_data/rf/. A sync writes a FeedObject only when something happened: added (first seen there, or
again after it was removed), changed (the thing's ObjId changed) or removed (gone, or missing from
a section listed completely); the feed lists them with type, act, record and section. Products
and events are handed to HomeStation with the noun (wrapped); orders and mails stay in the
library. When more than half of the things seen before changed in one same field, nothing is
published and the run fails as program: leave that field out. Records are kept 180 days after
last seen (products), 2 years (orders), a year after the event or after last seen (mails).

As a Goal job (\$OPENDAN_JOB_RUN_ID is set), site sync, site reading --compact, site things and
site hs-sources print the job's result line { "summary", "kind"?, "metrics" } as the last line of stdout, keep
their state in the working directory, and site sync counts the model tokens in
\$OPENDAN_USAGE_LOG and stays within \$OPENDAN_MODEL_BUDGET and the library's
limits.model_tokens_per_day. Elsewhere they keep their state in .site-job/ of the working
directory.

  site sync               metrics { listed, new, published, rejected, images, tokens, ms,
                          pending, pending_reason, hs_sent, hs_pending, records, read_tokens }:
                          records is how many acts of records it wrote, read_tokens the model
                          tokens ctx.read used (part of tokens); pending is how many
                          fetched articles are not published yet, pending_reason why (null,
                          translate_budget, translate_config, translate_failed, images or time);
                          hs_sent how many HomeStation took in this run, hs_pending how many wait
                          for it; kind is auth, program or transient when the run failed, budget
                          when it passed and translation or ctx.read was refused
  site reading --compact  metrics { records, opens_7d, dwell_ms_7d, articles_7d, profile };
                          profile is "tags:<a>,<b>,<c>;sources:<x>,<y>,<z>", the three most read
                          tags and sources of the last 7 days by time spent: the same line for
                          the same reading
  site things             metrics { pages, records, unchanged, skipped, enabled }: records is how
                          many acts it wrote; enabled is false when the user switched the
                          recording off; kind is transient when HomeStation was not reached (the
                          pages not taken are taken next run)
  site hs-sources         metrics { sources, failing_6h, failing_3d, failing: [ { id, title, kind,
                          since, error } ] }: failing lists at most 20 sources failing for more than
                          6 hours, longest first; since is when the source last fetched (for one
                          that never did, when it was first seen failing)

  agent-session goal job put src-<source> --goal <goal_id> --dir <package> \\
      --command "site sync <source> --dir {dir}" --every <every_secs> --timeout 600
  agent-session goal job put site-reading --goal <goal_id> --dir <dir> \\
      --command "site reading --compact" --every 3600
  agent-session goal job put hs-sources --goal <goal_id> --dir <dir> \\
      --command "site hs-sources" --every 1800
  agent-session goal job put site-things --goal <goal_id> --dir <dir> \\
      --command "site things" --every 3600
      (<dir>: a directory with one file in it, say a README telling what the job does; a job
      is not installed from an empty directory)

An Agent in read-only mode cannot write the user's bucket and so cannot keep the library: writes
fail with permission_denied. Keep what you made in the working directory and report it.

Exit codes: 0 done (site sync: the run passed the check, also when translation was refused or
HomeStation did not answer), 1 bad arguments or an invalid package, 2 the service refused or
failed, or the sync or the capture failed (site capture => program | auth | transient | budget |
config; transient also when the article was stored and HomeStation did not take it: the same
site capture again sends it), 5 local file error.`;

const BOOLEAN_FLAGS = ["no-translate", "fixtures", "record", "compact", "login"];
const VALUE_FLAGS = [
  "title", "language", "topics", "owner-did", "state", "note", "for", "limit", "out", "dir", "time-limit", "data", "port",
  "summary", "file", "source", "goal", "days", "sources", "list", "tags",
];
const LOCAL_ERRORS = ["NotFound", "PermissionDenied", "AlreadyExists", "IsADirectory", "NotADirectory", "NotCapable"];

const isJob = () => !!Deno.env.get("OPENDAN_JOB_RUN_ID");
const log = (message: string) => console.error(`site: ${message}`);

function usage(message: string): never {
  bailArgError(TOOL, `${message} (site --help lists the subcommands)`);
}

// --json: the summary is the detail, for a caller that reads only the summary.
let summaryAsJson = false;

function done(title: string, summary: string, detail: unknown): never {
  emitAndExit(
    successResult(TOOL, `${TOOL} ${title} => done`, summaryAsJson ? JSON.stringify(detail) : summary, detail as JsonValue),
    EXIT_SUCCESS,
  );
}

// The last stdout line of a command that runs as a Goal job (Agent State Protocol §9.9).
function jobDone(result: { summary: string; kind?: string; metrics?: unknown }, exitCode: number): never {
  console.log(JSON.stringify(result));
  Deno.exit(exitCode);
}

// Every failure ends here. `job`: the command is run as a Goal job (`site sync`, `site reading --compact`, `site things`,
// `site hs-sources`).
function bail(err: unknown, context: { write?: boolean; job?: boolean } = {}): never {
  const message = err instanceof Error ? err.message : String(err);
  // A Deno file error has a `code` of its own (ENOENT); the name is what tells it from a service's.
  const local = err instanceof Error && LOCAL_ERRORS.includes(err.name);
  const code = local ? undefined : errorCode(err);
  const bad = err instanceof SiteError && err.kind === "invalid";
  if (context.job) {
    const refused = bad || local || code === "permission_denied" || code === "bucket_not_found";
    jobDone({ summary: message, kind: refused ? "program" : "transient" }, bad ? EXIT_ARG_ERROR : EXIT_AICC_FAILED);
  }
  if ((err as { runtimeInit?: boolean } | null)?.runtimeInit) {
    emitAndExit(errorResult(TOOL, `${TOOL} => runtime_init_failed`, message, { error: message }), EXIT_AICC_FAILED);
  }
  if (bad) {
    const problems = (err as { problems?: string[] }).problems;
    emitAndExit(
      errorResult(TOOL, `${TOOL} => invalid`, message, { error: message, ...(problems ? { problems } : {}) }),
      EXIT_ARG_ERROR,
    );
  }
  if (code === "permission_denied" && context.write) {
    const summary =
      "this Agent may not write the user's bucket (its permission mode is read-only), so it cannot keep the Spider library. Keep what you made in the working directory and report it.";
    emitAndExit(
      errorResult(TOOL, `${TOOL} => permission_denied`, summary, { error: message, error_code: code }),
      EXIT_AICC_FAILED,
    );
  }
  if (code === "bucket_not_found") {
    const summary =
      "this Zone has no bucket for the Spider library: its HomeStation service does not declare the spider bucket";
    emitAndExit(errorResult(TOOL, `${TOOL} => no_bucket`, summary, { error: message, error_code: code }), EXIT_AICC_FAILED);
  }
  if (local) emitAndExit(errorResult(TOOL, `${TOOL} => io_failed`, message, { error: message }), EXIT_IO_FAILED);
  emitAndExit(
    errorResult(TOOL, `${TOOL} => failed`, message, { error: message, ...(code ? { error_code: code } : {}) }),
    EXIT_AICC_FAILED,
  );
}

interface Opened {
  runtime: AiccRuntime;
  bucket: SiteBucket;
  /** Who a change of this run is by: the Agent, or the user outside an Agent runtime. */
  by: string;
}

async function open(): Promise<Opened> {
  let runtime: AiccRuntime;
  try {
    runtime = await initRuntime();
  } catch (err) {
    throw Object.assign(err instanceof Error ? err : new Error(String(err)), { runtimeInit: true });
  }
  const store = runtime.buckyos.getBucketClient() as unknown as SiteStore;
  return {
    runtime,
    bucket: new SiteBucket(store, spiderBucketId(runtime.ownerUserId)),
    by: Deno.env.get("OPENDAN_AGENT_DID") || runtime.userId,
  };
}

/** The owner's HomeStation, reached with this runtime's session (`home` is the owner). */
function homestationOf(runtime: AiccRuntime): HomeStation {
  // deno-lint-ignore no-explicit-any
  return homestation((runtime.buckyos as any).getServiceRpcClient("homestation"), runtime.ownerUserId);
}

// One operation on the library in the bucket: runtime, operation, one AgentToolResult.
async function inSite(
  title: string,
  context: { write?: boolean },
  operation: (opened: Opened) => Promise<{ summary: string; detail: unknown }>,
): Promise<never> {
  let out;
  try {
    out = await operation(await open());
  } catch (err) {
    bail(err, context);
  }
  done(title, out.summary, out.detail);
}

const when = (ms: number | null) => ms ? new Date(ms).toISOString() : "never";

// The DID of the user the articles are published as. control-panel tells an Agent's App token (and the
// user's own session) who the owner is with `owner.context`; `user.get` is the older way.
async function ownerDid(runtime: AiccRuntime): Promise<string> {
  // deno-lint-ignore no-explicit-any
  const panel = (runtime.buckyos as any).getServiceRpcClient("control-panel");
  const failures: string[] = [];
  const isDid = (value: unknown): value is string => typeof value === "string" && value.startsWith("did:");
  try {
    const context = await panel.call("owner.context", {});
    if (isDid(context?.owner_did)) return context.owner_did;
    failures.push("owner.context names no owner_did");
  } catch (err) {
    failures.push(`owner.context: ${(err as Error).message}`);
  }
  try {
    const user = await panel.call("user.get", { user_id: runtime.ownerUserId });
    const did = user?.local_profile?.did ?? user?.profile?.did ?? user?.did_document?.id;
    if (isDid(did)) return did;
    failures.push("user.get has no DID for the user");
  } catch (err) {
    failures.push(`user.get: ${(err as Error).message}`);
  }
  throw new SiteError(
    "invalid",
    `control-panel does not tell the DID of ${runtime.ownerUserId} (${failures.join("; ")}): pass --owner-did <did>`,
  );
}

export async function siteStatus(bucket: SiteBucket, spider: Spider) {
  const sources = [];
  for (const source of spider.sources) {
    const feed = await bucket.feed(source.id).catch(() => null);
    sources.push({
      id: source.id,
      title: source.title,
      state: displayState(spider, source, feed),
      version: source.version,
      every_secs: source.every_secs,
      note: source.note,
      added_by: source.added_by,
      added_for: source.added_for ?? null,
      checked_at: feed?.status.checked_at ?? null,
      published_at: feed?.status.published_at ?? null,
      items: feed?.items.length ?? 0,
      error: feed?.status.error ?? null,
      pending: feed?.status.pending ?? null,
      login_url: feed?.status.login_url ?? null,
    });
  }
  const detail = {
    language: spider.language,
    owner_did: spider.owner_did,
    topics: spider.topics,
    maintainer: spider.maintainer,
    sources,
    gardens: spider.gardens,
    upgrades: spider.upgrades.filter((upgrade) => upgrade.state === "open"),
    updated_at: spider.updated_at,
  };
  const gardens = Object.entries(spider.gardens);
  const lines = [
    `the Spider library (${spider.language}), ${
      spider.maintainer ? `kept by ${spider.maintainer.agent} (goal ${spider.maintainer.goal_id})` : "no maintainer"
    }, ${gardens.length} garden(s)`,
    ...sources.map((source) =>
      `${source.id}  ${source.state}  package ${source.version ?? "none"}  ${source.items} article(s)  checked ${
        when(source.checked_at)
      }` +
      (source.error ? `  last error (${source.error.kind}): ${source.error.message}` : "") +
      (source.pending ? `  waiting: ${source.pending.count} (${source.pending.reason})` : "") +
      (source.note ? `  note: ${source.note}` : "")
    ),
    ...(sources.length ? [] : ["no sources yet"]),
    ...gardens.map(([id, garden]) => describeGarden(id, garden)),
    ...detail.upgrades.map((upgrade) =>
      `upgrade ${upgrade.id}${upgrade.source ? ` (${upgrade.source})` : ""}: ${upgrade.title} — ${upgrade.file}`
    ),
  ];
  return { summary: lines.join("\n"), detail };
}

const describeGarden = (id: string, garden: Garden) =>
  `garden ${id} "${garden.title}": ${garden.sources.join(", ") || "no sources"}${
    garden.login ? ", login sources for every visitor" : ""
  }`;

/**
 * The AppInstanceId of one of the owner's garden Apps: given whole, or as its
 * AppId (`garden-news.alice.bns.did`), its AppDID (`did:bns:garden-news.alice`)
 * or its name (`garden-news`: the template names a garden
 * `did:bns:<name>.<owner>`, which needs an owner of `did:bns:`).
 */
export function gardenInstanceId(input: string, owner: { user: string; did: string }): string {
  let id = input.trim();
  if (id.startsWith("did:bns:")) id = `${id.slice("did:bns:".length)}.bns.did`;
  if (!id.includes("@")) {
    if (!id.includes(".")) {
      const name = /^did:bns:([a-z0-9.-]+)$/.exec(owner.did)?.[1];
      if (!name) {
        throw new SiteError(
          "invalid",
          `${input} is only a name and ${owner.did} is no did:bns: name: give the garden App's AppId (the "did" of its dapp_meta/app.json as a host name) or <app id>@${owner.user}`,
        );
      }
      id = `${id}.${name}.bns.did`;
    }
    id = `${id}@${owner.user}`;
  }
  if (!isAppInstanceId(id) || !id.endsWith(`@${owner.user}`)) {
    throw new SiteError(
      "invalid",
      `${input} is not a garden App of ${owner.user}: <app id>@${owner.user}, as garden-news.<owner>.bns.did@${owner.user}`,
    );
  }
  return id;
}

/** What a garden App declares in its AppDoc `categories`, after `web` (design/pikg/types.md). */
export const GARDEN_CATEGORY = "garden";

/** A row of control-panel `apps.list`, as far as `site garden` looks at it. */
export interface ListedApp {
  app_instance_id: string;
  categories?: string[] | null;
}

function listedApps(listed: unknown): ListedApp[] {
  const apps = (listed as { apps?: unknown } | null)?.apps;
  return (Array.isArray(apps) ? apps : []).filter((app): app is ListedApp =>
    !!app && typeof app === "object" && typeof (app as ListedApp).app_instance_id === "string"
  );
}

const declaresGarden = (app: ListedApp) => (app.categories ?? []).includes(GARDEN_CATEGORY);

/** The AppInstanceIds of the user's garden Apps among the rows of `apps.list`: by their categories, not their names. */
export function gardenApps(listed: unknown, user: string): string[] {
  return listedApps(listed).filter((app) => app.app_instance_id.endsWith(`@${user}`) && declaresGarden(app))
    .map((app) => app.app_instance_id);
}

/** Why the App `id` may not be granted sources, or null: it is installed and declares the category `garden`. */
export function notAGarden(listed: unknown, id: string): string | null {
  const app = listedApps(listed).find((app) => app.app_instance_id === id);
  if (!app) return `${id} is not installed: install the garden App first (buckyos_dev_release), then grant it`;
  if (!declaresGarden(app)) {
    return `${id} does not declare itself a garden: its dapp_meta/app.json needs "categories": ["web", "${GARDEN_CATEGORY}"], in a new version installed over it`;
  }
  return null;
}

/** The user's Apps as control-panel lists them (`apps.list`, with this runtime's session). */
async function listApps(runtime: AiccRuntime): Promise<unknown> {
  // deno-lint-ignore no-explicit-any
  return await (runtime.buckyos as any).getServiceRpcClient("control-panel").call("apps.list", {});
}

/** What of a source's feed only the user may read: orders, mails, the user's own calendar (§6.5); null when none. */
export function privateRecords(feed: Feed | null): string | null {
  const items = feed?.items ?? [];
  if (items.some((item) => item.type === "order")) return "orders";
  if (items.some((item) => item.type === "email")) return "mails";
  if (items.some((item) => item.type === "event" && item.section === "calendar")) return "the user's calendar";
  return null;
}

/** Lets a garden App (its AppInstanceId) read `sources` instead of what it had. */
export function grantGarden(
  spider: Spider,
  id: string,
  grant: { sources: string[]; login: boolean; title?: string; by: string; now: number },
): { id: string; garden: Garden } {
  const missing = grant.sources.filter((source) => !spider.sources.some((entry) => entry.id === source));
  if (missing.length) throw new SiteError("invalid", `the library has no source ${missing.join(", ")}`);
  if (!spider.gardens[id] && Object.keys(spider.gardens).length >= MAX_GARDENS) {
    throw new SiteError("invalid", `the library has ${MAX_GARDENS} gardens already: revoke one first`);
  }
  const garden: Garden = {
    title: grant.title ?? spider.gardens[id]?.title ?? id.split(/[.@]/)[0],
    sources: [...new Set(grant.sources)],
    login: grant.login,
    granted_at: grant.now,
    granted_by: grant.by,
  };
  spider.gardens[id] = garden;
  return { id, garden };
}

// `site visits` and `site things` ask this Agent's own Agent Service, which only a session on the Agent's runtime reaches.
function noBrowser(why: string, command = "visits"): never {
  const message = `what the user looked at is kept by this Agent's own browser service, which is not reachable from this runtime: ${why}`;
  if (command === "things" && isJob()) jobDone({ summary: message, kind: "program" }, EXIT_AICC_FAILED);
  emitAndExit(errorResult(TOOL, `${TOOL} ${command} => no_browser`, message, { error: why }), EXIT_AICC_FAILED);
}

/** Settles an upgrade request: `closed` once the upgrade was made, `dismissed` when the user declined it. */
export function decideUpgrade(spider: Spider, id: string, state: "closed" | "dismissed", now: number = Date.now()): Upgrade {
  const found = spider.upgrades.find((upgrade) => upgrade.id === id);
  if (!found) throw new SiteError("invalid", `there is no upgrade request ${id}`);
  found.state = state;
  found.decided_at = now;
  return found;
}

export async function withdrawUpgradeNotice(
  upgrade: Upgrade,
  agent: string | undefined,
  call: (<T>(method: string, params: unknown) => Promise<T>) | null,
  session?: string,
): Promise<string> {
  if (!call || !agent) return "its notification stays: this session does not reach the Agent Service";
  try {
    const sent = await call<{ notify_id: string }>("notify.send", {
      request: {
        to_user: "",
        kind: "notice",
        level: "quiet",
        prompt: { title: upgrade.title },
        source: {
          goal_id: upgrade.goal_id,
          link: `/?agent_browser=${agent}&upgrade=${upgrade.id}`,
          ...(session ? { session_id: session } : {}),
        },
        idempotency_key: `upgrade:${upgrade.goal_id}:${upgrade.id}`,
      },
    });
    await call("notify.cancel", { notify_id: sent.notify_id, reason: "resolved" });
    return "its notification is withdrawn as resolved";
  } catch (err) {
    return `its notification stays: ${serviceError(err).message}`;
  }
}

const SOURCE_FIELDS = ["title", "every_secs", "max_new", "keep_days", "comments", "state", "note"];

// The object a config path's last segment is a field of.
export function configParent(spider: Spider, path: string): { parent: Record<string, unknown>; field: string } {
  const [head, ...rest] = path.split(".");
  const root = spider as unknown as Record<string, unknown>;
  const at = (parent: unknown, field: string) => ({ parent: parent as Record<string, unknown>, field });
  if (["language", "topics", "maintainer"].includes(head) && !rest.length) return at(root, head);
  if (head === "reading" && rest.length === 1 && rest[0] === "enabled") return at(spider.reading, rest[0]);
  if (head === "limits" && rest.length === 1) return at(spider.limits, rest[0]);
  if (head === "sources" && rest.length === 2 && SOURCE_FIELDS.includes(rest[1])) {
    const source = spider.sources.find((entry) => entry.id === rest[0]);
    if (!source) throw new SiteError("invalid", `the library has no source ${rest[0]}`);
    return at(source, rest[1]);
  }
  throw new SiteError(
    "invalid",
    `${path} is not a field site config changes: language, topics, sources.<id>.<${
      SOURCE_FIELDS.join("|")
    }>, reading.enabled, limits.<name>, maintainer (gardens: site garden)`,
  );
}

export function configValue(spider: Spider, path: string): unknown {
  let value: unknown = spider;
  for (const segment of path.split(".")) {
    if (Array.isArray(value)) value = value.find((entry) => entry?.id === segment);
    else value = (value as Record<string, unknown> | null | undefined)?.[segment];
    if (value === undefined) throw new SiteError("invalid", `spider.json has no ${path}`);
  }
  return value;
}

// ── site try: fixtures ─────────────────────────────────────────────────────

type FixtureIndex = Record<string, string>;

async function fixtureFetcher(dir: string): Promise<typeof fetch> {
  let index: FixtureIndex;
  try {
    index = JSON.parse(await Deno.readTextFile(`${dir}/${FIXTURES_DIR}/${FIXTURES_INDEX}`));
  } catch (err) {
    throw new SiteError(
      "invalid",
      `--fixtures needs ${FIXTURES_DIR}/${FIXTURES_INDEX} in the package, a map of URL to file (site try --record writes it): ${
        (err as Error).message
      }`,
    );
  }
  return async (input) => {
    const file = index[String(input)];
    if (!file) return new Response("not among the fixtures", { status: 404 });
    return new Response(await Deno.readFile(`${dir}/${FIXTURES_DIR}/${file}`) as BodyInit, {
      headers: { "content-type": contentTypeOf(file) },
    });
  };
}

// The fixture file of a page: named after its URL, storable on every host, not another URL's.
export function fixtureName(url: URL, ext: string, index: FixtureIndex): string {
  const base = `${url.host}${url.pathname}${url.search}`.replace(/[^a-zA-Z0-9.-]+/g, "_").replace(/^_+|_+$/g, "")
    .replace(new RegExp(`\\.${ext}$`), "").slice(0, 80);
  const taken = new Set(Object.entries(index).flatMap(([known, file]) => known === url.href ? [] : [portableName.fold(file)]));
  let name = portableName.fix(`${base}.${ext}`);
  for (let n = 2; taken.has(portableName.fold(name)); n += 1) name = portableName.fix(`${base}-${n}.${ext}`);
  return name;
}

// Keeps every page the extractor reads as a fixture of the package.
function recordingFetcher(dir: string, index: FixtureIndex): typeof fetch {
  const kinds: [RegExp, string][] = [[/xml|rss|atom/, "xml"], [/html/, "html"], [/json/, "json"], [/^text\//, "txt"]];
  return async (input, init) => {
    const response = await fetch(input, init);
    const type = response.headers.get("content-type") ?? "";
    const ext = kinds.find(([pattern]) => pattern.test(type))?.[1];
    if (response.status !== 200 || !ext) return response;
    const name = fixtureName(new URL(String(input)), ext, index);
    await Deno.mkdir(`${dir}/${FIXTURES_DIR}`, { recursive: true });
    await Deno.writeFile(`${dir}/${FIXTURES_DIR}/${name}`, new Uint8Array(await response.clone().arrayBuffer()));
    index[String(input)] = name;
    return response;
  };
}

export function describeSync(report: SyncReport): string {
  return [
    report.summary,
    ...report.published.map((article) =>
      `  published ${article.id} rev ${article.rev}: ${article.title} — ${article.chars} chars, ${article.blocks} block(s), ${article.images} image(s)${
        article.missing_images ? ` (${article.missing_images} missing)` : ""
      }, ${article.comments} comment(s)${article.tags.length ? `, tags ${article.tags.join(" ")}` : ""}`
    ),
    ...report.records.map((record) =>
      `  ${record.act} ${record.type} ${record.id} (${record.section}, record ${record.record}): ${record.title}${record.summary ? ` — ${record.summary}` : ""}`
    ),
    ...report.rejected.map((entry) => `  rejected ${entry.url}: ${entry.reason}`),
    `  ${report.requests} request(s)${report.not_modified ? `, ${report.not_modified} not modified` : ""}, ${
      report.metrics.tokens
    } model token(s)${report.metrics.read_tokens ? ` (${report.metrics.read_tokens} by ctx.read)` : ""}, ${Math.round(report.metrics.ms / 100) / 10}s`,
  ].join("\n");
}

function translatorFor(runtime: AiccRuntime, spider: Spider, dataDir: string) {
  const model = new MeteredModel(aiccModel(runtime.buckyos.getAiccClient()));
  const dailyCap = spider.limits.model_tokens_per_day;
  return {
    model,
    translator: createTranslator({ model, cacheDir: `${dataDir}/tr`, dailyCap }),
    reader: createReader({ model, dailyCap }),
  };
}

async function trySource(
  dir: string,
  options: { limit: number; translate: boolean; fixtures: boolean; record: boolean; out?: string },
): Promise<never> {
  let report: SyncReport;
  let out: string;
  let model: MeteredModel | undefined;
  try {
    const { def } = await readSourcePackage(dir);
    out = options.out ?? await Deno.makeTempDir({ prefix: `site-try-${def.id}-` });
    const dataDir = `${out}/_job`;
    for (const file of ["state.json", "pending.json", "index.json", "records.json"]) await Deno.remove(`${dataDir}/${file}`).catch(() => {});
    await Deno.remove(`${out}/_data`, { recursive: true }).catch(() => {});

    const now = Date.now();
    const source: SourceEntry = { ...sourceEntry(def, null, "site try", now), state: "active" };
    let spider: Spider = {
      schema: SPIDER_SCHEMA,
      language: def.lang,
      owner_did: "did:web:site-try.invalid",
      topics: [],
      sources: [source],
      upgrades: [],
      reading: { enabled: false },
      limits: { model_tokens_per_day: 1_000_000 },
      maintainer: null,
      gardens: {},
      updated_at: now,
      updated_by: "site try",
    };
    let translator = null;
    let reader: RecordReader | null = null;
    if (options.translate) {
      const opened = await open();
      const real = (await opened.bucket.spider())?.spider;
      if (real) spider = { ...spider, language: real.language, owner_did: real.owner_did, topics: real.topics };
      ({ model, translator, reader } = translatorFor(opened.runtime, spider, dataDir));
    }
    // Offline the answers of ctx.read are the ones kept with the fixtures; --record keeps new ones.
    // So are the answers of ctx.browser.
    if (options.fixtures) reader = recordedReader(`${dir}/${FIXTURES_DIR}`, null);
    else if (options.record) reader = recordedReader(`${dir}/${FIXTURES_DIR}`, reader);
    const browser = options.fixtures ? recordedBrowser(dir, null) : options.record ? recordedBrowser(dir, agentBrowser) : undefined;
    const bucket = new SiteBucket(dirStore(out), "local");
    await bucket.write(SPIDER_KEY, JSON.stringify(spider, null, 2));

    const recorded: FixtureIndex = {};
    const net = options.fixtures
      ? new Net({ fetcher: await fixtureFetcher(dir), sleep: () => Promise.resolve() })
      : new Net(options.record ? { fetcher: recordingFetcher(dir, recorded) } : {});
    report = await syncSource({
      bucket,
      spider,
      source,
      def,
      dir,
      dataDir,
      net,
      translator,
      reader,
      ...(browser ? { browser } : {}),
      resize: await findResize(),
      tokens: () => model?.tokens ?? 0,
      timeLimitMs: DEFAULT_TIME_LIMIT_S * 1000,
      limit: options.limit,
      imageTries: 1,
      cleanup: false,
      log,
    });
    if (options.record && Object.keys(recorded).length) {
      await Deno.writeTextFile(`${dir}/${FIXTURES_DIR}/${FIXTURES_INDEX}`, `${JSON.stringify(recorded, null, 2)}\n`);
    }
  } catch (err) {
    bail(err);
  }
  const detail = { ...report, out, model: model?.model ?? null } as unknown as JsonValue;
  const summary = `${describeSync(report)}\n  written to ${out} (site preview <garden dir> --data ${out} shows it)`;
  if (!report.ok) {
    emitAndExit(errorResult(TOOL, `${TOOL} try => ${report.kind ?? "failed"}`, summary, detail), EXIT_AICC_FAILED);
  }
  done("try", summary, detail);
}

async function syncCommand(
  sourceId: string,
  options: { dir?: string; timeLimitS: number; translate: boolean },
): Promise<never> {
  const job = isJob();
  let report: SyncReport | undefined;
  let failure: unknown;
  let model: MeteredModel | undefined;
  let fetched: string | undefined;
  try {
    const { runtime, bucket } = await open();
    const spider = await bucket.requireSpider();
    const source = spider.sources.find((entry) => entry.id === sourceId);
    if (!source) throw new SiteError("invalid", `the library has no source ${sourceId}: site source put <dir> adds it`);
    let dir = options.dir;
    if (!dir) {
      dir = fetched = await Deno.makeTempDir({ prefix: `site-src-${sourceId}-` });
      await getSource(bucket, spider, sourceId, dir);
    }
    const { def } = await readSourcePackage(dir);
    if (def.id !== sourceId) {
      throw new SiteError("invalid", `the package in ${dir} is the source ${def.id}, not ${sourceId}`);
    }
    const dataDir = job ? Deno.cwd() : `${Deno.cwd()}/.site-job/${sourceId}`;
    let translator = null;
    let reader: RecordReader | null = null;
    if (options.translate) ({ model, translator, reader } = translatorFor(runtime, spider, dataDir));
    report = await syncSource({
      bucket,
      spider,
      source,
      def,
      dir,
      dataDir,
      net: new Net(),
      translator,
      reader,
      resize: await findResize(),
      tokens: () => model?.tokens ?? 0,
      timeLimitMs: options.timeLimitS * 1000,
      homestation: homestationOf(runtime),
      log,
    });
  } catch (err) {
    failure = err;
  }
  if (fetched) await Deno.remove(fetched, { recursive: true }).catch(() => {});
  if (!report) bail(failure, { write: true, job });
  const { result, exitCode } = syncOutcome(report, job, model?.model ?? null);
  console.log(JSON.stringify(result));
  Deno.exit(exitCode);
}

/**
 * What `site sync` prints and exits with. As a Goal job: the job's result
 * line. Exit code 0 when the run passed the check — also when translation was
 * refused (`kind: "budget"`).
 */
export function syncOutcome(report: SyncReport, job: boolean, model: string | null): { result: unknown; exitCode: number } {
  const exitCode = report.ok ? EXIT_SUCCESS : EXIT_AICC_FAILED;
  if (job) {
    return {
      result: { summary: report.summary, ...(report.kind ? { kind: report.kind } : {}), metrics: report.metrics },
      exitCode,
    };
  }
  const detail = { ...report, model } as unknown as JsonValue;
  return {
    result: report.ok
      ? successResult(TOOL, `${TOOL} sync => done`, describeSync(report), detail)
      : errorResult(TOOL, `${TOOL} sync => ${report.kind}`, describeSync(report), detail),
    exitCode,
  };
}

// ── site capture (lib/site/capture.ts) ─────────────────────────────────────

const MAX_CAPTURE_TAGS = 13;
const MAX_TAG_CHARS = 64;

export function describeCapture(report: CaptureReport): string {
  const what = report.record
    ? report.record.act
      ? `${report.record.act} ${report.record.type} ${report.article} (record ${report.record.id}) of ${report.source} from ${report.source_title}: ${report.title}${
        report.record.summary ? ` — ${report.record.summary}` : ""
      }`
      : `${report.url} was recorded already as the ${report.record.type} ${report.article}, unchanged`
    : report.stored === "source"
    ? `${report.url} is the article ${report.article} of the source ${report.source}: it stays as it is, without new tags`
    : report.stored === "unchanged"
    ? `${report.url} was captured already: the article ${report.article} rev ${report.rev}, unchanged`
    : `${report.stored === "new" ? "stored" : "revised"} ${report.article} rev ${report.rev} of ${report.source} from ${report.source_title}: ${report.title} — ${report.images} image(s)${
      report.missing_images ? ` (${report.missing_images} missing)` : ""
    }`;
  const hs = "error" in report.homestation
    ? `HomeStation did not take it: ${report.homestation.error}`
    : `HomeStation: ${report.homestation.state} ${report.homestation.obj_id}`;
  return `${what}; tags ${report.tags.join(" ") || "none"}; ${hs}${report.removed ? `; ${report.removed} old object(s) of ${FOUND_SOURCE} removed` : ""}`;
}

async function captureCommand(url: string, options: { file?: string; tags: string[]; translate: boolean }): Promise<never> {
  let page: SavedPage | undefined;
  try {
    if (options.file) page = savedPage(await Deno.readTextFile(options.file));
  } catch (err) {
    bail(err);
  }
  let report: CaptureReport | undefined;
  let failure: unknown;
  let model: MeteredModel | undefined;
  const cache = await Deno.makeTempDir({ prefix: "site-capture-" });
  try {
    const { runtime, bucket } = await open();
    const spider = await bucket.requireSpider();
    let translator = null;
    if (options.translate) ({ model, translator } = translatorFor(runtime, spider, cache));
    report = await captureArticle({
      bucket,
      spider,
      url,
      ...(page ? { page } : {}),
      tags: options.tags,
      net: new Net(),
      translator,
      resize: await findResize(),
      homestation: homestationOf(runtime),
      log,
    });
  } catch (err) {
    failure = err;
  }
  await Deno.remove(cache, { recursive: true }).catch(() => {});
  if (!report) {
    const kind = failure instanceof SiteError ? failure.kind : null;
    if (kind && kind !== "invalid") {
      const message = (failure as Error).message;
      emitAndExit(errorResult(TOOL, `${TOOL} capture => ${kind}`, message, { error: message, kind, url }), EXIT_AICC_FAILED);
    }
    bail(failure, { write: true });
  }
  const detail = { ...report, tokens: model?.tokens ?? 0, model: model?.model ?? null } as unknown as JsonValue;
  if ("error" in report.homestation) {
    const kind = report.homestation.refused ? "failed" : "transient";
    emitAndExit(errorResult(TOOL, `${TOOL} capture => ${kind}`, describeCapture(report), detail), EXIT_AICC_FAILED);
  }
  done("capture", describeCapture(report), detail);
}

// ── site things (lib/site/things.ts) ───────────────────────────────────────

const THINGS_STATE = "things.json";

async function thingsCommand(days: number): Promise<never> {
  const job = isJob();
  const dir = job ? Deno.cwd() : `${Deno.cwd()}/.site-job/_things`;
  const started = Date.now();
  let since = started - days * 86_400_000;
  try {
    const kept = JSON.parse(await Deno.readTextFile(`${dir}/${THINGS_STATE}`)) as { seen_until?: unknown };
    if (typeof kept.seen_until === "number") since = kept.seen_until;
  } catch {
    // the first run takes the last days
  }
  const access = agentServiceAccess();
  if (!access) noBrowser("$OPENDAN_BROWSER_RPC and $BUCKYOS_APPCLIENT_SESSION_TOKEN are not both set here", "things");
  let answer: ThingsAnswer;
  try {
    answer = await callAgentService<ThingsAnswer>(access.endpoint, access.token, "browser.things", { since_ms: since });
  } catch (err) {
    const { code, message } = serviceError(err);
    if (!code) noBrowser(message, "things");
    if (job) jobDone({ summary: message, kind: "transient" }, EXIT_AICC_FAILED);
    emitAndExit(errorResult(TOOL, `${TOOL} things => ${code}`, message, { error: message, error_code: code }), EXIT_AICC_FAILED);
  }
  let report: ThingsReport;
  try {
    const { runtime, bucket } = await open();
    report = await takeThings({
      bucket,
      spider: await bucket.requireSpider(),
      net: new Net(),
      resize: await findResize(),
      homestation: homestationOf(runtime),
      log,
    }, answer.things ?? [], since);
    await Deno.mkdir(dir, { recursive: true });
    await Deno.writeTextFile(`${dir}/${THINGS_STATE}`, JSON.stringify({ seen_until: report.seen_until }));
  } catch (err) {
    bail(err, { write: true, job });
  }
  const enabled = answer.enabled !== false;
  const summary = describeThings(report, enabled);
  const acts = report.records.filter((record) => record.act).length;
  const metrics = { pages: report.pages, records: acts, unchanged: report.records.length - acts, skipped: report.skipped.length, enabled };
  if (job) jobDone({ summary, ...(report.transient ? { kind: "transient" } : {}), metrics }, report.transient ? EXIT_AICC_FAILED : EXIT_SUCCESS);
  if (report.transient) emitAndExit(errorResult(TOOL, `${TOOL} things => transient`, summary, report as unknown as JsonValue), EXIT_AICC_FAILED);
  done("things", summary, report);
}

// ── site preview (lib/site/preview.ts) ─────────────────────────────────────

async function preview(gardenDir: string, options: { data?: string; port: number }): Promise<never> {
  let served: Preview;
  try {
    const bucket = options.data ? undefined : (await open()).bucket;
    served = await servePreview({ gardenDir, dataDir: options.data, port: options.port, bucket });
  } catch (err) {
    bail(err instanceof PreviewError ? new SiteError("invalid", err.message) : err);
  }
  const url = served.url;
  emit(successResult(
    TOOL,
    `${TOOL} preview => serving`,
    `the garden in ${gardenDir} is at ${url} with the data of ${options.data ?? "the bucket"}; it serves until this command is stopped`,
    { url, dir: gardenDir, data: options.data ?? null },
  ));
  await served.finished;
  Deno.exit(EXIT_SUCCESS);
}

// ── site rules ─────────────────────────────────────────────────────────────

/** A rule as JSON, from a file or (`-`) stdin. */
async function ruleFrom(path: string): Promise<Rule> {
  const text = path === "-" ? await new Response(Deno.stdin.readable).text() : await Deno.readTextFile(path);
  let rule: unknown;
  try {
    rule = JSON.parse(text);
  } catch (err) {
    throw new SiteError("invalid", `${path === "-" ? "stdin" : path} is not JSON: ${(err as Error).message}`);
  }
  if (!rule || typeof rule !== "object" || Array.isArray(rule)) {
    throw new SiteError("invalid", "a rule is a JSON object { id?, list, when, scan? }");
  }
  return rule as Rule;
}

// ── site hs-sources ────────────────────────────────────────────────────────

async function hsSources(): Promise<never> {
  const job = isJob();
  const dataDir = job ? Deno.cwd() : `${Deno.cwd()}/.site-job/_hs-sources`;
  const statePath = `${dataDir}/hs_sources.json`;
  let shown;
  try {
    const { runtime } = await open();
    const listed = await homestationOf(runtime).sources();
    let seen: Record<string, number> = {};
    try {
      seen = JSON.parse(await Deno.readTextFile(statePath)).seen ?? {};
    } catch {
      // first run
    }
    shown = hsSourcesReport(listed, Date.now(), seen);
    await Deno.mkdir(dataDir, { recursive: true });
    await Deno.writeTextFile(statePath, JSON.stringify({ seen: shown.seen }));
  } catch (err) {
    bail(err, { job });
  }
  if (job) jobDone({ summary: shown.summary, metrics: shown.metrics }, EXIT_SUCCESS);
  done("hs-sources", shown.summary, shown.metrics);
}

// ── the subcommands ────────────────────────────────────────────────────────

export async function run(argv: string[]): Promise<never> {
  // ── 1. 解析参数 ────────────────────────────────────────────────────────
  const parsed = parseArgvOrExit(TOOL, HELP, argv, BOOLEAN_FLAGS);
  const [sub, ...args] = parsed.positional;
  const flags = parsed.flags;
  summaryAsJson = parsed.common.json;
  const unknown = [...consumeCommon(flags).keys()].find((name) =>
    !BOOLEAN_FLAGS.includes(name) && !VALUE_FLAGS.includes(name)
  );
  if (unknown) usage(`unsupported option: --${unknown}`);
  const expect = (count: number, form: string) => {
    if (args.length !== count) usage(`expected: site ${form}`);
  };
  const text = (name: string): string | undefined => {
    try {
      return requireString(flags, name);
    } catch (err) {
      bailArgError(TOOL, err as Error);
    }
  };
  const int = (name: string, min: number): number | undefined => {
    let value;
    try {
      value = flagInt(flags, name);
    } catch (err) {
      bailArgError(TOOL, err as Error);
    }
    if (value !== undefined && value < min) usage(`--${name} must be at least ${min}`);
    return value;
  };
  const need = (name: string): string => text(name) ?? usage(`--${name} is required`);

  // ── 2–6. 每个子命令一次站点操作 ────────────────────────────────────────
  switch (sub) {
    case "init": {
      expect(0, "init [--language ..] [--topics a,b,c]");
      const topics = (text("topics") ?? "").split(",").map((topic) => topic.trim()).filter(Boolean);
      return await inSite("init", { write: true }, async ({ runtime, bucket, by }) => {
        const existing = await bucket.spider();
        if (existing) {
          const status = await siteStatus(bucket, existing.spider);
          return { summary: `the library exists already; nothing was changed\n${status.summary}`, detail: status.detail };
        }
        const did = text("owner-did") ?? await ownerDid(runtime);
        const now = Date.now();
        const spider: Spider = {
          schema: SPIDER_SCHEMA,
          language: text("language") ?? "en",
          owner_did: did,
          topics,
          sources: [],
          upgrades: [],
          reading: { enabled: true },
          limits: { model_tokens_per_day: 1_000_000 },
          maintainer: null,
          gardens: {},
          updated_at: now,
          updated_by: by,
        };
        if (!await bucket.createSpider(spider)) {
          throw new Error("somebody else made the library in the meantime: site status shows it");
        }
        return {
          summary: `made the Spider library (${spider.language}) of ${did}; add sources with site source put`,
          detail: { spider },
        };
      });
    }
    case "status":
      expect(0, "status");
      return await inSite("status", {}, async ({ bucket }) => siteStatus(bucket, await bucket.requireSpider()));
    case "match":
      expect(1, "match <url>");
      return await inSite("match", {}, async ({ bucket }) => {
        const spider = await bucket.requireSpider();
        const { url, id } = await articleAddress(args[0]);
        const article = await bucket.article(id);
        const source = sourceOfUrl(spider, url);
        const detail = {
          url,
          article: article
            ? { id, source: article.source, title: article.title.t, rev: article.rev, object_id: article.object_id }
            : null,
          source: source ? { id: source.id, state: source.state } : null,
        };
        const summary = article
          ? `${url} is the article ${id} of ${article.source} (${article.object_id})`
          : source
          ? `${url} belongs to the source ${source.id} and is not among its articles`
          : `${url} is neither an article nor a page of a source of the library`;
        return { summary, detail };
      });
    case "config": {
      const [action, path, value] = args;
      if (action === "get" && args.length <= 2) {
        return await inSite("config get", {}, async ({ bucket }) => {
          const spider = await bucket.requireSpider();
          const found = path ? configValue(spider, path) : spider;
          return { summary: JSON.stringify(found, null, 2), detail: { path: path ?? null, value: found } };
        });
      }
      if (action !== "set" || args.length !== 3) usage("expected: site config get [<path>] | site config set <path> <json>");
      let next: unknown;
      try {
        next = JSON.parse(value);
      } catch {
        usage(`the value must be JSON (text in double quotes): ${value}`);
      }
      return await inSite("config set", { write: true }, async ({ bucket, by }) => {
        const spider = await bucket.updateSpider((draft) => {
          const { parent, field } = configParent(draft, path);
          parent[field] = next;
        }, by);
        return { summary: `${path} is now ${JSON.stringify(configValue(spider, path))}`, detail: { path, value: next } };
      });
    }
    case "source": {
      const [action, ...rest] = args;
      if (action === "put" && rest.length === 1) {
        const state = text("state");
        if (state && !["preparing", "active", "failed"].includes(state)) usage("--state must be preparing, active or failed");
        const note = text("note");
        const addedFor = text("for")?.replace(/\s+/g, " ").trim();
        if (addedFor === "") usage("--for is one line of text: what the source was added for");
        const goal = text("goal") ?? Deno.env.get("OPENDAN_GOAL_ID");
        return await inSite("source put", { write: true }, async ({ bucket, by }) => {
          const session = Deno.env.get("OPENDAN_SESSION_ID");
          const put = await putSource(bucket, rest[0], {
            ...(state ? { state: state as SourceState } : {}),
            ...(note === undefined ? {} : { note }),
            by,
            addedBy: goal
              ? `goal:${goal}`
              : session
              ? `${session.startsWith("ws-") ? "work" : "session"}:${session}`
              : by,
            ...(addedFor === undefined ? {} : { addedFor }),
          });
          return {
            summary:
              `${put.id}: the package (${put.files.length} file(s)) is ${put.version}; the source is ${put.entry.state}, every ${put.entry.every_secs}s, job ${put.entry.job}; added by ${put.entry.added_by}${
                put.entry.added_for ? ` for ${put.entry.added_for}` : ""
              }`,
            detail: put,
          };
        });
      }
      if (action === "list" && rest.length === 0) {
        return await inSite("source list", {}, async ({ bucket }) => {
          const spider = await bucket.requireSpider();
          const lines = spider.sources.map((source) =>
            `${source.id}  ${source.title}  ${source.state}  package ${source.version ?? "none"}  ${source.needs}  every ${source.every_secs}s  ${
              source.match.map((rule) => `${rule.host}${rule.path ?? "/*"}`).join(" ")
            }  added by ${source.added_by}${source.added_for ? ` for ${source.added_for}` : ""}${
              source.note ? `  note: ${source.note}` : ""
            }`
          );
          return { summary: lines.length ? lines.join("\n") : "the library has no sources", detail: { sources: spider.sources } };
        });
      }
      if (action === "get" && rest.length === 2) {
        return await inSite("source get", {}, async ({ bucket }) => {
          const got = await getSource(bucket, await bucket.requireSpider(), rest[0], rest[1]);
          const dir = await Deno.realPath(rest[1]);
          return {
            summary: `wrote ${rest[0]} ${got.version} (${got.files.length} file(s)) to ${dir}`,
            detail: { id: rest[0], dir, ...got },
          };
        });
      }
      if (action === "rm" && rest.length === 1) {
        if (!isSourceId(rest[0])) usage(`not a source id: ${rest[0]}`);
        return await inSite("source rm", { write: true }, async ({ bucket, by }) => {
          const removed = await removeSource(bucket, rest[0], by);
          return {
            summary:
              `${rest[0]} is no longer a source of the library nor of any garden (${removed} object(s) removed or set to expire); its articles stay until they expire, and its Goal job is yours to remove`,
            detail: { id: rest[0], removed },
          };
        });
      }
      usage("expected: site source put <dir> | list | get <id> <dir> | rm <id>");
      break;
    }
    case "try":
      expect(1, "try <dir> [--limit 3] [--no-translate] [--fixtures] [--record] [--out <dir>]");
      if (flags.get("fixtures") === true && flags.get("record") === true) usage("--fixtures and --record exclude each other");
      return await trySource(args[0], {
        limit: int("limit", 1) ?? TRY_LIMIT,
        translate: flags.get("no-translate") !== true,
        fixtures: flags.get("fixtures") === true,
        record: flags.get("record") === true,
        out: text("out"),
      });
    case "sync":
      expect(1, "sync <source> [--dir <package>] [--time-limit <seconds>] [--no-translate]");
      return await syncCommand(args[0], {
        dir: text("dir"),
        timeLimitS: int("time-limit", 1) ?? DEFAULT_TIME_LIMIT_S,
        translate: flags.get("no-translate") !== true,
      });
    case "garden": {
      const [action, ...rest] = args;
      if (action === "ls" && rest.length === 0) {
        return await inSite("garden ls", {}, async ({ runtime, bucket }) => {
          const gardens = (await bucket.requireSpider()).gardens;
          let installed: string[] | null = null;
          let unlisted = "";
          try {
            installed = gardenApps(await listApps(runtime), runtime.ownerUserId);
          } catch (err) {
            unlisted = `the garden Apps could not be listed (apps.list: ${(err as Error).message})`;
          }
          const lines = Object.entries(gardens).map(([id, garden]) =>
            `${describeGarden(id, garden)}; granted ${when(garden.granted_at)} by ${garden.granted_by}${
              installed && !installed.includes(id) ? "; its App is not an installed garden: site garden revoke it" : ""
            }`
          );
          const ungranted = (installed ?? []).filter((id) => !gardens[id]);
          lines.push(...ungranted.map((id) => `garden ${id}: installed, reads nothing yet`));
          if (unlisted) lines.push(unlisted);
          return {
            summary: lines.join("\n") || "no garden may read the library, and the user has no garden App",
            detail: { gardens, installed, ungranted },
          };
        });
      }
      if ((action === "grant" || action === "revoke") && rest.length === 1) {
        const sources = action === "grant"
          ? need("sources").split(",").map((source) => source.trim()).filter(Boolean)
          : [];
        const title = text("title");
        return await inSite(`garden ${action}`, { write: true }, async ({ runtime, bucket, by }) => {
          const spider = await bucket.requireSpider();
          const id = gardenInstanceId(rest[0], { user: runtime.ownerUserId, did: spider.owner_did });
          if (action === "grant") {
            const problem = notAGarden(await listApps(runtime), id);
            if (problem) throw new SiteError("invalid", problem);
            for (const source of sources) {
              const what = privateRecords(await bucket.feed(source).catch(() => null));
              if (what) {
                throw new SiteError("invalid", `${source} brings in ${what}, which only the user may read: it is not granted to a garden`);
              }
            }
          }
          if (action === "revoke") {
            let had = false;
            await bucket.updateSpider((spider) => {
              had = !!spider.gardens[id];
              delete spider.gardens[id];
            }, by);
            return {
              summary: had ? `the garden ${id} reads nothing of the library any more` : `the garden ${id} had no grant`,
              detail: { id, revoked: had },
            };
          }
          let granted!: { id: string; garden: Garden };
          await bucket.updateSpider((spider) => {
            granted = grantGarden(spider, id, { sources, login: flags.get("login") === true, title, by, now: Date.now() });
          }, by);
          return { summary: describeGarden(granted.id, granted.garden), detail: granted };
        });
      }
      usage("expected: site garden grant <AppInstanceId> --sources a,b [--login] [--title ..] | revoke <AppInstanceId> | ls");
      break;
    }
    case "capture": {
      expect(1, "capture <url> [--file <page>] [--tags a,b] [--no-translate]");
      const tags = [...new Set((text("tags") ?? "").split(",").map((tag) => tag.trim()).filter(Boolean))];
      const long = tags.find((tag) => Array.from(tag).length > MAX_TAG_CHARS);
      if (long) usage(`a tag has at most ${MAX_TAG_CHARS} characters: ${long}`);
      if (tags.length > MAX_CAPTURE_TAGS) usage(`at most ${MAX_CAPTURE_TAGS} tags: a FeedObject has 16, the article's topics take 3`);
      return await captureCommand(args[0], { file: text("file"), tags, translate: flags.get("no-translate") !== true });
    }
    case "preview":
      expect(1, "preview <garden dir> [--data <dir>] [--port <n>]");
      return await preview(args[0], { data: text("data"), port: int("port", 0) ?? 0 });
    case "upgrade": {
      const [action, id] = args;
      if (action === "list" && args.length === 1) {
        return await inSite("upgrade list", {}, async ({ bucket }) => {
          const upgrades = (await bucket.requireSpider()).upgrades;
          return {
            summary: upgrades.map((upgrade) =>
              `${upgrade.id}  ${upgrade.state}${upgrade.source ? `  ${upgrade.source}` : ""}  ${upgrade.title}  ${upgrade.file}`
            ).join("\n") || "no upgrade requests",
            detail: { upgrades },
          };
        });
      }
      if (action === "open" && args.length === 2) {
        const request = { title: need("title"), summary: need("summary"), file: need("file"), source: text("source") };
        const goal = text("goal") ?? Deno.env.get("OPENDAN_GOAL_ID");
        return await inSite("upgrade open", { write: true }, async ({ bucket, by }) => {
          let opened!: Upgrade;
          await bucket.updateSpider((spider) => {
            if (spider.upgrades.some((upgrade) => upgrade.id === id)) {
              throw new SiteError("invalid", `there is an upgrade request ${id} already: a new problem takes a new short name`);
            }
            if (request.source && !spider.sources.some((source) => source.id === request.source)) {
              throw new SiteError("invalid", `the library has no source ${request.source}`);
            }
            const goalId = goal ?? spider.maintainer?.goal_id;
            if (!goalId) throw new SiteError("invalid", "which Goal asks? pass --goal <goal_id> (the library has no maintainer)");
            opened = {
              id,
              ...(request.source ? { source: request.source } : {}),
              title: request.title,
              summary: request.summary,
              file: request.file,
              goal_id: goalId,
              opened_at: Date.now(),
              state: "open",
            };
            spider.upgrades.push(opened);
            const settled = spider.upgrades.filter((upgrade) => upgrade.state === "closed" || upgrade.state === "dismissed");
            for (const old of settled.slice(0, Math.max(0, spider.upgrades.length - MAX_UPGRADES))) {
              spider.upgrades.splice(spider.upgrades.indexOf(old), 1);
            }
          }, by);
          return { summary: `opened the upgrade request ${id}: ${opened.title}`, detail: opened };
        });
      }
      if ((action === "close" || action === "dismiss") && args.length === 2) {
        return await inSite(`upgrade ${action}`, { write: true }, async ({ bucket, by }) => {
          let decided!: Upgrade;
          await bucket.updateSpider((spider) => {
            decided = decideUpgrade(spider, id, action === "close" ? "closed" : "dismissed");
          }, by);
          if (action !== "close") return { summary: `the upgrade request ${id} is ${decided.state}`, detail: decided };
          const access = agentServiceAccess();
          const notice = await withdrawUpgradeNotice(
            decided,
            Deno.env.get("OPENDAN_AGENT_DID"),
            access && ((method, params) => callAgentService(access.endpoint, access.token, method, params, 15_000)),
            Deno.env.get("OPENDAN_SESSION_ID"),
          );
          return { summary: `the upgrade request ${id} is ${decided.state}; ${notice}`, detail: decided };
        });
      }
      usage(
        "expected: site upgrade open <id> --title .. --summary .. --file <path> [--source <id>] | close <id> | dismiss <id> | list",
      );
      break;
    }
    case "reading": {
      expect(0, "reading [--days 7] | reading --compact");
      if (flags.get("compact") === true) {
        const job = isJob();
        let report;
        try {
          const { bucket } = await open();
          report = await compactReading(bucket, job ? Deno.cwd() : `${Deno.cwd()}/.site-job/_reading`);
        } catch (err) {
          bail(err, { write: true, job });
        }
        const { metrics } = report;
        const summary =
          `reading: ${metrics.records} record(s) of ${report.batches} report(s) folded in; ${report.articles} article(s) read in the last 90 days, ${metrics.articles_7d} in the last 7 (${metrics.opens_7d} open(s), ${
            Math.round(metrics.dwell_ms_7d / 1000)
          }s; ${metrics.profile})`;
        if (job) jobDone({ summary, metrics }, EXIT_SUCCESS);
        done("reading", summary, report);
      }
      const days = int("days", 1) ?? 7;
      return await inSite("reading", {}, async ({ bucket }) => {
        const reading = await bucket.reading();
        if (!reading) return { summary: "nothing was read yet, or the reports were not folded in yet", detail: null };
        const recent = recentReading(reading, days);
        const lines = [
          `${recent.articles.length} article(s) opened in the last ${days} day(s); summary of ${when(reading.updated_at)}`,
          ...recent.articles.map((entry) =>
            `${entry.id}  ${entry.source}  opened ${entry.opens}x, ${Math.round(entry.dwell_ms / 1000)}s, read to ${entry.max_scroll}%, last ${
              when(entry.last_opened_at)
            }`
          ),
          ...Object.entries(recent.sources).map(([id, entry]) =>
            `source ${id}: ${entry.opens} open(s), ${Math.round(entry.dwell_ms / 1000)}s`
          ),
          ...Object.entries(recent.tags).map(([tag, entry]) =>
            `tag ${tag}: ${entry.opens} open(s), ${Math.round(entry.dwell_ms / 1000)}s`
          ),
        ];
        return { summary: lines.join("\n"), detail: recent };
      });
    }
    case "visits": {
      expect(0, "visits [--days 7]");
      const days = int("days", 1) ?? 7;
      const access = agentServiceAccess();
      if (!access) noBrowser("$OPENDAN_BROWSER_RPC and $BUCKYOS_APPCLIENT_SESSION_TOKEN are not both set here");
      let answer: VisitsAnswer;
      try {
        answer = await callAgentService<VisitsAnswer>(access.endpoint, access.token, "browser.visits", {
          since_ms: Date.now() - days * 86_400_000,
        });
      } catch (err) {
        const { code, message } = serviceError(err);
        if (!code) noBrowser(message);
        emitAndExit(
          errorResult(TOOL, `${TOOL} visits => ${code}`, message, { error: message, error_code: code }),
          EXIT_AICC_FAILED,
        );
      }
      const shown = describeVisits({ enabled: answer.enabled !== false, visits: answer.visits ?? [] }, days);
      done("visits", shown.summary, shown.detail);
      break;
    }
    case "things":
      expect(0, "things [--days 7]");
      return await thingsCommand(int("days", 1) ?? 7);
    case "hs-sources":
      expect(0, "hs-sources [--json]");
      return await hsSources();
    case "rules": {
      const [action, ...rest] = args;
      if (action === "ls" && rest.length === 0) {
        const list = text("list");
        return await inSite("rules ls", {}, async ({ runtime }) => {
          const rules = await homestationOf(runtime).rules.list(list);
          return {
            summary: rules.map(describeRule).join("\n") || `HomeStation has no rule${list ? ` for ${list}` : ""}`,
            detail: { rules },
          };
        });
      }
      if ((action === "put" || action === "test") && rest.length === 1) {
        let rule: Rule;
        try {
          rule = await ruleFrom(rest[0]);
        } catch (err) {
          bail(err);
        }
        return await inSite(`rules ${action}`, {}, async ({ runtime }) => {
          const rules = homestationOf(runtime).rules;
          if (action === "test") {
            const tested = await rules.test(rule);
            return { summary: describeRuleTest(tested), detail: tested };
          }
          const put = await rules.put({ ...rule, by: "agent" });
          return { summary: `${describeRule(put.rule)}; it took in ${put.backfilled} object(s) now`, detail: put };
        });
      }
      if (action === "rm" && rest.length === 1) {
        return await inSite("rules rm", {}, async ({ runtime }) => {
          const removed = await homestationOf(runtime).rules.delete(rest[0]);
          return {
            summary: removed ? `the rule ${rest[0]} is gone; what it took in stays where it is` : `HomeStation has no rule ${rest[0]}`,
            detail: { id: rest[0], removed },
          };
        });
      }
      if (action === "feed" && rest.length === 1) {
        return await inSite("rules feed", {}, async ({ runtime }) => {
          const fed = await feedRule(homestationOf(runtime), rest[0]);
          return {
            summary: fed.existed
              ? `${describeRule(fed.rule)}: it sends ${rest[0]} to the default Feed already; nothing was changed`
              : `${describeRule(fed.rule)}: ${rest[0]} goes to the default Feed; it took in ${fed.backfilled} object(s) now`,
            detail: fed,
          };
        });
      }
      usage("expected: site rules ls [--list feed|th-<id>] | put <file|-> | test <file|-> | rm <id> | feed <source>");
      break;
    }
    default:
      usage(sub ? `unknown subcommand: ${sub}` : "a subcommand is required");
  }
}

if (import.meta.main) {
  await run(Deno.args);
}
