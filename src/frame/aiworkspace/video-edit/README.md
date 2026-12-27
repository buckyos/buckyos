# video-edit — the data of a smart video edit

Shared by the Desktop (`@video/`, [ui/video](../../desktop/src/app/aiworkspace/ui/video)) and the Agent's `video_edit`
command ([lib/video_edit](../../../tools/buckyos-agent/lib/video_edit)). Pure TypeScript: no clock, no random, no
network, no DOM. The requirements are in `notepads/smart-video-editing-todo.md`.

| File | What is in it |
| --- | --- |
| `model.ts` | A story with video cuts, photo holds, joins, motion, timed captions, sound, tracks, linked events and clock times |
| `timeline.ts` | When each shot, track and event plays in the film, and what is wrong with a story |
| `edits.ts` | A person's change to one shot; an Agent's proposal laid over what changed meanwhile |
| `manifest.ts` | The frozen edit list a film is made from, and the input of Workflow `media.montage` |
| `analysis.ts` | What was looked at and heard, the questions put to the vision model, and reading its answers |
| `studio.ts` | Where all of it lives in a Workspace: tables, directories, canvases, their ids and operations |
| `message.ts` | What the Agent is told of a request |
| `digest.ts` | A content name that also works on a page served over plain http |

Rules that hold across the files:

- Order comes from the order keys of the rows, and film times are always computed (`timeline.ts`), never stored as the
  truth. `media.montage` computes the same times in Rust; `video_edit_test.ts` and the Workflow tests share the samples of
  `fixtures/pyramid.ts`.
- Analysis belongs to the original's object id, not to a story: a second story pays for nothing twice.
- The media library (`vs-library`) shows the workspace's originals in a standard directory block (`vs-library-files`)
  bound to `vs-raw`. Imports from the Zone or device use this directory. Picks from other workspace directories
  retain their own file references and access checks. Each project's selection and roles live in `vs-materials`.
- Both photos and video are `footage`. A photo uses `photo: true`, starts at zero, holds for `out_ms` and is silent.
  `media.shots` returns one preview for analysis. Its 3000 ms window sets the default hold and puts no limit on display time.
- The existing shot table stores the photo flag in the `source` JSON cell and visual decisions (`motion`, `captions`)
  alongside the transition in the `join` JSON cell. `shotOf` and `shotValues` map them to independent shot properties.
  The manifest and `media.montage` take these as shot properties, with only `type` and `ms` in the join.
- Dissolves, wipes and slides overlap both shots. Fades keep the running time. Each subtitle's `start_ms` and `end_ms`
  are relative to the shot's first frame. Check for clashes in film time after placing the shots. The renderer applies
  the camera move to the original before joining and burns the subtitles into the joined film.
- A film is made from the manifest frozen when it was asked for. Later changes to the story make another film.
- A story says what its music does (where it enters, turns, steps back and ends); the notes and the sound come with the
  film. Both are kept on the track, so a cut that moves only places the same sound anew. If instrumental generation
  fails, the film can use a [local CC0 loop](../../../tools/buckyos-agent/lib/music/library/README.md).
  The film records that choice in its track origins and warnings. The story keeps its original music request.
- Everything is an ordinary Workspace entity, so tables, directories, comments, history and permissions work as usual.

```bash
deno test --no-config --allow-read src/frame/aiworkspace/video-edit
deno run --allow-read src/frame/aiworkspace/video-edit/tools/timeline.ts [story.json]
(cd src/tools/buckyos-agent && deno test -A lib/video_edit)
# footage to try it with: marked clips, and a small story for tests/dv/aiworkspace.video.spec.ts
deno run --allow-read --allow-write --allow-run --allow-env src/frame/aiworkspace/video-edit/tools/samples.ts <dir> [--big]
```
