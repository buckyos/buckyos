// Source packages, on disk and in the bucket: Spider Library Protocol §4
// (`_src/<source>/<version>/`).

import { EXTRACT_FILE } from "./extract.ts";
import { invalid, SiteBucket, sourceDefaults, sourceDefProblems } from "./store.ts";
import { feedKey, SiteError, sourcePrefix } from "./types.ts";
import type { SourceDef, SourceEntry, SourceState, Spider } from "./types.ts";

export const SOURCE_FILE = "source.json";
const MAX_PACKAGE_FILES = 200;
const MAX_PACKAGE_BYTES = 20 * 1024 * 1024;
const KEPT_SOURCE_VERSIONS = 3;

// The files of a package directory, relative, `/`-separated, sorted; hidden entries are left out.
async function filesOf(dir: string): Promise<{ files: string[]; bytes: number }> {
  const files: string[] = [];
  const walk = async (path: string, prefix: string) => {
    for await (const entry of Deno.readDir(path)) {
      if (entry.name.startsWith(".")) continue;
      const relative = `${prefix}${entry.name}`;
      if (entry.isSymlink) {
        throw new SiteError("invalid", `${relative} is a symbolic link; a package holds plain files`);
      }
      if (entry.isDirectory) await walk(`${path}/${entry.name}`, `${relative}/`);
      else files.push(relative);
    }
  };
  await walk(dir, "");
  files.sort();
  let bytes = 0;
  for (const file of files) bytes += (await Deno.stat(`${dir}/${file}`)).size;
  return { files, bytes };
}

/** The checked source package in `dir`: its declaration and its files (hidden ones left out). */
export async function readSourcePackage(dir: string): Promise<{ def: SourceDef; files: string[] }> {
  const { files, bytes } = await filesOf(dir);
  const problems: string[] = [];
  let def: unknown;
  if (!files.includes(SOURCE_FILE)) {
    problems.push(`${SOURCE_FILE} is missing`);
  } else {
    try {
      def = JSON.parse(await Deno.readTextFile(`${dir}/${SOURCE_FILE}`));
      problems.push(...sourceDefProblems(def));
    } catch (err) {
      problems.push(`${SOURCE_FILE} is not JSON: ${(err as Error).message}`);
    }
  }
  if (!files.includes(EXTRACT_FILE)) problems.push(`${EXTRACT_FILE} is missing`);
  if (files.length > MAX_PACKAGE_FILES) {
    problems.push(`a source package has at most ${MAX_PACKAGE_FILES} files, this one has ${files.length}`);
  }
  if (bytes > MAX_PACKAGE_BYTES) {
    problems.push(`a source package is at most ${MAX_PACKAGE_BYTES} bytes, this one is ${bytes}`);
  }
  if (problems.length) throw invalid(`the source package in ${dir}`, problems);
  return { def: def as SourceDef, files };
}

function nextVersion(letter: string, existing: string[]): string {
  const numbers = existing.flatMap((name) => new RegExp(`^${letter}([1-9]\\d*)$`).exec(name)?.[1] ?? [])
    .map(Number);
  return `${letter}${Math.max(0, ...numbers) + 1}`;
}

const byNumber = (a: string, b: string) => Number(a.slice(1)) - Number(b.slice(1));

/** The entry of a source in spider.json as its package declares it. */
export function sourceEntry(def: SourceDef, version: string | null, addedBy: string, now: number): SourceEntry {
  const defaults = sourceDefaults(def.kind, def.needs);
  return {
    id: def.id,
    title: def.title,
    home_url: def.home_url,
    match: def.match,
    lang: def.lang,
    kind: def.kind,
    needs: def.needs,
    job: `src-${def.id}`,
    version,
    every_secs: def.every_secs ?? defaults.every_secs,
    max_new: def.max_new ?? defaults.max_new,
    keep_days: def.keep_days ?? defaults.keep_days,
    comments: def.comments ?? defaults.comments,
    state: "preparing",
    note: null,
    added_at: now,
    added_by: addedBy,
  };
}

/**
 * Checks the package in `dir`, writes it as the next version of
 * `_src/<source>/` and updates the source's entry in spider.json: what the
 * package declares replaces the entry's, except `title` and the four sync
 * parameters of a source that is there already — those are the owner's.
 */
