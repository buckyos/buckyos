<!-- source: doc/zh_CN/xllm-cmd-skills.md blob: 1beafe3142d469f552f13e885af8d38c6ce5bc4d -->
# xllm: cmd_skills

An Agent can execute commands, but it does not know by nature which command to use for a kind of task, with which arguments, and how to confirm that it worked. BuckyOS fills this gap with skills (manuals): a plain-text manual written for the model to read. This article covers the mechanism of manuals: what a skill is, who each of the three kinds of skills is for, how a session discovers, selects, freezes and assembles manuals, how manuals and commands divide the work, and where manuals come from, who can install them, and what an Agent can change on its own. It is written for contributors and developers who want to understand how manuals reach the model. To write a manual yourself, check it, package it and install it, see [Skills](../sdk/app-skills.md).

## A skill is plain text

A skill is a directory: `SKILL.md` plus an optional `references/`. `SKILL.md` starts with a front matter block (metadata), followed by the body; `references/` holds longer material that the body reads on demand. The directory may contain only these two things, and every file must be UTF-8 text.

A skill brings no commands and no install scripts. A package that contains a `tools/` directory or a non-text file is rejected, with a hint to make an extension tool package instead. There are three reasons for this split:

- Installing a manual only checks and copies files; nothing runs. Text carries less risk than code, and reviewing a manual is easier for the owner than reviewing a program.
- Commands run on nodes and have their own installation path and risk level (see "How manuals and commands divide the work" below). Mixing commands into a manual would let a piece of text bypass these checks.
- The same command (such as `ffmpeg`) can be shared by many manuals and many Agents, installed once by the system, instead of each manual bringing its own copy.

The `cmd_skills` in this article's title is the name of the directory in the AgentRoot where command manuals are kept; such manuals are also called cmd skills. For the overall structure of the AgentRoot, see [xllm: Agent Runtime](xllm-agent-runtime.md).

## Three kinds of skills

| Kind | Directory | For | How it reaches the model |
| --- | --- | --- | --- |
| work (cmd skill) | `cmd_skills/<name>/` | Work sessions, UI sessions | Frozen when the session is created; the whole body goes into the `## Commands` section of the system prompt |
| plan | `plan_skills/<name>/` | Planning sessions | Not injected; the session reads the file on demand |
| goal | `goal_skills/<name>/` | Goal sessions | Not injected; the Goal's input lists the paths of the manuals it uses, read on demand |

A work skill says "which commands to use for this kind of task, and how to check the result". Its `scope` decides which sessions it goes to: `work` (the default) for work sessions created to complete concrete work; `ui` for UI sessions, which talk with the user; `ui, work` for both. A UI manual goes into the prompt of every conversation, so it should be short.

A plan skill says how a kind of goal is split, ordered and accepted. It writes no concrete commands and names no manuals. A planning session splits a goal into several Todos (to-do items, each completed by a work session), and reads plan skills to decide how to split. The planning behavior of the Jarvis template (`plan_simple`) first looks at what is available with `agent-session skill list --kind plan`, and reads at most two suitable ones.

A goal skill is written for a Goal (a long-term goal, advanced continuously by a check script and periodic wake-ups). The Goal's definition lists the manuals it uses; the input of each wake-up gives their names and paths in `<current_skills>`, and the Goal session reads them with `cat` when it needs to. The three duties of the built-in self-improvement Goal are each a goal skill (`self_improve_memory`, `self_improve_manuals`, `self_improve_tools`).

Only work skills are frozen into prompts. Plan and goal skills are method notes that are "read when needed", so they cannot declare `scope` or `commands`.

The manuals that come with the Jarvis template can serve as references: `cmd_skills/` has `ui_core`, `browser`, `aigc_image`, `share`, `skill_authoring` and others; `plan_skills/` has `plan_research`, `plan_software_change` and `plan_content_production`; `goal_skills/` has `goal_delivery`, `goal_upkeep` and the self-improvement duties above.

## What the front matter does in the mechanism

The front matter at the start of `SKILL.md` is for the system; the body is for the model. The fields take effect at the following stages (for how to write them and the check rules, see the "Write SKILL.md" section of [Skills](../sdk/app-skills.md)):

