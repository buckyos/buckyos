import assert from "node:assert/strict";
import { catalog, libraryMusic, selectLoop } from "./library.ts";

Deno.test("music prompts take precedence over scene titles, with a quiet default", () => {
  for (const [zh, en, id] of [
    ["放松的讲解", "calm narration", "seaside"],
    ["公路旅行", "Aerial landscape", "freefall"],
    ["家庭生日聚会", "happy birthday", "the-good-life"],
    ["婚礼", "warm and unhurried", "heart-shaped"],
    ["告别与回忆", "reflective strings", "reverence"],
    ["跑步快剪", "energetic sports", "slipstream"],
    ["科技产品", "product demo", "workshop"],
    ["俏皮萌宠", "playful pets", "mischief"],
    ["悬疑推理", "suspense", "cloak-of-darkness"],
    ["咖啡探店", "urban vlog", "schmoovin"],
  ]) {
    assert.equal(selectLoop(zh, "action").id, id);
    assert.equal(selectLoop(en, "悬疑").id, id);
    assert.equal(selectLoop("instrumental", zh).id, id);
  }
  assert.equal(selectLoop("instrumental", "").id, "seaside");
});

Deno.test("every packaged CC0 file contains whole independent MP3 frames and repeats over the boundary", async () => {
  for (const { id, title, scene } of catalog) {
    const loop = await libraryMusic(scene, "", 1);
    assert.equal(loop?.credit.title, title, id);
    const bytes = loop!.bytes();
    assert.equal(bytes.length % 480, 0);
    for (let i = 0; i < bytes.length; i += 480) {
      assert.equal(bytes[i] << 16 | bytes[i + 1] << 8 | bytes[i + 2], 0xfffba4);
      assert.equal(bytes[i + 4] << 1 | bytes[i + 5] >> 7, 0);
    }
    const ms = bytes.length / 480 * 24;
    assert.equal((await libraryMusic(scene, "", ms))!.member, loop!.member);
    const twice = (await libraryMusic(scene, "", ms + 1))!.bytes();
    assert.equal(twice.length, 2 * bytes.length);
    assert.deepEqual(twice.subarray(bytes.length), bytes);
  }
  for (const ms of [0, NaN, Infinity, 7200001]) assert.equal(await libraryMusic("", "", ms), undefined);
});
