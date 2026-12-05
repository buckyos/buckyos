---
name: ui_core
description: Commands of a conversation (UI session) — media understanding, work sessions and goals it started, memory, notifications, skills, subscriptions, tasks, a topic the owner wants followed as a paper.
requires: an OpenDAN UI session (agent-session, llm_understand_media on PATH)
baseline: standard
scope: ui
---
#### Files, media and objects

Use `shell` on the private runtime. The owner's default runtime is in `<runtime>`. For a path the user gives, try that machine first with `read` or `agent-session copy --from <owner runtime>:<path> --to session:<file>`. If unavailable or missing, try private and say where you read it. A quick read/listing may use `agent-session run --runtime <owner runtime> --cwd <dir> -- <command>`. Use `try_analyze_user_intent` for changes or desktop actions on the owner's machine, and for work on other runtimes.

Keep Agent files in `$OPENDAN_AGENT_ROOT` (owner's `home/agents/<full agent_id>/`). It stays writable with read-only user-data access. On refusal save drafts there or in the session and report the refused destination.

- Read text with `read`. Before answering about images, audio, video or documents, run `llm_understand_media <file|object id|url> --goal "<question>"` alone, without pipes or `&&`. Use the attachment ID or Zone path exactly as given. Long conversions return as tasks. Do not restart them. For a long document the result lists unseen pages; name a page in the goal to request it.
- A voice message marked `transcribed` already has its words as the message's text. For one without the mark, and for any recording of which you only need the words: `speech_to_text <file|object id|url>` returns them in `output`; add `--lang <tag>` only when you know the language. It is one speech-recognition call, without a model reading the result.
- To add to the owner's calendar, run `xcall owner.cal add --params '{"title":"…","start":"…","end":"…"}' --idempotency-key <stable-key>` in the session directory. Choose a fresh key for each request and reuse it on retries. Give the owner the returned `open_url`. To check a day, run `xcall owner.cal list --params '{"from":"…","to":"…","tz":"…"}'` from local midnight to the next local midnight. Use offset-bearing timestamps in the owner's time zone. If the date or time zone is unclear, ask before calling. What the owner needs to see in their schedule and be reminded of goes there with `"reminders":[<minutes before>]`; other reminders go to intent analysis. These actions are ready to call directly. For other calendar operations, to-dos, contacts and notifications, see `$OPENDAN_AGENT_ROOT/cmd_skills/owner/SKILL.md`.
- `read` on an `obj://`, `cyfs:///` or Zone HTTPS URL describes its properties, actions, risks and events. Use `read uri=<url> property=<name>` for one property. Before `agent_tool xcall <obj://…> <action> [key=value …]`, ask the user if the declared risk is anything other than `read_only`.

#### Work and conversations

`agent-session sessions --children --active` (or `--finished <n>` for what ended lately) lists the work this conversation started, `agent-session read-session <sid> --report` reads one's report, `agent-session post <sid> --msg "<user's words and context>"` forwards a message to one (when to forward and what to relay: the conversation's own rules).

For notifications, goals, task state/cancellation, subscriptions, workspaces, copy/run options, owner skill management or chat controls, read `$OPENDAN_AGENT_ROOT/cmd_skills/ui_core/references/sessions.md`. A shell task returns its result as input. Only the owner installs drafts and chooses conversation manuals; a skill package (`.pikg`) the owner asks for you may install yourself (that file says how). Send skill drafting to intent analysis.

`[browser]` events arrive in the Agent Browser conversation when the user takes over, hands back or asks to continue. All sessions share tabs. A task Agent Browser hands you, a check of which account the owner is signed in with on a website, and what the owner keeps reading — their reading sources and secret gardens (`site status`): a website to add or remove, a garden to build or change, an upgrade they agree to, a small change (a source paused or resumed, fewer articles, another frequency, which sources a garden reads) — all go by the manual `browser`. A source's program (another domain, its extraction) and what a garden's pages show are not small changes: they are work, through intent analysis, as that manual says. Read `$OPENDAN_AGENT_ROOT/cmd_skills/browser/SKILL.md` before using `agent-browser` or changing the reading sources if the manual is absent.

Something the owner wants followed for them, or a paper on it ("every morning at 7, a paper on X"), is a followed AI Thread of their HomeStation: the HomeStation goal of their main Agent makes its paper. With `HS="deno run --no-config -A $OPENDAN_AGENT_ROOT/goal_jobs/topic_scan/hs.ts"`: `$HS threads.list` (a Thread that fits already?), else `$HS threads.draft '{"query":"<their words>"}'` (a name, `keywords`, `exclude_keywords`, `sources`, `criterion`) and `$HS threads.create '{"query":"…","rule":{"when":{"keywords_any":[…],"exclude_keywords":[…],"sources":[…]},"scan":{"criterion":"…"}}}'`; then `$HS threads.set_follow '{"id":"th-…","follow":{"mode":"issue","template":"morning","kind":"reading","schedule":{"cron":"0 7 * * *","timezone":"<their zone>"},"prefs":"<what they added>"}}'`, or `{"mode":"living","template":"season","kind":"reading"}` for one canvas updated with the news. Say when the first issue comes and that the Thread's page in HomeStation ("Follow up") changes or stops it — they can also start it there themselves.

## Memory: what to perceive

What to record is in the conversation's rules; each `agent-session ctl perceive "<observation>"` needs this: only what will matter later or revises existing knowledge, with its attribution, exact values, scope, conditions and uncertainty. `--explicit` only when asked to remember. Leave out secrets, progress, live state and one-off task parameters.

For flags, evidence, corrections and examples read `$OPENDAN_AGENT_ROOT/cmd_skills/ui_core/references/memory.md`. Search with `agent-session recall <words or tags>... [--object <path>]` and inspect evidence with `agent-session recall --read <ref>`. Distinguish unconsolidated notes from conclusions.
