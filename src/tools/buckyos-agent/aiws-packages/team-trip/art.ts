const root = new URL("art/", import.meta.url);
const pictures = {
  mexico: { hero: [1800, 600], route: [1250, 938], sheet: 900, x: [0, 300, 600, 900], y: [0, 300, 582, 900] },
  kyoto: { hero: [1632, 544], route: [1152, 864], sheet: 810, x: [0, 262, 537, 810], y: [0, 284, 536, 810] },
};
type Variant = keyof typeof pictures;
type Catalog = Record<Variant, {
  hero: string; illustration: string; stickers: { file: string; grid: string[][] }; colors: Record<string, string>;
}>;

async function run(bin: string, args: string[]) {
  const result = await new Deno.Command(bin, { args: ["-v", "error", ...args] }).output();
  if (!result.success) throw new Error(new TextDecoder().decode(result.stderr) || bin);
  return result.stdout;
}

async function source(file: string, expected: string, [width, height]: number[]) {
  if (file !== expected) throw new Error(`Unexpected art path: ${file}`);
  const path = await Deno.realPath(new URL(file, root));
  if (path.replaceAll("\\", "/") !== (await Deno.realPath(root)).replaceAll("\\", "/") + "/" + file) throw new Error(file);
  const bytes = await run("ffprobe", ["-select_streams", "v:0", "-show_entries", "stream=codec_name,width,height", "-of", "json", path]);
  const [stream] = JSON.parse(new TextDecoder().decode(bytes)).streams;
  if (stream?.codec_name !== "webp" || stream.width !== width || stream.height !== height) throw new Error(`${file}: expected WebP ${width} × ${height}`);
  await run("ffmpeg", ["-xerror", "-i", path, "-f", "null", "-"]);
  return path;
}

export async function tripArt() {
  const catalog: Catalog = JSON.parse(await Deno.readTextFile(new URL("catalog.json", root)));
  const art: Record<string, Record<string, { entity_id: string }>> = {};
  const palettes: Record<string, Record<string, string>> = {};
  const images = new Map<string, { bytes: Uint8Array; width: number; height: number }>();
  for (const variant of Object.keys(pictures) as Variant[]) {
    const entry = catalog[variant];
    const { hero, route, sheet, x, y } = pictures[variant];
    const slots = art[variant] = Object.create(null);
    const put = (key: string, bytes: Uint8Array, [width, height]: number[]) => {
      if (typeof key !== "string" || !/^[a-z][a-z0-9-]{0,31}$/.test(key) || slots[key]) throw new Error(`${variant}: invalid or duplicate slot ${key}`);
      if (!bytes.length || bytes.length > 512 * 1024) throw new Error(`${variant}/${key}: expected 1–512 KiB`);
      const entity_id = `art-${variant}-${key}`;
      slots[key] = { entity_id };
      images.set(entity_id, { bytes, width, height });
    };
    const { ink, accent, primary } = entry.colors;
    if (![ink, accent, primary].every((c) => /^#[0-9a-f]{6}$/i.test(c))) throw new Error(`${variant}: invalid palette`);
    palettes[variant] = { ink, accent, primary };
    put("hero", await Deno.readFile(await source(entry.hero, variant + "/hero.webp", hero)), hero);
    put("route", await Deno.readFile(await source(entry.illustration, variant + "/route.webp", route)), route);
    const { file, grid } = entry.stickers;
    if (!Array.isArray(grid) || grid.length !== 3 || !grid.every((row) => Array.isArray(row) && row.length === 3)) throw new Error(`${file}: expected a 3 × 3 grid`);
    const path = await source(file, variant + "/stickers.webp", [sheet, sheet]);
    for (let j = 0; j < 3; j++) {
      for (let i = 0; i < 3; i++) {
        const w = x[i + 1] - x[i], h = y[j + 1] - y[j];
        const crop = `format=rgba,crop=${w}:${h}:${x[i]}:${y[j]}:exact=1`;
        const bytes = await run("ffmpeg", ["-xerror", "-i", path, "-vf", crop, "-frames:v", "1", "-c:v", "libwebp", "-quality", "92", "-bitexact", "-f", "webp", "-"]);
        put(grid[j][i], bytes, [w, h]);
      }
    }
  }
  return { images, art, palettes };
}
