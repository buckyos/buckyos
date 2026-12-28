import { createHash } from "node:crypto";

export const catalog = [
  {
    id: "cloak-of-darkness", scene: "suspense", title: "Cloak of Darkness",
    match: /悬疑|神秘|紧张|惊悚|恐怖|暗黑|推理|\b(suspense\w*|mystery|mysterious|tense|tension|horror|eerie|thriller|dark)\b/i,
    sha256: "f8fb2584967a0d7f79deaa93bd1dd6fad896aade6d724da8a9846d15e56ec486",
  },
  {
    id: "slipstream", scene: "action", title: "Slipstream",
    match: /运动|比赛|骑行|跑步|冲刺|快剪|快节奏|动感|热血|燃爆|摇滚|\b(action|sport\w*|rac\w+|workout|energetic|fast|driving|rock|intense|punchy)\b/i,
    sha256: "a0afdf7ef77f0c5b2717013c1d665334ec7fe2871de312c552e1288ddd894ce8",
  },
  {
    id: "mischief", scene: "playful", title: "Mischief",
    match: /儿童|亲子|小孩|萌宠|宠物|俏皮|可爱|童趣|调皮|搞笑|诙谐|幽默|喜剧|\b(kids?|child\w*|pets?|playful|funny|quirky|humorous|comedy|mischief|cartoon)\b/i,
    sha256: "a2b4863a8459355eb960b25480c48d0e24396fda28e12d958e047b3807275735",
  },
  {
    id: "workshop", scene: "technology", title: "Workshop",
    match: /科技|数码|产品|编程|科幻|未来感|机械|电子乐|开箱|\b(tech\w*|digital|product|demo|coding|futur\w*|electronic|sci-fi|unboxing)\b/i,
    sha256: "0acf144f1d702326c9a9e72eed3b54b20b6024826e32c1f4c11adf233297436a",
  },
  {
    id: "reverence", scene: "reflective", title: "Reverence",
    match: /回忆|纪念|怀念|思念|思乡|伤感|悲伤|离别|缅怀|追忆|深沉|庄重|\b(memories|memorial|farewell|reflective|nostalg\w*|solemn|somber|sad|melanchol\w*)\b/i,
    sha256: "e071b228cd0b29ff54af24c82876616509f4b858a9cfb6e36f72c16d78ea334f",
  },
  {
    id: "heart-shaped", scene: "warm", title: "Heart-Shaped",
    match: /温馨|温暖|温情|爱情|浪漫|婚礼|恋爱|求婚|相爱|感动|团圆|\b(warm\w*|love|romanc\w*|romantic|wedding|tender|heartfelt|emotional)\b/i,
    sha256: "86bd72b7c0e0b5c9ac19fc4e053830e774370c32001131f127bd6cb442e77b31",
  },
  {
    id: "the-good-life", scene: "happy", title: "The Good Life",
    match: /家庭|家人|生日|节日|毕业|聚会|庆祝|欢乐|快乐|欢快|开心|明快|活泼|轻快|阳光|\b(family|birthday|party|celebrat\w*|upbeat|bright|happy|joy\w*|cheerful|fun|sunny)\b/i,
    sha256: "9f1f41df96aee6f33c8dc15725f121f70e43f91556aa0ce03cb983d7b78c54b0",
  },
  {
    id: "freefall", scene: "travel", title: "Freefall",
    match: /旅[行游途拍]|风景|风光|山川|自然|航拍|远方|公路|日出|壮阔|冒险|探索|励志|希望|\b(travel\w*|trip|landscape|scenic|aerial|drone|journey|nature|adventure|uplift\w*|inspir\w*|hopeful|epic)\b/i,
    sha256: "37e1b18bfeec2b013eb641e0e757c3c12b3396e1871068900651ab08d8a720a2",
  },
  {
    id: "schmoovin", scene: "lifestyle", title: "Schmoovin",
    match: /日常|生活|都市|城市|美食|探店|夜景|街头|咖啡|爵士|慵懒|律动|\b(vlog|lifestyle|city|urban|food|cooking|cafe|coffee|jazz\w*|groov\w*|funk\w*|lo-?fi)\b/i,
    sha256: "0062d605d37d02287258d59723b9ff1da7cefaf92acd0a806a9cb2f75f1947ce",
  },
  {
    id: "seaside", scene: "calm", title: "Seaside",
    match: /访谈|旁白|口播|讲解|教程|解说|纪录片|舒缓|放松|安静|宁静|平静|柔和|冥想|治愈|海边|慢节奏|\b(narrat\w*|interview|voice-?over|tutorial|documentary|soft|calm|relax\w*|gentle|peaceful|quiet|ambient|meditation|slow)\b/i,
    sha256: "ee1f9f559ef3a4409e3314f922a98614b6a40076075d23a5679979439219b4a3",
  },
];

const neutral = catalog.find((item) => item.scene === "calm")!;
const FRAME_BYTES = 480;
const FRAME_MS = 24;

export function selectLoop(prompt: string, context: string) {
  const match = (text: string) => catalog.find((item) => item.match.test(text));
  return match(prompt) ?? match(context) ?? neutral;
}

export async function libraryMusic(prompt: string, context: string, durationMs: number) {
  if (!Number.isSafeInteger(durationMs) || durationMs <= 0 || durationMs > 2 * 3600_000) return;
  const first = selectLoop(prompt, context);
  for (const item of new Set([first, neutral])) {
    const { id, scene, title, sha256 } = item;
    const clip = await Deno.readFile(new URL(`./library/${id}.mp3`, import.meta.url)).catch((e) => {
      if (e instanceof Deno.errors.NotFound) return null;
      throw e;
    });
    if (!clip || createHash("sha256").update(clip).digest("hex") !== sha256) continue;
    const loopMs = clip.length / FRAME_BYTES * FRAME_MS;
    const repeats = Math.ceil(durationMs / loopMs);
    const member = `library-${id}-${sha256.slice(0, 12)}-${repeats}.mp3`;
    const credit = { scene, title, artist: "Abstraction", license: "CC0-1.0", source: "https://tallbeard.itch.io/music-loop-bundle" };
    return {
      member, credit,
      matches(bytes: Uint8Array) {
        if (bytes.length !== repeats * clip.length) return false;
        for (let offset = 0; offset < bytes.length; offset += clip.length) {
          if (createHash("sha256").update(bytes.subarray(offset, offset + clip.length)).digest("hex") !== sha256) return false;
        }
        return true;
      },
      bytes() {
        if (repeats === 1) return clip;
        const bytes = new Uint8Array(repeats * clip.length);
        for (let offset = 0; offset < bytes.length; offset += clip.length) bytes.set(clip, offset);
        return bytes;
      },
    };
  }
}
