// Requests (TODO §3.3): which there are, and which work session has one. The row in the Workspace is what counts; the
// message in the conversation and the session only point to it, so that a lost answer or a second message finds the same
// request — and the same session — again.

import { parseManifest } from "@video/manifest.ts";
import { ENDED, JOBS, type JobState, type Request, requestOf, requestText, type Row, WORKING } from "./types.ts";
import { dictation } from "./look.ts";
import { projectMaterials } from "./story.ts";
import { EditError, job, mark, nowText, rows, Stopped, type Zone } from "./zone.ts";

/** A session that wrote nothing for this long is taken to be gone. */
const QUIET_MS = 15 * 60_000;

export interface Taken {
  row: Row;
  request: Request;
  resumed: boolean;
}

export async function requestIn(zone: Zone, row: Row): Promise<Request> {
  const request = requestOf(row);
  if (!request && row.values.kind !== "film") throw new EditError("bad_request", `request ${row.record_id} cannot be read`);
  // a film is asked for by its edit list, which carries what the owner allowed
  const read = request ?? { words: "", limits: parseManifest(String(row.values.manifest ?? "")).limits, language: "zh-CN" };
  return read.materials?.length ? read : { ...read, materials: await projectMaterials(zone, String(row.values.project ?? "")) };
}

/** Take a request for this work session. One session has it at a time: another gets it only when that one is gone. */
export async function take(zone: Zone, id: string): Promise<Taken> {
  const now = await job(zone, id);
  const state = now.values.state as JobState;
  if (state === "stopped") throw new Stopped();
  if (state === "done") throw new EditError("done", `request ${id} is done${now.values.film ? `: film ${now.values.film}` : now.values.story ? `: story ${now.values.story}` : ""}`);
  const holder = String(now.values.session ?? "");
  const mine = holder !== "" && holder === zone.me.session;
  const quiet = zone.now() - Date.parse(String(now.values.updated_at ?? now.values.created_at ?? "")) > QUIET_MS;
  if (holder && !mine && WORKING.includes(state) && !quiet) {
    throw new EditError("taken", `work session ${holder} has this request (${state}); follow it instead of starting another`, { session: holder, agent: now.values.agent });
  }
  const row = mine && WORKING.includes(state) ? now : await mark(zone, id, {
    state: "taken", agent: zone.me.agent, session: zone.me.session, detail: null, stage: null, attempt: Number(now.values.attempt ?? 0) + 1,
  });
  // two that asked at once: the second write was laid over the first only if it read it, so what stands is who has it
  if (row.values.session !== zone.me.session) throw new EditError("taken", `work session ${row.values.session} has this request`, { session: row.values.session });
  const request = await requestIn(zone, row);
  const resumed = Number(now.values.attempt ?? 0) > 0;
  if (!request.voice || request.words.trim()) return { row, request, resumed };
  // said, not written: written down once, into the request itself, where every later step and the person read it
  const asked = { ...requestOf(row)!, words: await dictation(zone, request.voice, { localOnly: request.limits.local_only, stopped: async () => (await job(zone, id)).values.state === "stopped" }) };
  return { row: await mark(zone, id, { request: requestText(asked) }), request: { ...request, words: asked.words }, resumed };
}

export async function open(zone: Zone): Promise<Row[]> {
  return (await rows(zone, JOBS)).filter((r) => !ENDED.includes(r.values.state as JobState)).sort((a, b) => String(a.values.created_at).localeCompare(String(b.values.created_at)));
}

/** Why it did not go on, for the person: `waiting` needs an answer or something put right, `failed` is over. */
export async function report(zone: Zone, id: string, state: "waiting" | "failed", detail: string): Promise<void> {
  await mark(zone, id, { state, detail: detail.slice(0, 2000), stage: null });
}

export async function used(zone: Zone, id: string, more: Record<string, number>): Promise<void> {
  const now = (await job(zone, id)).values.used as Record<string, number> | undefined;
  const sum: Record<string, number> = { ...now };
  for (const [k, v] of Object.entries(more)) sum[k] = (Number(sum[k]) || 0) + v;
  await mark(zone, id, { used: sum });
}
export { nowText };
