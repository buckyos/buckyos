#### From footage to a story

A list of nice moments is not a story. Decide four things, in this order, and be able to say each in a sentence:

- what the viewer wants to know first (a question, a look, a sound),
- what makes them wait,
- when they get the answer, and in which shot they see it for the first time,
- what stays at the end.

Choose by what is there: a child's face before the thing it looks at, the line somebody really said, the breath before the candles. Keep a reaction longer than you think; cut a pan when it has arrived. A film for the family runs 20 to 60 seconds unless they ask for more. Leave out what is shaky, doubled or says nothing new. Two stories from the same footage differ in what they show first or in when they answer, not only in their title.

`reveal: true` marks the shot in which something may be seen for the first time. Check that nothing before it shows it: a car window with the pyramid in the background spoils “he sees it first”, however right the times are. No dissolve leads into it.

#### Sound

Decide shot by shot. `keep` a line, a laugh, footsteps, the countdown; `under` for a place's murmur below music; `mute` wind and chatter that say nothing. Name what must be heard in `sound_note`. Start and end a cut outside a spoken line (`clips` gives their times).

#### Music

Ask first whether the film needs any. Where the owner wants none, or somebody sings or plays in the footage, the shots' own sound carries it. Otherwise look in the material: a `[music]` file that fits comes before anything new. New music only when `take` says it may be generated; when it may not and would help, leave the story without and say that the owner can allow it on the page.

When generation is allowed and the story calls for instrumental music, keep the intended `generate` track even if `take` finds no model. At film time the local CC0 library can supply a loop for that track. Its selection uses mood words in the prompt first, then the story title and the titles of shots during the track. Preserve the same timing, fades and quiet places. The loop cannot follow individual musical turns. Leave the track out when the owner wants no music.

Plan the music around what is heard and seen.

- **Where it enters.** After the line or the look the story starts from, usually with the answer: the first words are heard alone, the view brings the music. A track is tied to a shot, `"from": {"shot": "view"}`, and follows it when an earlier one changes.
- **Where it steps back.** Every line, laugh, countdown or footstep that has to be understood while it plays gets a `quiet` place on its shot, with its `offset` and `length` from `clips`. About -15 dB under a line, -60 where it should stop. Only a voice track lowers the music by itself; what people say in the footage does not.
- **Where it is heard.** `gain_db` is its level everywhere else, and most of it must play at that level: quiet places over whole shots make music nobody hears. When nothing tells where somebody speaks (no transcript), set no quiet place, take -15 for the whole track, which leaves a soft voice above it, and say in `why` that you could not place the lines — in plain words, as everywhere in `why`: levels and settings are not for the reader.
- **What turns in it.** `turns` tie the story to the music: `enter`, `lift` before the answer, `open` with the reveal, `soften`, `stop`, `close`. Two to four in a short film.
- **How it ends.** Let it `close` in the last shot and `fade_out` over 2 to 4 s, so that the last sound of the place is heard.

`generate.prompt` says mood, tempo and instruments, and nothing else: “warm and unhurried, about 76 bpm, fingerpicked guitar, soft piano, strings from the turn on”. Keep out names, places and what anybody said: this text leaves the footage behind. `write` refuses a spoken line or a link. Turns, quiet places and the length are told to the model by the command. Instruments of a score: piano, guitar, strings, bass, drums.

Changing a story, keep `prompt` as it is, word for word, unless the owner wants another tune: other words are a new order. “Softer” is `gain_db`, “later” is `from`, “with piano instead of guitar” is `voices`. `required: true` only when they said the film must have music.

```json
"tracks": [{ "id": "music", "kind": "music", "from": { "shot": "view" }, "gain_db": -12, "fade_in": "0.5", "fade_out": "3",
  "quiet": [{ "shot": "back", "offset": "0:06" }],
  "generate": { "prompt": "warm and unhurried, about 76 bpm, fingerpicked guitar, soft piano, strings when it opens", "turns": [{ "shot": "view", "change": "open" }, { "shot": "back", "change": "close" }] } }]
```

#### Joins

A cut is the usual join. `dissolve 800ms` for time passing; it overlaps the shots and shortens the film. `fade_black` closes a chapter and changes no time. Not more than one or two in a short film.

#### A shot nobody filmed

First look for a cut that does without it: the question in the car, then his face, needs no one getting out. Only when `take` says a missing shot may be generated, and it matters: give `prompt`, `length` (5 to 15 s; what models take: `ai_provider models --api-type video.generate`), `purpose`, and `instead`, the cut that would do without it. `refs` are the only footage a model gets to see: the shortest stretch that says what the place or the person looks like, without sound unless the owner agreed. Say in `text` that this shot is generated.

#### A video given for its style

Material marked `[style]` shows how the owner likes it told. Look through it and say in `why` what you borrow: how it opens, how long its shots last, when the music comes in. Nothing of it — picture, sound, or as a reference for a model — goes into the film.

#### Example

```json
{
  "title": "终于看到了",
  "summary": "给没同行的家人看。先听孩子一路上在问什么，等他站住了，再跟着他的目光看过去。",
  "why": "从“到了没有”开始，大家和他一起等。看到他的表情之后才看见金字塔。最后回到走远的一家人。",
  "shots": [
    { "id": "car", "title": "还有多久？", "material": "m1", "in": "0:06", "out": "0:10", "text": "车窗外飞过的景色。", "reason": "让家里人先听见熟悉的声音。", "sound_note": "“到了没有”" },
    { "id": "look", "title": "他先看见了", "material": "m2", "in": "0:08", "out": "0:13", "text": "孩子停下脚步，抬头，回身招手。", "reason": "画面在他脸上多停一会儿，先不露出金字塔。", "sound_note": "“快看”" },
    { "id": "view", "title": "顺着手指望过去", "material": "m2", "in": "0:16", "out": "0:23", "text": "镜头移到金字塔全景，停稳。", "reason": "观众这时才知道他刚才为什么停下。", "sound": "under", "reveal": true },
    { "id": "back", "title": "一起走回去", "material": "m3", "in": "0:12", "out": "0:21", "text": "一家人的背影慢慢走远。", "reason": "结尾回到这趟旅行里的人。", "sound_note": "脚步声" }
  ],
  "tracks": [{ "id": "music", "kind": "music", "material": "m4", "from": { "shot": "view" }, "gain_db": -12, "fade_in": "0.5", "fade_out": "3" }]
}
```

`text` and `reason` are read by the family, in the request's language: concrete, short, no film jargon. `video_edit write $R --story s.json --dry-run` checks the file without storing it.
