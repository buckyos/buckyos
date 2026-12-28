// The previews the garden's tests run against: `servePreview` of buckyos-agent's lib/site/preview.ts (what
// `site preview` runs), one per data case on consecutive ports. playwright.config.ts starts it:
//
//   deno run -A serve.ts --agent <the buckyos-agent directory> --port <first port> --root <an empty directory>
//
// Cases: base, states, empty (data/<case>/ in the `site try --out` layout, garden.json from gardens/<case>.json), big
// (10 sources x 20 items in four columns, made here), and own1 … own9: copies of base for the tests that look at what
// the preview received or change its data. Each case runs on a copy of this garden's web/ and of its data in
// <root>/<case>/, so the reading reports land in <root>/<case>/data/_read/; the copies are removed on exit.

const CASES = ["base", "states", "empty", "big", ...Array.from({ length: 9 }, (_, i) => `own${i + 1}`)];
const USER = "alice";
const APP = "garden-news.alice.bns.did@alice";

const arg = (name: string) => {
  const at = Deno.args.indexOf(`--${name}`);
  return at >= 0 ? Deno.args[at + 1] : undefined;
};
const agent = arg("agent");
const first = Number(arg("port"));
const root = arg("root");
if (!agent || !Number.isInteger(first) || !root) {
  console.error("usage: serve.ts --agent <buckyos-agent dir> --port <first port> --root <dir>");
  Deno.exit(2);
}
const here = new URL(".", import.meta.url).pathname;
const template = new URL("..", import.meta.url).pathname;
interface Preview {
  url: string;
  shutdown(): Promise<void>;
}
const { servePreview } = await import(`file://${agent}/lib/site/preview.ts`) as {
  servePreview(options: { gardenDir: string; dataDir: string; port: number }): Promise<Preview>;
};

async function copy(from: string, to: string) {
  await Deno.mkdir(to, { recursive: true });
  for await (const entry of Deno.readDir(from)) {
    if (entry.isDirectory) await copy(`${from}/${entry.name}`, `${to}/${entry.name}`);
    else if (entry.isFile) await Deno.copyFile(`${from}/${entry.name}`, `${to}/${entry.name}`);
  }
}

const readJson = async (path: string) => JSON.parse(await Deno.readTextFile(path));
const writeJson = async (path: string, value: unknown) => {
  await Deno.mkdir(path.slice(0, path.lastIndexOf("/")), { recursive: true });
  await Deno.writeTextFile(path, `${JSON.stringify(value, null, 2)}\n`);
};

async function sha256Hex(text: string): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  return Array.from(new Uint8Array(digest), (b) => b.toString(16).padStart(2, "0")).join("");
}

/** Ten sources of twenty items each, from the base sample. */
async function big(data: string): Promise<unknown> {
  const base = `${here}data/base`;
  const spider = await readJson(`${base}/_data/spider.json`);
  const seed = await readJson(`${base}/_data/feed/news-yahoo-co-jp.json`);
  const picture = await Deno.readFile(`${base}/${seed.items[0].image}`);
  const [one, two] = seed.items;
  const sources = Array.from({ length: 10 }, (_, i) => ({
    ...spider.sources[0],
    id: `source-${String(i + 1).padStart(2, "0")}`,
    title: `来源 ${i + 1}`,
    job: `src-source-${i + 1}`,
  }));
  await writeJson(`${data}/_data/spider.json`, { ...spider, sources, upgrades: [] });
  for (const [s, source] of sources.entries()) {
    const items = [];
    for (let i = 0; i < 20; i++) {
      const like = i % 2 ? two : one;
      const id = await sha256Hex(`${source.id}/${i}`);
      const image = i % 2 ? null : `_data/img/${id}.jpg`;
      if (image) {
        await Deno.mkdir(`${data}/_data/img`, { recursive: true });
        await Deno.writeFile(`${data}/${image}`, picture);
      }
      items.push({
        ...like,
        id: id.slice(0, 16),
        object_id: `cyfeed:${id}`,
        url: `${like.url.slice(0, -40)}${id.slice(0, 40)}`,
        title: `${like.title}（${s + 1}-${i + 1}）`,
        image,
        published_at: seed.updated_at - (i * 10 + s) * 360000,
      });
    }
    await writeJson(`${data}/_data/feed/${source.id}.json`, { ...seed, source: source.id, status: { ...seed.status, pending: null }, items });
  }
  let at = 0;
  return {
    schema: "buckyos.garden/1",
    title: "我的阅读",
    language: "zh-CN",
    columns: [3, 3, 2, 2].map((size, i) => ({ id: `c${i + 1}`, title: `栏目 ${i + 1}`, sources: sources.slice(at, at += size).map((s) => s.id) })),
    params: { home_order: "time", per_column: 20, hide_topics: [], collapsed: [] },
  };
}

const own = await readJson(`${template}web/garden.json`);
const previews: Preview[] = [];
for (const [i, name] of CASES.entries()) {
  const gardenDir = `${root}/${name}/garden`;
  const dataDir = `${root}/${name}/data`;
  await copy(`${template}web`, `${gardenDir}/web`);
  let garden;
  if (name === "big") {
    garden = await big(dataDir);
  } else {
    const from = name.startsWith("own") ? "base" : name;
    await copy(`${here}data/${from}`, dataDir);
    garden = await readJson(`${here}gardens/${from}.json`);
  }
  await writeJson(`${gardenDir}/web/garden.json`, { ...own, ...garden, user: USER, app: APP, home: null });
  previews.push(await servePreview({ gardenDir, dataDir, port: first + i }));
}
console.log(`garden previews: ${previews.map((preview, i) => `${CASES[i]} ${preview.url}`).join(", ")}`);

const stop = async () => {
  await Promise.all(previews.map((preview) => preview.shutdown()));
  await Deno.remove(root, { recursive: true }).catch(() => {});
  Deno.exit(0);
};
Deno.addSignalListener("SIGTERM", stop);
Deno.addSignalListener("SIGINT", stop);
