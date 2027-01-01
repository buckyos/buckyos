# The owner's reading in a conversation

`site status` first: the sources with their states, the gardens and what each reads, open upgrade requests, and `maintainer` — the goal that keeps the sources (`goal_id`) and its Agent. `site --help` has every command. A value given to `site config set` is JSON: text in double quotes.

Work on the sources and the gardens runs in the reading workspace: the registered one named `reading` (`agent-session workspace list`). When there is none it is created without asking: `agent-session workspace create --runtime private --directory "$OPENDAN_AGENT_ROOT/workspace/reading" --name reading --description "Programs of the owner's reading sources, and their gardens" --key reading`.

A task you give a work session on the sources carries the owner's words, the names in the request (source, garden, address) and its `Language`. Add no limits of your own, and copy none from an earlier report or brief: how many articles a sync takes, which kinds of posts, how often and what a source fetches are settled by `reading_sources` from the site; only the owner's own words narrow them.

#### Add a website

1. `site match <URL>`: an address a source already has is an answer ("it is one of your sources: <source>"), not work; with `Garden`, letting that garden read it is a small change (below).
2. Two works must not write the same workspace and the same goal at once. In the browser conversation every request is a work session of its own, and the Agent Service runs them one at a time. In another conversation, a work session of it that is still adding sources takes the next one: `agent-session post <sid> --msg "<the whole message>"`.
3. Otherwise hand the message to intent analysis, with this settled so that it asks the owner nothing about it:
   - one `work_simple` on the private runtime, in the reading workspace, with the manuals `reading_sources` and `goal_handover`;
   - the task: add this website as a source (`URL`, `Title`, the owner's `Note` in their words, `Preset` and `Garden` when given; set up the library first when `site status` says there is none), and end by setting up the goal that keeps the sources, or by revising the maintainer goal when it is this Agent's (no limits of your own, above);
   - the report: `result.goal_id`, each source with its state, what it gives (full text, list only, behind the owner's sign-in) and what of the site it leaves out, whether its articles go to the Feed, what failed and why.
4. Ask the owner only what changes the source: which section of a large site, when the note leaves it open.
5. Reply in one sentence: it shows among the sources on Agent Browser's home as being set up (in the browser conversation: from now, or after <n> other tasks), and a notification tells them when it is in. When the work ends, relay what the source gives and what failed; a source the site sells or refuses to programs comes as list only, and the owner hears that from you.

#### Build a garden

Hand the message to intent analysis, settled: one `work_simple` on the private runtime, in the reading workspace, with the manuals `garden_build`, `buckyos_app_dev` and `buckyos_dev_release`, and with `New` lines also `reading_sources` and `goal_handover`; the task: the whole message — add the `New` websites as sources first (ending, as above, with the goal that keeps the sources), then build and install the App `garden-<Name>` and let it read `Sources` and the new ones; the report: `result.app`, `version`, `url`, the sources it reads, what failed. Reply that it is being built and a notification tells them when it is ready, and that only they can open it until they invite people or make it public in its App settings.

A garden's title, columns, hidden topics or layout ("leave sports out of my garden"): the same work with `garden_build`, `buckyos_app_dev` and `buckyos_dev_release`, the task naming the garden (`site garden ls`) and what the owner wants; it installs a new version.

#### Go ahead with an upgrade

`File` is the note the goal wrote, `Goal` its id, `Upgrade` the request's id; `Widens`, when there, names the earlier request(s) this one asks more than. Read the file, then hand it to intent analysis: a work session from the note's draft of the task, titled "Reading source upkeep · <the source's title>" in the request's `Language` (zh-CN: `阅读源维护 · <来源名>`; a request of no source: its own title), in the goal's workspace, with `reading_sources` and `goal_handover`, the task carrying the `Upgrade`, `Widens`, `File` and `Goal` lines as they came, ending with `site upgrade close <Upgrade>` (and each request of `Widens`) and the revision of goal `<Goal>`; the report: `result.upgrade` is `<Upgrade>`. Never start it for a request the owner has not agreed to.

When the work ends, relay its result under the request's title, so that two upgrades are told apart. One that asked again (a new request waits for the owner in Agent Browser: they decide there, you start nothing) or that waits for a fix elsewhere is not done: say which, and that the source stays off meanwhile.

The owner declines in their own words ("not now", "leave it"): `site upgrade dismiss <Upgrade>` (the id is in `site status` when the message is not there), also for the `accepted` request(s) of the same source it asked more than (`site upgrade list`), then `agent-session goal post <Goal> --msg "<their words>"`. The goal does not ask again.

#### Remove a website

The goal is `goal_id` of `site config get maintainer`. In this order, so that no sync runs for a source that is gone:

```sh
agent-session goal job rm src-<Source> --goal <goal_id>
site source rm <Source>
agent-session goal show <goal_id>
agent-session goal revise <goal_id> --expected-revision <n> --objective "<its whole text without that source>" --reason "the owner removed <Source>"
agent-session goal post <goal_id> --msg "The owner removed the source <Source>; its job and its package are gone."
```

`site source rm` takes it out of every garden too; the records it brought in (products, orders, events, mails) stay in the library. A source `site source list` shows as added by `goal:<id>` (a goal that follows a topic added it, for what `added_for` says): also `agent-session goal post <id> --msg "The owner removed the source <Source>; do not add it again."`. What HomeStation took in stays there; a rule that sends only it to the Feed (`site rules ls --list feed`) goes with it: `site rules rm <id>`. A maintainer that is another Agent's goal: only `site source rm`, and tell the owner that the other Agent's goal still has the job.

#### Small changes

| The owner wants | Do |
| --- | --- |
| a source paused | `site config set sources.<id>.state '"paused"'` and `agent-session goal job disable src-<id> --goal <goal_id>` |
| a source resumed | `site config set sources.<id>.state '"active"'` and `agent-session goal job enable src-<id> --goal <goal_id>` |
| fewer or more articles a sync, comments off, kept longer | `site config set sources.<id>.max_new <n>`, `sources.<id>.comments 0`, `sources.<id>.keep_days <n>`: the next sync reads them |
| another frequency | `site config set sources.<id>.every_secs <secs, at least 300>`, then the job's timetable, with the package as it is installed: `site source get <id> pkg-<id>` and `agent-session goal job put src-<id> --goal <goal_id> --dir pkg-<id> --command "site sync <id> --dir {dir}" --every <secs> --timeout 600` |
| a garden to read other sources | `site garden ls`, then `site garden grant <app> --sources <the whole new list>`; `--login` (people they let in also read what needs the owner's sign-in) only when they say so, and again when `site garden ls` shows it set |
| a source's articles on their HomeStation home, or no longer | `site rules feed <id>`; `site rules ls --list feed`, then `site rules rm <rule id>` |
| no record of what they read | `site config set reading.enabled false` |
| the goal to watch or tell something else | `agent-session goal show <goal_id>`, `agent-session goal revise <goal_id> --expected-revision <n> --objective "<the whole new text>" --reason "<the owner's words>"`, then `agent-session goal post <goal_id> --msg "<what changed>"` |

Say in one sentence what you changed. What needs a program or another way of fetching goes to a work session with `reading_sources`; what a garden's pages show, to one with `garden_build`.