| Field | Stage where it takes effect |
| --- | --- |
| `description` | Discovery index: this one line is all that the side choosing manuals sees |
| `requires` | Discovery index: a precondition shown as is, for people and the model |
| `scope` | Selection and freezing: whether a work skill goes to work sessions, UI sessions or both |
| `platforms` | Freezing: a manual is not injected when the execution environment's system is not among them |
| `commands` | Status: shows which extension tool package each command comes from, and whether that package is installed; takes no part in freezing and checks nothing |

## The discovery index

The model does not read every manual. It looks at an index generated from the front matter. Running `agent-session skill list` in a session gives one line per manual, for example:

```text
media_check  [work] Check a delivered audio or video file with ffprobe. … — requires: a runtime with ffprobe — references: cmd_skills/media_check/references/ (1) — from media-check 0.1.0 — 518 bytes
```

A line contains, in order, the name, the kind (`[work]`, `[ui]`, `[ui,work]`, `[plan]`, `[goal]`) and the `description`, followed, where applicable, by the declared platforms (such as `platforms: macos`), `requires`, the number of files in `references/`, the package and version it came from, and its size in bytes. Plan and goal skills also show the path to read, and manuals disabled by the owner are marked `OFF`.

The usual filters are `--kind work|plan|goal` and `--scope ui|work`. Disabled manuals are not listed by default; `--all` lists them too. `--stats` adds how many times each manual has been frozen by sessions, and when it last was.

`agent-session skill status` shows each work skill as the owner sees it: its `scope`, whether it is disabled, its declared platforms, and, for each command in `commands`, which extension tool package it comes from and whether the Zone has that package installed. A command that no extension tool package provides is marked "no extension package provides it", and the commands of the standard layer are not listed. It checks commands on no machine: whether a command is there is known only when it runs.

Because selection relies only on the index, `description` is the most important line of a manual. It should say clearly "what it does" and "when to use it", so that the side doing the selection can choose correctly.

## Selection: which manuals a session takes

Different parties decide which manuals different sessions take.

```mermaid
flowchart LR
  creator["Named by the creator<br/>--cmd-skill / todo add --skill"] --> work["Work session"]
  parent["Manuals of the parent work session<br/>(inherited when none are named)"] --> work
  uiset["UI manual set<br/>template default_cmd_skills or owner setting"] --> ui["UI session"]
  named["Manuals named for a planning session"] --> cand["skill_candidates<br/>(suggestions only)"]
  cand --> plan["Planning session"] -->|todo add --skill| work
```

Work sessions: named by the creator. `agent-session create-worksession` takes `--cmd-skill <name>` (repeatable), and a Todo takes `todo add --skill <name>`. A session takes at most 8 manuals (`MAX_CMD_SKILLS`). A named manual must be a work skill that exists, is not disabled, and has `work` in its `scope`. Naming a plan or goal skill is refused, with a hint that they are read on demand. When none are named, a work session derived from a work session inherits the manuals frozen in its parent session; the manuals of UI sessions and Goals are never inherited.

The rules for naming are written in the template; Jarvis's are in `behaviors/skill_select_rule.inc`: choose by `description`; each manual goes into the prompt in full, so give only the ones that will be used, and none if none fit; a manual is a shortcut, not a rule that must be followed; a manual marked with platforms is given only to work placed on an execution environment of one of those platforms.

Planning sessions: candidates only. Jarvis's `plan_simple` declares `cmd_skills = "candidates"` among the capabilities of its behavior. Manuals named for it are not frozen; instead they are listed as `- name: description` in `<skill_candidates>` in the first input. The planning session names manuals separately for each Todo with `--skill`; a Todo without `--skill` gets no manual at all.

UI sessions: the UI manual set. The manuals a new conversation takes come from `default_cmd_skills` of that kind of session in the template's `agent.toml`: for Jarvis, both private chats (`[session.ui]`) and group chats (`[session.group]`) use `["ui_core"]`. The owner can change it on the Agent's Skills page or with `buckyos skill ui-add|ui-remove|ui-reset`. The changed set is recorded in `.meta/skills_state.json` and replaces the template's setting for both private and group chats. The set can contain only work skills that are not disabled and have `ui` in their `scope`, at most 8 of them.

## Freezing

When a session is created, its identity text, its entry behavior and all the behaviors reachable from it through `meta.next` are frozen together into the session configuration, and the manuals are frozen at the same time. Each manual is handled by these rules:

- A manual that does not exist: creation fails; this is the creator's error.
- A manual disabled by the owner: not taken, and no notice is given.
- A planning session (candidate mode): only the name and `description` are recorded, as a candidate.
- In a UI session, a manual whose `scope` is only `work`: not taken.
- A manual that declares `platforms` while the execution environment's system is not among them: not injected, and the prompt does not mention it. If the creator named it explicitly, creation fails directly; the reason speaks only of platforms and suggests putting the work on an execution environment of one of those platforms, or leaving the manual out.

Apart from platforms, freezing does not match manuals against the execution environment: whether the commands a manual uses are there is known only at run time (see "How manuals and commands divide the work" below).

What is frozen is the body without the front matter. After that, whatever manuals are installed, revised or disabled, work sessions and Goal sessions keep using the version frozen at creation; only newly created sessions see the change. UI sessions are an exception: after the Agent's prompts or manuals change, a UI session is frozen once more, with the current UI manual set and manual bodies, the next time its history is compressed, or when it continues after being idle for more than an hour. The reason is to keep the prompt stable during a continuous stretch of work: the model's output stays reproducible, and the stable prefix can be cached by the model service. After a compression or a long idle period, the prefix has to be rebuilt anyway, which is the right moment to switch to the new manuals.

After a work session is created, the host records one use, in `usage` in `.meta/skills_state.json`, for each manual it took (a session that took no manual is recorded once too). This is the source of the usage statistics.

## Assembly into the prompt

The frozen manuals are placed by the session's assembler in the `## Commands` section of the system prompt. For the overall order of the prompt, see [xllm: LLM context](xllm-llm-context.md).

- For a work session, the section starts with one sentence: the manuals below are shortcuts chosen for this session; use them if they fit, and a better approach is also fine. Then each manual gets a `### <name>` subsection.
- When a UI session takes only one manual, its body is placed directly, with no subsection heading.
- The section holds only the injected manuals. Manuals left out because their platforms do not match are not listed, and nothing is written about which commands the execution environment has: a manual the model cannot see is one this session cannot use.

`references/` does not go into the prompt. The body states the path (such as `$OPENDAN_AGENT_ROOT/cmd_skills/<name>/references/…`), and the model reads it when needed. Long material goes there, and the prompt carries only the part needed every time.

## How manuals and commands divide the work

A manual only describes how to use commands. The commands themselves come from three sources:

1. The standard layer: the commands BuckyOS provides in every execution environment, such as `agent-session`, `buckyos` and `aicc-tool`, and media understanding and generation commands such as `gen_image` and `speech_to_text`. The list is `STANDARD_TOOLS` in `src/frame/lib_opendan/src/baseline.rs`. Like common shell tools, these commands need not be declared in manuals, and no extension tool package may provide a command of the same name.
2. Extension tool packages: tools such as `ffmpeg`, `pandoc`, `python` and `chromium`, packaged as PIKG (the package format of BuckyOS) of the type `ext_tools`, installed on nodes by the system, shared by all Agents in the Zone, and managed with `buckyos ext-tools`. Some tools are large and are not put in the package: they are online items that the node downloads, such as the browser of the core extension tool package `ext-core` (about 200 MB).
3. Commands the owner has installed on their own nodes by other means.

The system does not check commands before a manual is used. A manual the Agent can see (installed, not disabled, with a suitable `scope` and matching platforms) can be named and injected; commands are judged when they are used: a command that is there runs as usual; when the package is installed but an online item the command needs has not been downloaded to this node yet, the command asks the node to download it and waits, printing progress meanwhile, and continues once it is downloaded; a failed download is reported as it is, with the reason; when the package is not installed, the `command not found` the shell returns is the honest result.

The `commands` field of the front matter lists commands outside the standard layer. It triggers no installation and affects neither installation nor freezing; it is used only to show, in `skill status`, on the Skills page and in install plans, which extension tool package each command comes from and whether the Zone has that package installed; and to compare against the commands the body actually uses during checks.

For details on execution environments and on how online items are downloaded, see [xllm: Agent Runtime](xllm-agent-runtime.md).

## Origins and records

Each manual has an origin, shown in the output of both `buckyos skill list` and `agent-session skill list --json`:

| Origin | Meaning |
| --- | --- |
| `package` | Came with the Agent template: the template's `agent` subpackage or `agent_skills` subpackage, synced when the template is upgraded |
| `installed` | Installed from a skill package (a PIKG whose `app_type` is `agent_skills`) or from a directory |
| `imported` | Installed from a draft |
| `local` | The Agent's own: added by the self-improvement Goal, or written directly in the root directory |