export async function putSource(
  bucket: SiteBucket,
  dir: string,
  options: { state?: SourceState; note?: string; by: string; addedBy: string; addedFor?: string; now?: number },
): Promise<{ id: string; version: string; files: string[]; entry: SourceEntry }> {
  const { def, files } = await readSourcePackage(dir);
  await bucket.requireSpider();
  const now = options.now ?? Date.now();
  const versions = (await bucket.folders(sourcePrefix(def.id))).filter((name) => /^s[1-9]\d*$/.test(name));
  const version = nextVersion("s", versions);
  for (const file of files) {
    await bucket.write(`${sourcePrefix(def.id, version)}${file}`, await Deno.readFile(`${dir}/${file}`));
  }
  let entry!: SourceEntry;
  await bucket.updateSpider((spider) => {
    const fresh = sourceEntry(def, version, options.addedBy, now);
    const at = spider.sources.findIndex((source) => source.id === def.id);
    const old = at >= 0 ? spider.sources[at] : undefined;
    entry = old
      ? {
        ...fresh,
        title: old.title,
        every_secs: old.every_secs,
        max_new: old.max_new,
        keep_days: old.keep_days,
        comments: old.comments,
        state: old.state,
        note: old.note,
        added_at: old.added_at,
        added_by: old.added_by,
        ...(old.added_for === undefined ? {} : { added_for: old.added_for }),
      }
      : fresh;
    if (options.addedFor !== undefined) entry.added_for = options.addedFor;
    if (options.state) entry.state = options.state;
    if (options.note !== undefined) entry.note = options.note;
    else if (options.state && options.state !== "failed") entry.note = null;
    if (old) spider.sources[at] = entry;
    else spider.sources.push(entry);
  }, options.by, now);
  for (const old of versions.sort(byNumber).slice(0, -(KEPT_SOURCE_VERSIONS - 1))) {
    for (const key of await bucket.keys(sourcePrefix(def.id, old))) await bucket.remove(key);
  }
  return { id: def.id, version, files, entry };
}

async function isEmptyDir(dir: string): Promise<boolean> {
  try {
    for await (const _ of Deno.readDir(dir)) return false;
    return true;
  } catch (err) {
    if (err instanceof Deno.errors.NotFound) return true;
    throw err;
  }
}

/** Writes the current version of a source's package into `dir` (new or empty). */
export async function getSource(
  bucket: SiteBucket,
  spider: Spider,
  id: string,
  dir: string,
): Promise<{ version: string; files: string[] }> {
  const entry = spider.sources.find((source) => source.id === id);
  if (!entry) throw new SiteError("invalid", `the library has no source ${id}`);
  if (!entry.version) throw new SiteError("invalid", `the source ${id} has no package in the bucket yet`);
  const prefix = sourcePrefix(id, entry.version);
  const keys = await bucket.keys(prefix);
  if (!keys.length) throw new SiteError("invalid", `${prefix} is empty: the package of ${id} is gone from the bucket`);
  if (!await isEmptyDir(dir)) throw new SiteError("invalid", `${dir} is not empty`);
  const files: string[] = [];
  for (const key of keys) {
    const file = key.slice(prefix.length);
    if (file.split("/").some((segment) => !segment || segment === "." || segment === "..")) {
      throw new SiteError("invalid", `the key ${key} is not a file path`);
    }
    const found = await bucket.read(key);
    if (!found) continue;
    const target = `${dir}/${file}`;
    await Deno.mkdir(target.slice(0, target.lastIndexOf("/")), { recursive: true });
    await Deno.writeFile(target, found.bytes);
    files.push(file);
  }
  return { version: entry.version, files };
}

/**
 * Takes a source out of spider.json and of every garden's grant, then removes
 * its package and its feed; its articles stay until they expire.
 */
export async function removeSource(bucket: SiteBucket, id: string, by: string): Promise<number> {
  let found = false;
  await bucket.updateSpider((spider) => {
    found = spider.sources.some((source) => source.id === id);
    spider.sources = spider.sources.filter((source) => source.id !== id);
    for (const garden of Object.values(spider.gardens)) garden.sources = garden.sources.filter((source) => source !== id);
  }, by);
  if (!found) throw new SiteError("invalid", `the library has no source ${id}`);
  const keys = [...await bucket.keys(sourcePrefix(id)), feedKey(id)];
  for (const key of keys) await bucket.remove(key);
  return keys.length;
}
