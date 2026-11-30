// site-sources/recommended.json, the recommended topics and sources (the spider/garden split TODO §3.12 K15):
// its shape, and that every source it names is a package of site-sources/ that says the same about itself.

const SOURCES = new URL("../../site-sources/", import.meta.url);
const SCHEMA = "buckyos.spider.recommended/1";
const LANGUAGES = ["en", "zh-CN", "ja"];
const NEEDS = ["http", "browser", "login"];
const PACKAGE_FILES = ["source.json", "extract.ts", "NOTES.md", "fixtures/index.json"];

// deno-lint-ignore no-explicit-any
type Json = any;

function check(problems: string[], condition: unknown, problem: string): void {
  if (!condition) problems.push(problem);
}

const isText = (value: unknown): value is string => typeof value === "string" && value.trim() !== "";
const isTexts = (value: unknown): value is string[] =>
  Array.isArray(value) && value.length > 0 && value.every(isText) && new Set(value).size === value.length;
const path = (relative: string) => decodeURIComponent(new URL(relative, SOURCES).pathname);

async function exists(file: string): Promise<boolean> {
  try {
    return (await Deno.stat(file)).isFile;
  } catch {
    return false;
  }
}

async function problemsOf(list: Json): Promise<string[]> {
  const problems: string[] = [];
  check(problems, list?.schema === SCHEMA, `schema must be "${SCHEMA}"`);
  check(problems, Array.isArray(list?.topics) && list.topics.length > 0, "topics must be a list");
  check(problems, Array.isArray(list?.sources) && list.sources.length > 0, "sources must be a list");
  if (problems.length) return problems;

  const topicIds = list.topics.map((topic: Json) => topic?.id);
  const sourceIds = list.sources.map((source: Json) => source?.id);
  check(problems, new Set(topicIds).size === topicIds.length, `topic ids repeat: ${topicIds}`);
  check(problems, new Set(sourceIds).size === sourceIds.length, `source ids repeat: ${sourceIds}`);

  for (const topic of list.topics) {
    const at = `topic ${topic?.id}`;
    check(problems, isText(topic?.id) && /^[a-z0-9-]+$/.test(topic.id), `${at}: id must be a-z, 0-9 and "-"`);
    check(problems, isText(topic?.lang), `${at}: lang must be a language tag`);
    for (const lang of LANGUAGES) {
      check(problems, isText(topic?.title?.[lang]), `${at}: title.${lang} is missing`);
      check(problems, isTexts(topic?.keywords?.[lang]), `${at}: keywords.${lang} must list distinct words`);
    }
    check(problems, isTexts(topic?.sources), `${at}: sources must list distinct source ids`);
    for (const id of topic?.sources ?? []) {
      const source = list.sources.find((one: Json) => one?.id === id);
      check(problems, source, `${at}: source ${id} is not in sources`);
      check(problems, !source || source.topics?.includes(topic.id), `${at}: source ${id} does not list the topic`);
    }
  }

  for (const source of list.sources) {
    const at = `source ${source?.id}`;
    check(problems, isText(source?.title), `${at}: title must be text`);
    check(problems, isText(source?.lang), `${at}: lang must be a language tag`);
    check(problems, NEEDS.includes(source?.needs), `${at}: needs must be ${NEEDS.join(" | ")}`);
    check(problems, isTexts(source?.topics), `${at}: topics must list distinct topic ids`);
    for (const id of source?.topics ?? []) {
      const topic = list.topics.find((one: Json) => one?.id === id);
      check(problems, topic?.sources?.includes(source.id), `${at}: topic ${id} does not list the source`);
    }
    if (!isText(source?.id) || !/^[a-z0-9-]+$/.test(source.id)) {
      problems.push(`${at}: id must be the name of a directory of site-sources/`);
      continue;
    }
    for (const file of PACKAGE_FILES) {
      check(
        problems,
        await exists(path(`${source.id}/${file}`)),
        `${at}: site-sources/${source.id}/${file} is missing`,
      );
    }
    if (!await exists(path(`${source.id}/source.json`))) continue;
    const def = JSON.parse(await Deno.readTextFile(path(`${source.id}/source.json`)));
    for (const field of ["id", "title", "lang", "needs"]) {
      check(
        problems,
        def[field] === source[field],
        `${at}: ${field} is ${JSON.stringify(source[field])}, its source.json says ${JSON.stringify(def[field])}`,
      );
    }
    if (await exists(path(`${source.id}/fixtures/index.json`))) {
      const index = JSON.parse(await Deno.readTextFile(path(`${source.id}/fixtures/index.json`)));
      check(problems, Object.keys(index).length > 0, `${at}: fixtures/index.json is empty`);
      for (const file of Object.values(index)) {
        check(problems, await exists(path(`${source.id}/fixtures/${file}`)), `${at}: fixtures/${file} is missing`);
      }
    }
  }
  return problems;
}

Deno.test("recommended.json lists topics and sources that are packages of site-sources/", async () => {
  const list = JSON.parse(await Deno.readTextFile(path("recommended.json")));
  const problems = await problemsOf(list);
  if (problems.length) throw new Error(problems.join("\n"));
});

Deno.test("the recommended list's checks find what is wrong", async () => {
  const list = JSON.parse(await Deno.readTextFile(path("recommended.json")));
  const broken = structuredClone(list);
  broken.topics[0].sources.push("no-such-source");
  delete broken.topics[0].title.ja;
  broken.sources[0].lang = "xx";
  broken.sources.push({ id: "no-such-dir", title: "Nothing", lang: "en", needs: "http", topics: ["nowhere"] });
  const problems = await problemsOf(broken);
  const expect = [
    `topic ${list.topics[0].id}: title.ja is missing`,
    `topic ${list.topics[0].id}: source no-such-source is not in sources`,
    `source ${list.sources[0].id}: lang is "xx"`,
    "source no-such-dir: topic nowhere does not list the source",
    "source no-such-dir: site-sources/no-such-dir/source.json is missing",
  ];
  for (const wanted of expect) {
    if (!problems.some((problem) => problem.startsWith(wanted))) {
      throw new Error(`expected a problem starting with ${JSON.stringify(wanted)}, got:\n${problems.join("\n")}`);
    }
  }
});