Two record files are under `.meta/` in the AgentRoot:

- `.meta/skills.json`: for each installed manual, the package it came from, the version, the AppId, the package digest, the security and risk levels, and who approved it (when an Agent installs on the owner's behalf, which Agent did it is also recorded).
- `.meta/skills_state.json`: disable records, usage statistics, the UI manual set set by the owner, audit records, and the switches of each duty of the self-improvement Goal.

Template sync does not overwrite files owned by installed packages, so installed manuals are not wiped out by a template upgrade.

## Installation

Installation has two steps. First, the Agent generates an install plan without writing anything. After confirmation, the installation runs with the plan's digest (`plan_digest`), and it is refused if the plan and the actual state do not match. The plan lists each manual, what it will replace, what will be removed, the outcome of the version rules, which extension tool package each command comes from and whether the Zone has that package installed, and risk notes for the owner: replacing a manual of the same name, a `scope` containing `ui`, having the Agent download and run scripts, installing software with a package manager, requiring root, reading environment variables that look like secrets, importing from text without a signature, and so on. Installation itself only checks and copies files; nothing runs.

A package is identified by its AppId: a higher version is an upgrade, while the same version with different content, or a lower version, is refused. A manual with the same name as one from another origin is refused by default and replaces it only when explicitly asked; on uninstall, the template manual it replaced is restored. For the exact commands and rules, see "Publishing and updating" in [Skills](../sdk/app-skills.md).

## Permissions

Installing a manual changes how the Agent works from then on, so installing, deleting, disabling and the UI manual set are all in the owner's hands. The Agent acts on the owner's behalf only within the conditions below.

- Installing a skill package: the caller must be a Zone administrator and this Agent's owner. A read-write Agent of the owner can also install on the owner's behalf (onto itself or onto another Agent of the owner), provided that the package's risk level is not "high". Deletion works the same way: an Agent can only delete manuals that came from a skill package and whose recorded risk level is not "high". A read-only Agent can neither install nor delete.
- Installing a directory or a draft, disabling and enabling, changing the UI manual set, switching self-improvement duties on and off: only the owner. If an Agent tries, it is refused and given the command or page for the owner to use.

The risk level of a skill package is determined by its signature. Manuals belong to the content category "Agent text": packages that come with the system, or are signed by a trusted publisher, by a user of this Zone or by that user's Agent, are low; packages that are unsigned, or signed by a contact or by someone unknown, are medium; an unsigned package, or one whose signer is unknown, that also comes from a message attachment or a link (including installation from a URL) is raised to high. When an Agent installs a package that is unsigned or whose signer is unknown, it counts as "coming from outside", that is, high, whatever source is claimed. So for an Agent to install a package it made itself, it must first sign it with `buckyos pikg sign --as-agent`; the Zone signs with this Agent's own private key.

The risk level and the risk notes of the previous section are two different things: the level decides whether an Agent can install without the owner's password; the notes are reminders about the manual's content, and the owner sees them whenever confirming an installation.

## The Agent changing its own manuals

What an Agent can change is limited. Everything that decides where a manual is used and which commands it needs is left to the owner.

Revising: `agent-session skill revise <name> --file <new SKILL.md> --reason <reason>`. Only manuals that did not come from a package can be revised (origin `local` or `imported`). A change to `scope`, `commands` or `platforms` is refused; changing these requires a draft. The old text is kept in the manual's directory as `revisions/<millisecond timestamp>.md`, and an audit record is written.

Adding: `agent-session skill add <name> --file <SKILL.md> --reason <reason>`. Only the sessions of the self-improvement Goal and the work sessions it sends out can use it, and what they add is a work skill with origin `local`. It must pass the same checks as an installed package, must have a `description` and a body, and its `scope` cannot contain `ui`.

Drafts: `skills_drafts/<slug>/`, with the same layout as a skill package plus a `draft.json`, which records where the original text came from, how it was split, which commands were verified on which execution environment, and a risk statement for the owner. Drafts have two sources: the owner gives the Agent a piece of text (`buckyos skill import` or the Skills page), and the Agent uses the `skill_import` behavior to rewrite it into a draft following the `skill_authoring` manual; or the self-improvement Goal writes a change that needs the owner's decision. A draft never takes effect by itself; the owner reviews it and then installs or discards it. For the commands, see [Skills](../sdk/app-skills.md).

The self-improvement Goal is a built-in Goal of the system, switched on by the template (Jarvis has `[session.goal.self_improve] enabled = true` in `agent.toml`). It has three duties: `memory` (tidying memory), `manuals` (keeping manuals in step with actual work) and `tools` (making the tools the Agent lacks). The owner can switch each duty on and off on the Skills page or with `buckyos skill self-improve [duty] [on|off]`. The `manuals` duty compares how work sessions with and without manuals actually performed (the usage statistics record the number of work sessions that took no manual at all), and then revises one of the Agent's own manuals, writes a draft, or gives the owner a suggestion. Changing nothing is also a normal outcome.

## Implementation

- `src/frame/lib_opendan/src/skills.rs`: listing manuals, package checks (lint), install plans and risk notes, version rules, revising, adding, the UI manual set, usage statistics, drafts, and reading and writing `.meta/skills.json` and `.meta/skills_state.json`
- `src/frame/lib_opendan/src/protocol/behavior.rs`: `SkillKind`, `SkillMeta`, parsing and validation of front matter (`split_front_matter`, `check_front_matter`, `skill_scope`, `skill_platforms`), `MAX_CMD_SKILLS`, the frozen structure `FrozenPrompt`
- `src/frame/lib_opendan/src/state/behaviors.rs`: freezing at session creation (`freeze_config`), re-freezing of UI sessions (`refrozen`), checks of named manuals (`check_named_skills`, `check_cmd_skill_names`)
- `src/frame/lib_opendan/src/runner/drive.rs`: when UI sessions are frozen again (`refresh_frozen`)
- `src/frame/lib_opendan/src/api.rs`: refusing session creation when a named manual's platforms do not match, manual inheritance for work sessions, usage recording
- `src/frame/lib_opendan/src/runner/assembler.rs`: the `## Commands` section (`commands_section`) and `<skill_candidates>`
- `src/frame/lib_opendan/src/runner/goal.rs`: `<current_skills>` in a Goal's input
- `src/frame/lib_opendan/src/template.rs`: `default_cmd_skills` and the owner's UI manual set
- `src/frame/lib_opendan/src/xagent_cli.rs`: `agent-session skill list|status|revise|add` (index line `skill_line`), `create-worksession --cmd-skill`, `todo add --skill`
- `src/frame/lib_opendan/src/baseline.rs`: the standard-layer command list `STANDARD_TOOLS`
- `src/frame/lib_opendan/src/goal.rs`: deciding whether a session belongs to the self-improvement Goal
- `src/frame/opendan/src/skill_packages.rs`: reading skill packages from the Zone, risk levels, install permissions (`agent_may`)
- `src/frame/opendan/src/service.rs`: owner-only, read-only Agent and administrator checks for the `skills.*` interface, and dispatching
- `src/frame/opendan/src/home.rs`: handling of the `skills.*` interface, checking the install plan digest
- `src/frame/opendan/src/rootfs.rs`: syncing the template's `agent_skills` subpackage, keeping the files of installed packages
- `src/kernel/buckyos-api/src/pikg_trust.rs`: the PIKG security level and risk level tables, version rules
- `src/kernel/buckyos-api/src/app_doc.rs`: `AppType::AgentSkills` and the `agent_skills` subpackage
- `src/apps/jarvis_agent/agent/agent.toml`: Jarvis's UI manual set and the self-improvement Goal switch
- `src/apps/jarvis_agent/agent/behaviors/skill_select_rule.inc`, `plan_simple.toml`, `skill_import.toml`, `goal.toml`: the rules for choosing manuals, the candidate mode of planning sessions, draft generation, how Goals read manuals
- `src/apps/jarvis_agent/agent/cmd_skills/`, `plan_skills/`, `goal_skills/`: the manuals that come with Jarvis; `cmd_skills/skill_authoring/` is the format guide the Agent follows when writing drafts
- `src/frame/opendan/web/src/pages/Skills.tsx`: the Agent's Skills page
- `cli/modules/skill.ts` in the `buckyos-websdk` repository: the `buckyos skill` command

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [OpenDAN Agent development guide](../design/sdk/OpenDAN_Agent_Dev_Guide.md) (§2.4 skills)
- [PIKG package types](../design/pikg/types.md)
