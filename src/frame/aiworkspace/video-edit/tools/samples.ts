/* Footage to try smart video editing with (TODO A1), made from pictures and sounds of this repository, so that nothing
 * private is needed:
 *
 *   deno run --allow-read --allow-write --allow-run --allow-env \
 *     src/frame/aiworkspace/video-edit/tools/samples.ts <dir> [--big]
 *
 *   marks/a/clip.mp4   10 s portrait, silent; the picture counts the time
 *   marks/b/clip.mp4   10 s landscape, a beep at every full second; the same name, another object
 *   story/*.mp4        what the real-Zone test edits (desktop/tests/dv/aiworkspace.video.spec.ts): a car, a path at whose
 *                      end a pyramid comes into view while somebody speaks, a flower
 *   look/甲|乙.mp4     60 s, silent: a child seen from behind looks round at 0:08 — until 0:13 in the one, 0:15 in the other
 *   story/电车.mp4      with --big: grain that does not compress, above 100 MiB
 *
 * FFMPEG names the program (default: `ffmpeg` on the PATH). */

const args = [...Deno.args]
const big = args.includes('--big')
const [out] = args.filter((a) => !a.startsWith('--'))
if (!out) {
  console.error('samples.ts <dir> [--big]')
  Deno.exit(2)
}
const REPO = new URL('../../../../../', import.meta.url)
const file = (path: string) => decodeURIComponent(new URL(path, REPO).pathname)
const art = (name: string) => file(`src/tools/buckyos-agent/aiws-packages/team-trip/art/${name}`)
const sound = (name: string) => file(`test/jarvis_media_dv/assets/${name}`)
const still = (path: string, seconds: number) => ['-loop', '1', '-framerate', '30', '-t', `${seconds}`, '-i', path]
const lavfi = (source: string) => ['-f', 'lavfi', '-i', source]
const CODEC = ['-c:v', 'libx264', '-preset', 'veryfast', '-pix_fmt', 'yuv420p', '-c:a', 'aac', '-b:a', '128k', '-map_metadata', '-1', '-movflags', '+faststart']

async function make(name: string, input: string[], filter: string, seconds: number, more: string[] = ['-crf', '20']) {
  const path = `${out}/${name}`
  await Deno.mkdir(path.slice(0, path.lastIndexOf('/')), { recursive: true })
  const command = ['-v', 'error', '-y', ...input, '-filter_complex', filter, '-map', '[v]', ...(filter.includes('[a]') ? ['-map', '[a]'] : []), '-t', `${seconds}`, ...CODEC, ...more, path]
  const { success, stderr } = await new Deno.Command(Deno.env.get('FFMPEG') ?? 'ffmpeg', { args: command }).output()
  if (!success) throw new Error(`${name}: ${new TextDecoder().decode(stderr)}`)
  console.log(`${path}  ${(await Deno.stat(path)).size} bytes`)
}

