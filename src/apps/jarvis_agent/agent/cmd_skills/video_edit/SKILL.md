---
name: video_edit
description: Edit the owner's own videos in an AI Workspace — take a `[video_edit request]`, look through the footage once, write a story as a canvas of shots, change one from what the owner says, and cut the film (originals only, or with generated shots and music where the owner allowed it).
requires: the standard command video_edit on PATH, a read_write Agent, an AI Workspace with a video studio (its `vs-…` tables), the Zone's Workflow service with ext-core's ffmpeg, and a model for `llm.vision`; speech recognition, video models, and for new music `llm.compose` or `audio.music`, only for what needs them
commands: video_edit
---
#### What this is

The owner picks videos in AI Workspace, says what they want to remember, and reads a story before anything is made. The Workspace keeps everything: the request (a row of `vs-jobs`), what was found in the footage, each story as a canvas of its own, the films. You write the story and answer changes. `video_edit` looks, checks, stores and cuts. `video_edit --help` has every option and the story file's fields.

A request arrives as a message starting with `[video_edit request] <id>`. One work session handles one request, `--key video-edit-<id>`, manual `video_edit`, `--model llm.write` for a story or a change, `llm.chat` for a film. The message is only the pointer: the row says what was asked and allowed, and a second message about the same id is the same request. Whoever starts the work session passes on the id and nothing about which models or tools there are; where an order says more, `take` counts.

```bash
WS=<workspace id>  R=<request id>
video_edit take $R --workspace $WS     # what was asked, the material (m1, m2, …), what may be used
```

`taken` names the work session that has it: end, and give that id. `done` or `stopped`: end and say so. After a restart run `take` again and go on; every verb finds what is already done. A request that was spoken is written down by `take`; `not_heard`: `report` as `waiting` and ask the owner to write it.

`write` and `film` close a request. When neither fits, `report` does, with what the owner should read: the page shows it as being worked on until then, so never end the session before one of the three.

#### Write a story (kind `story`)

1. `video_edit look $R` — each original once: stills, speech, stretches. Known ones cost nothing. A file that failed is named; go on with the others and say which one is missing.
2. `video_edit clips $R` — read all of it, page by page, before you decide. Times are of the original. `(from afar)` stills are seconds apart, `[inferred]` and `[unsure]` are guesses, speech marked `somewhere in it` has no usable times. What it says of a picture was seen by a model already: do not go through the stills again. Only where a choice hangs on something it leaves open, look closer at that stretch, `look --material m2 --time 0:08-0:15`, or ask about one still, `llm_understand_media <cyfile id> --goal …`. The originals are not on this machine.
3. Decide the story, then write the file: `$OPENDAN_AGENT_ROOT/cmd_skills/video_edit/references/story.md` says how, with the example. Read it first.
4. `video_edit look $R --story story.json` — a close look at every stretch you use. Read what it finds: does the shot show what you wrote, from its first frame to its last? Change the story where it does not.
5. `video_edit write $R --story story.json`. A refusal stores nothing and lists every reason; correct them and write again. Notes are for you to act on: a line cut in the middle, a sound nobody could check.

Decide about music here too: `take` says whether new music is allowed and by which way it would come. The story only says what the music does; nothing is composed before the film. Do not make the film, a picture or music: the owner reads the story first and asks for the film. Ask nothing that a good proposal answers. Without a subject, find what the footage itself is about and propose one story.

#### Change a story (kind `revise`)

```bash
video_edit story <story id> --workspace $WS --out s.json     # its times, and the file to change
```

Change only what was asked, of the story as it is now: words that were asked before and are asked again are meant again. Keep every `id`; leave the other shots as they are, word for word. Then steps 4 and 5. “Two seconds longer” needs two more seconds of the same thing in the original: a close look at the added stretch decides. When they are not there, do not stretch, repeat or generate: `report --state waiting` with what is missing and one or two shots that could do instead. When it is unclear which place is meant, ask about that place only. `changed_meanwhile`: the owner changed the same cut; print the story again and tell them both versions, do not decide for them.

A new telling or a blend (“the opening of A, the middle of B”) is a `story` request with `starts from`: print those stories, write a new file, and make the parts lead into each other. Without one, `take` lists what was told already: tell it another way, not the same cuts under another title. The old ones stay.

#### Make the film (kind `film`)

`video_edit film $R --workspace $WS`. It cuts exactly the edit list the owner asked for, not the story as it is now. It waits for the result; run it again after a `retry: true` error, a lost connection or a restart, and it goes on. Generated shots and music are paid once: a running task is waited for. When it cannot go on, the row already says why; put what the owner can do about it into words with `report`.

The owner asked for this film with the music in its edit list, and `film` itself finds out by which way that can be had. Run the command as it is: no script of your own around its parts, nothing switched off.

- `no such encoder`, `tools_missing`: the Zone lacks ext-core; see `buckyos_admin`.
- `file_not_usable`: an original was removed, replaced, or may not be taken out. Name it; another file of the same name is no replacement.
- `made_too_short`, `cannot_generate`: offer the shot's `instead`, or another cut.
- `credit_insufficient`, `quota_exhausted`: say so; nothing was lost.

The command chooses how to generate music.

- `llm.compose` writes a score as text, and the Zone plays it into a WAV file. Instrumental, up to 5 minutes. It needs no music model.
- `audio.music` returns the sound itself from a music model. Used when nothing can compose, for singing, or with `"by": "audio"`.

The command keeps the score and the sound. Moving a cut or changing the volume or a fade only changes the mix. Changing instruments (`voices`) reuses the score. Changing `prompt` orders a new tune.

When an allowed instrumental track cannot be generated or its score fails validation, `film` picks a loop from the local CC0 library. This also covers `required` instrumental tracks. A `music_fallback` warning gives the reason, title, artist, license and source. Tell the owner which library track they hear and why. The choice applies to this film. A new request can try generation again and incur a charge.

The library does not replace a song with vocals, a voice track, a file the owner selected or an unfinished model task. When no suitable music is available, `no_music` means the film keeps the shots' own sound. Report the specific reason.

- `no_way_to_music`: neither way is there. Name both. The absence of a music model alone is none: a score may still do.
- `account`: Credit or a limit is used up. No model is missing.
- `bad_score`: the score could not be played, and it was paid for. When the owner asks for the film again, that is a new order.
- `music_needed` means the required track is still missing. Run `film` again once the owner resolves the problem. This can place a new order.

#### Report

Say what the owner can open now: the story's title, its length, the reason behind its opening and its ending in one sentence each; for a change, which shots changed and what followed from it; for a film, its length and size, and whether anything in it was generated: music written by a model and played here is generated music. Name what is unconfirmed. Give the `url` of the canvas or the film directory. Include tokens and minutes from the results. Never paste transcripts or stills of the family into other places.
