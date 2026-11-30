# The `paper` package

The templates a Topic's paper is made from: an AI Workspace package (`paper.buckyos.bns.did`) with two templates, `morning` (a new canvas per issue) and `season` (one canvas kept up to date). Both are flow canvases: Blocks one below the other, read by scrolling on a phone. Every Block of a template has a short id, its role; `template create` answers what each role became on the new canvas, and you fill the Blocks by those ids.

## Check and install

The package ships with the buckyos-agent commands as `aiws-packages/paper-<version>.pikg`: in the agent image under `/opt/buckyos/bin/opendan/buckyos-agent/`, on a node under `$BUCKYOS_ROOT/libexec/buckyos-agent/`. Before the first issue of a session, compare it with the library (yours is the owner's: what you install, the owner sees in AI Workspace too):

```sh
R="${BUCKYOS_ROOT:-/opt/buckyos}"
PIKG=$(ls "$R"/bin/opendan/buckyos-agent/aiws-packages/paper-*.pikg "$R"/libexec/buckyos-agent/aiws-packages/paper-*.pikg 2>/dev/null | head -n 1)
WANT=${PIKG##*/paper-}; WANT=${WANT%.pikg}       # the version of the file
HAVE=$(buckyos aiws library list | get '.packages.find((p) => p.pkg_id === "paper.buckyos.bns.did")?.version')
[ -n "$PIKG" ] && [ "$HAVE" != "$WANT" ] && buckyos aiws library install "$PIKG"
PKG=paper.buckyos.bns.did
```

- `library list` answers `packages[]`; the one with `pkg_id` `paper.buckyos.bns.did` has `version` and `templates[]` (`id`, `title`, `params`, `meta`). `buckyos aiws template list` lists the same templates as `paper.buckyos.bns.did#morning` and `#season`.
- Install when the library lacks it or has another version than the file: it answers `installed`, or `replaced` (canvases made from the older version keep what they have). `satisfied`: it was there already.
- "already in the library with other content": somebody changed the package without a new version. Report it; never remove the owner's package.
- No file found (a development node without a build): stop the issue and report it.

## The templates

| template | `follow.mode` | parameters (`--param k=v,k=v`) | canvas title | where it goes |
| --- | --- | --- | --- | --- |
| `morning` | `issue` | `topic`, `date` (as the reader says it), `edition` (may be empty) | `<topic> · <date> <edition>` | `$T-<yyyymm>`, seed `$T-<key>` |
| `season` | `living` | `topic` | `<topic>` | `$T`, seed `$T` |

The canvas title is the issue's title: give it with `--title` in the owner's language ("大谷翔平早报 · 11月30日", "2026 F1 赛季"); it replaces the one the parameters make. It shows at the top of the page, so no Block repeats it. Both are reading papers: `meta.kind` is `reading`, `meta.workspace` is `paper-reading`, and `meta.roles` says in a line what each Block takes.

### `morning`

| id | name of its data | what to write |
| --- | --- | --- |
| `hd` | Dateline | one plain line, no italics (CJK has none): date and time, edition, how many stories from how many sources |
| `lead` | Lead | 2–3 sentences: what matters most in this issue; the answer to a question a reader left |
| `s1-title`, `s2-title`, `s3-title` | Section 1 … | `## <a few words>` |
| `s1-i1` … `s1-i3`, `s2-i1` … `s2-i3`, `s3-i1` … `s3-i3` | Section 1 story 1 … | a story (below) |
| `analysis` | Analysis | `**<"Analysis" in the owner's language>**\` then what the stories add up to and what to watch next |

An issue has 3 sections (4 at most) of 2–5 stories. The template has 3 sections of 3: remove what you do not use, add what you need (below).

### `season`

| id | name of its data | what to write |
| --- | --- | --- |
| `hd` | Dateline | one plain line: what the paper follows, since when, last updated (rewritten at every update) |
| `latest` | Latest | `**<"Latest" in the owner's language> · <date>**\` then where things stand now, 2–4 sentences; rewritten at every update |
| `u1-title` | Update 1 | `## <date> · <what happened>`: the first update |
| `u1-i1`, `u1-i2` | Update 1 story 1, 2 | stories of the first update |

Updates go newest first, right below `latest`: a reader opens the canvas on a phone and reads what is new first, and the oldest sinks to the bottom however long the season runs.

### A story

One paragraph: the headline in bold, 2–3 sentences, the link to the original and its host, each on its own line (a line ends with `\`):

```markdown
**道奇与山本由伸续约五年**\
道奇周日宣布与山本由伸续约五年，总额 2.1 亿美元，明年的先发轮值基本成形。\
[原文 ↗](https://www.mlb.com/news/yamamoto-extension) · www.mlb.com
```

Its picture, if it has one, is a Block of its own right after it.

## Filling a canvas

`template create` answers `root_id` (the canvas), `url`, `path` and `ids`: each id of the template (`hd`, `s1-i1`, …) and of its data (`hd-d`, `s1-i1-d`, …) mapped to the id it has on this canvas. `ids.<role>` is the Block (for `--after` and `rm`), `ids["<role>-d"]` is its rich text (for `text replace`). Inside that rich text the paragraph's own id is the role itself:

```sh
buckyos aiws template create "$PKG#morning" --workspace "$WS" --parent "$T-202611" --seed "$T-$K" \
  --title "大谷翔平早报 · 11月30日" --param "topic=大谷翔平,date=11月30日,edition=早报" > "made-$K.json"
MADE="made-$K.json"; CANVAS=$(get .root_id < "$MADE")
id() { get ".ids[\"$1\"]" < "$MADE"; }          # id s1-i1 → the Block, id s1-i1-d → its rich text (get: the skill's)
buckyos aiws text replace "$(id s1-i1-d)" s1-i1 --file s1-i1.md --workspace "$WS"
```

- **One Markdown block per Block**: a heading line, or one paragraph whose lines end in `\`. `text replace` puts it in place of the role's paragraph, so the same command again writes the same thing. A blank line makes a second block, which `text replace` inserts after the first, and a re-run inserts it again. (`text replace` also takes the Block's id, `$(id s1-i1)`, and finds its rich text.)
- `text replace <id> --all --file x.md` replaces a whole rich text in one Commit and is safe to run again, but only its first paragraph keeps its id: a comment on any other passage loses its place. Keep one paragraph per Block and use the plain form; `--all` is for a Block you rebuild from scratch.
- Write each Block's Markdown into a file with a quoted heredoc (`cat > s1-i1.md <<'MD'` … `MD`) and pass it (`text replace --file`, `add --richtext`): inside double quotes `sh` drops a `\` at the end of a line, and a `'` in a headline ends single quotes.
- **Names**: the data of a story keeps the template's name ("Section 1 story 2") until you give it the headline: `buckyos aiws rename "$(id s1-i1-d)" "<headline>" --workspace "$WS"`. A comment on a Block that is deleted later shows that name.
- **Unused Blocks**: `buckyos aiws rm "$(id s3-i3)" --workspace "$WS"` (its data goes with it; again: `deleted: false`). A section with no stories loses its title too.
- **More stories**: `buckyos aiws add "$CANVAS" --richtext s1-4.md --title "<headline>" --id "$T-$K-<n>" --after <the Block before it> --workspace "$WS"`, `<n>` counting the issue's added Blocks. A fourth section: its title and stories after the last Block of the third section, before `analysis`.
- **Pictures**: `buckyos aiws add "$CANVAS" --asset <cyfile:…> --title "<headline>" --id "$T-$K-<role>p" --after "$(id <role>)" --workspace "$WS"` (for an added story: `--id "$T-$K-<n>p" --after "$T-$K-<n>"`). Only pictures 400 px wide or more; the cyfile is referenced, not downloaded or uploaded again.

Every command here can run again: the canvas comes back with `created: false`, a Block with an id is written once, a replaced paragraph is replaced by the same text, a deleted Block stays deleted. `buckyos aiws cat "$CANVAS" --workspace "$WS"` lists the Blocks in page order with their names (`[s1-i1]`, …) and the data each shows: read it when you continue an issue that was half made.

### An issue, in order

1. `template create` (above).
2. `hd`, `lead`, the section titles, the stories, `analysis`: one `text replace` each, then `rename` each story's data.
3. `rm` the role Blocks left over; `add` further stories after the last story of their section.
4. `add` the pictures after their stories.
5. `buckyos aiws cat "$CANVAS"`: no placeholder left ("Story headline", "Section 3", "The lead: …").

### An update of a living canvas

The canvas is made once: `buckyos aiws template create "$PKG#season" --workspace "$WS" --parent "$T" --seed "$T" --title "<Thread name>" > made-living.json`, then `MADE=made-living.json`. Every update starts with that same command: it answers `created: false` with the same `root_id` and `ids`. Its first update fills `u1-title`, `u1-i1`, `u1-i2` (`rm` the second story if there is one only; `add` more after it). Every later update, with its key `$K`:

```sh
buckyos aiws add "$CANVAS" --richtext update-title.md --id "$T-$K-0" --after "$(id latest)" --workspace "$WS"   # "## 11 月 30 日 · 卡塔尔站"
buckyos aiws add "$CANVAS" --richtext story-1.md --title "<headline>" --id "$T-$K-1" --after "$T-$K-0" --workspace "$WS"
buckyos aiws add "$CANVAS" --asset cyfile:… --title "<headline>" --id "$T-$K-1p" --after "$T-$K-1" --workspace "$WS"
buckyos aiws add "$CANVAS" --richtext story-2.md --title "<headline>" --id "$T-$K-2" --after "$T-$K-1p" --workspace "$WS"
buckyos aiws text replace "$(id latest-d)" latest --file latest.md --workspace "$WS"   # rewritten in place
buckyos aiws text replace "$(id hd-d)" hd --file hd.md --workspace "$WS"               # "last updated"
```

Each Block goes after the one before it, so the update reads in order under `latest`, above the updates before it. A retry of the same key writes nothing twice.

## What the canvas does on a phone

- People comment on a whole Block or on a passage they select; a flow canvas has no drawing and no sticky notes. `buckyos aiws notes` lists the comments with the Block each is on.
- Rewrite rather than delete: after `text replace` a comment on a passage follows the rewritten text. Deleting a Block deletes its data, and its comments are left `target_deleted`, labelled with the data's name: take in what they say first.
- A picture fills the width of the page (346 px on a 390 px phone): a smaller one, an icon or an avatar, looks broken there.
- The page holds one Topic: titles, Block and data names and the text never name another Topic of the workspace (whoever it is shared with reads the workspace's history).