/** A child on the way to a pyramid, drawn: from behind, or looking round and waving. */
function child(round: boolean): Uint8Array {
  const [w, h] = [960, 540]
  const px = new Uint8Array(w * h * 3)
  const fill = (inside: (x: number, y: number) => boolean, [r, g, b]: number[]) => {
    for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) if (inside(x, y)) px.set([r, g, b], (y * w + x) * 3)
  }
  const oval = (cx: number, cy: number, rx: number, ry: number) => (x: number, y: number) => ((x - cx) / rx) ** 2 + ((y - cy) / ry) ** 2 <= 1
  const box = (x0: number, y0: number, x1: number, y1: number) => (x: number, y: number) => x >= x0 && x < x1 && y >= y0 && y < y1
  const [hair, skin, shirt, dark] = [[74, 46, 30], [240, 200, 165], [214, 64, 52], [40, 36, 40]]
  fill(() => true, [168, 208, 232])
  fill((_, y) => y > 330, [222, 196, 140])
  fill((x, y) => y <= 332 && y > 150 && Math.abs(x - 700) < (y - 150) * 1.15, [196, 164, 104])
  fill((x, y) => y > 330 && Math.abs(x - (470 + (540 - y) * 0.6)) < 30 + (y - 330) * 0.7, [236, 220, 180])
  fill(box(392, 410, 414, 490), [52, 78, 130]); fill(box(426, 410, 448, 490), [52, 78, 130])
  fill(oval(403, 492, 17, 8), dark); fill(oval(437, 492, 17, 8), dark)
  fill(oval(420, 362, 40, 62), shirt)
  fill(oval(420, 268, 40, 43), hair)
  if (!round) {
    fill(oval(378, 372, 9, 38), shirt); fill(oval(462, 372, 9, 38), shirt)
    fill(oval(420, 362, 27, 36), [58, 120, 92]) // the rucksack
    return px
  }
  fill(oval(420, 276, 33, 34), skin)
  fill(oval(407, 271, 5, 6), dark); fill(oval(433, 271, 5, 6), dark)
  fill((x, y) => oval(420, 285, 16, 13)(x, y) && y > 287, [176, 40, 48])
  fill(oval(378, 372, 9, 38), shirt)
  fill((x, y) => Math.abs((x - 455) * 0.8 - (330 - y) * 0.6) < 9 && y > 262 && y < 335, shirt); fill(oval(510, 254, 13, 14), skin)
  return px
}

async function looking(name: string, until: number) {
  const dir = await Deno.makeTempDir()
  for (const [view, round] of [['back', false], ['round', true]] as const) {
    await Deno.writeFile(`${dir}/${view}.ppm`, new Uint8Array([...new TextEncoder().encode('P6 960 540 255\n'), ...child(round)]))
  }
  await make(name, [...still(`${dir}/back.ppm`, 60), ...still(`${dir}/round.ppm`, 60)],
    `[0][1]overlay=enable='gte(t,8)*lt(t,${until})',crop=928:522:x='16+12*sin(t/7)':y='9+6*sin(t/5)',noise=alls=6:allf=t[v]`, 60)
  await Deno.remove(dir, { recursive: true })
}

await Promise.all([
  looking('look/甲.mp4', 13),
  looking('look/乙.mp4', 15),
  make('marks/a/clip.mp4', lavfi('testsrc2=s=540x960:r=30:d=10'), '[0]hue=h=40[v]', 10),
  make('marks/b/clip.mp4', [...lavfi('testsrc2=s=960x540:r=30:d=10'), ...lavfi('sine=880:d=10')], "[0]hue=h=200[v];[1]volume='if(lt(mod(t,1),0.1),1,0)':eval=frame[a]", 10),
  make('story/车窗.mp4', [...still(art('mexico/hero.webp'), 12), '-stream_loop', '3', '-i', sound('audio_sfx.wav')], "[0]scale=-2:1920,crop=1080:1920:x='(iw-1080)*min(1,0.05+0.62*t/9)':y=0[v];[1]anull[a]", 12),
  make('story/小路.mp4', [...still(art('mexico/route.webp'), 14), ...lavfi('anoisesrc=a=0.004:c=pink:d=14'), '-i', sound('audio_speech.wav')],
    "[0]scale=3840:-2,crop=1600:900:x='300+(iw-1600-340)*min(1,t/11)':y='(ih-900)*(0.72-0.62*min(1,t/11))',scale=1920:1080[v];[2]adelay=5000:all=1[s];[1][s]amix=inputs=2:duration=first:normalize=0[a]", 14),
  make('story/花.mp4', ['-i', sound('video_fresh.mp4')], '[0:v]null[v];[0:a]anull[a]', 5),
  ...(big ? [make('story/电车.mp4', [...still(art('kyoto/hero.webp'), 24), ...lavfi('sine=196:d=24')],
    "[0]scale=-2:1080,crop=1920:1080:x='(iw-1920)*min(1,t/20)':y=0,noise=alls=22:allf=t[v];[1]volume=0.2[a]", 24,
    ['-b:v', '42M', '-minrate', '42M', '-maxrate', '42M', '-bufsize', '42M', '-x264-params', 'nal-hrd=cbr'])] : []),
])
