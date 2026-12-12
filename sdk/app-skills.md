<!-- source: sdk/zh_CN/app-skills.md blob: 3244e12d04c00f8fa8766e24524675307be61547 -->
# Skills

A skill (manual) is a plain-text guide written for an Agent: which commands to use for a kind of task, how to check that it worked, and what pitfalls to avoid. This article walks you through making a skill package from scratch: writing `SKILL.md`, checking it locally, packaging it as a `.pikg`, installing it on your own Agent, and publishing a new version. It is written for developers who want to teach an Agent to do a kind of task. For how manuals are selected, frozen and placed in prompts, and who can install them and how risk levels are set, see [xllm: cmd_skills](../doc/xllm-cmd-skills.md).

## Before you start

Decide two things first.

First, which kind to write. There are three kinds of skills. A work skill goes in `cmd_skills/<name>/` and describes which commands to use for a kind of task, the steps, how to check, and the pitfalls; when a session takes it, its whole body goes into the prompt. A plan skill goes in `plan_skills/<name>/` and describes how a kind of goal is split, ordered and accepted, without commands. A goal skill goes in `goal_skills/<name>/` and is a method kept by a Goal (a long-term goal of the Agent) for itself. In most cases you will write a work skill.

For a work skill, you also decide which sessions it is for: work sessions, created to complete concrete work (`scope: work`, the default), or UI sessions, which talk with the user (`scope: ui`). A UI manual goes into every conversation, so it should be very short.

Second, where the commands come from. A skill can only be text: it cannot bring commands, binaries or install scripts. The commands a manual uses are either standard commands available in every execution environment, or come from an extension tool package (a PIKG of type `ext_tools`, enabled by a Zone administrator in Desktop under Settings › Extension Tools or with `buckyos ext-tools`; to make one yourself, start with `buckyos pikg init --kind ext-tools`), or are installed on the node by the owner. The manual only writes the command names in its front matter. To deliver new commands with a manual, make an extension tool package and a skill package, and publish each separately.

Tools: all commands in this article use the `buckyos` command line. On a machine with BuckyOS installed it is `/opt/buckyos/bin/buckyos`; in a project that has the websdk installed (npm package `buckyos`), you can also use `npx buckyos`. Packaging and checking work offline; installing needs a running Zone and Agent. For setting up the environment, see [Setting up the development environment](dev-environment.md).

## Step 1: Create the directory

The example below makes a work skill that checks audio and video files, with the package name `media-check` and the manual name `media_check`:

```text
media-check/
└── skills/
    └── cmd_skills/
        └── media_check/
            ├── SKILL.md
            └── references/
                └── no-duration.md
```

`skills/` is the content of the package. The rules are:

- Each skill is `<kind directory>/<name>/SKILL.md`, optionally with files under `references/`. A package can contain several skills, and can mix all three kinds.
- A skill directory may contain nothing other than `SKILL.md` and `references/`; otherwise the whole package is rejected. A single `.md` placed directly under `cmd_skills/` is not a skill and is rejected as well. Other files at the root of `skills/` (such as a `README.md`) cause no error: the check result lists them in `ignored_files`, and they are not placed on the Agent at installation.
- All files must be UTF-8 text. If there is a `tools/` directory or a non-text file, the whole package is rejected.
- `<name>` may contain only letters, digits, `_`, `-` and `.`, cannot start with `.`, and is at most 200 characters long. Using only lowercase letters, digits, `_` and `-` is recommended.

## Step 2: Write SKILL.md

### front matter

`SKILL.md` starts with a front matter enclosed between two `---` lines:

```markdown
---
name: media_check
description: Check a delivered audio or video file with ffprobe — duration, codecs, resolution. Use it when a work must confirm that a media file it produced or received meets a stated length or format.
requires: a runtime with ffprobe (an extension package or the owner's own install)
commands: ffprobe
scope: work
---
```

The front matter is not full YAML. The parser reads `key: value` line by line and strips the quotes around values. Write each field on one line and separate list items with commas; do not write multi-line values or lists in `- item` form.

| Field | Value | Check | Notes |
| --- | --- | --- | --- |
| `name` | The manual name | If present, must equal the directory name, or the package is rejected | Optional |
| `description` | One or two sentences | Warning `no_description` if missing | Say what it does and when to use it. When an Agent chooses manuals, this line is all it sees |
| `requires` | Free text | Not checked | A precondition for people, shown in the manual list |
| `commands` | Command names, comma-separated | Only work skills can have it; rejected in plan and goal skills | List only commands outside the standard commands |
| `scope` | `work`, `ui`, `ui, work` | Other values are rejected; only work skills can have it | Defaults to `work` |
| `platforms` | A combination of `linux`, `macos`, `windows` | Other values are rejected | No restriction by default. Manuals that work only on some systems are discouraged; write it only when that is really so. When it is declared, a session whose execution environment's system is not among them does not get the manual, and work named for such an execution environment is refused |

Plan and goal skills cannot have `commands` or `scope`; they usually have only `name`, `description` and `requires`. The `baseline` line of earlier manuals is no longer needed: it is read and ignored, and the checks do not look at it.

`commands` need not list the tools that come with the shell or the BuckyOS standard commands (`agent-session`, `buckyos`, `aicc-tool`, the media generation commands and so on; the full list is `STANDARD_TOOLS` in `src/frame/lib_opendan/src/baseline.rs`). Whether or not you write `commands` affects neither whether the package can be installed nor whether the Agent can use the manual. It is only for display: the Skills page, `skill status` and the install plan show which extension tool package each command comes from, and whether the Zone has that package installed. The system does not check commands before a manual is used; whether a command is there is known only when it runs. Online items of extension tool packages (such as the browser of `ext-core`) are downloaded the first time they are used; see [xllm: Agent Runtime](../doc/xllm-agent-runtime.md).

### Body

The body is what the model reads. The following points decide whether it is useful:

- Put the commands to run in `bash` or `sh` code blocks. The checker finds the commands the manual actually uses in these code blocks and compares them with `commands`; label code blocks in other languages with their language.
- Say what counts as done. For example: "Success: every stated requirement is met by a value read from this output; report the values you read." Acceptance criteria are what models most often lack.
- Write pitfalls, not common knowledge. The model already knows how to use a shell; the value of a manual lies in the options, order and traps specific to this scenario.
- Do not copy interface descriptions that will go out of date; say to look at `--help`, `buckyos command describe` or the source code.
- Keep the length under control. The body of a work skill goes into the session's prompt in full. It is recommended that a UI manual not exceed 16 KiB and a plan manual not exceed 3 KiB; beyond these sizes you get a warning. Put long tables, uncommon procedures and complete examples in `references/`, and say in the body when to read which path. Write the path as its location after installation, for example `$OPENDAN_AGENT_ROOT/cmd_skills/media_check/references/no-duration.md`.
- A plan skill says "how to split, in what order, how to accept", and says "this step needs a manual that does X". It does not write concrete commands, and does not write ways of naming manuals such as `create-worksession` or `--cmd-skill`.
- Do not copy keys, tokens or personal data.

The following are not errors, but they are shown to the owner as risk notes at installation, so avoid them unless needed: having the Agent download a script and run it directly (`curl … | sh`), installing software with a package manager (`apt-get`, `pip install`, `brew install` and so on), requiring root (`sudo`), and writing all-uppercase variables whose names look like secrets (containing `TOKEN`, `SECRET`, `PASSWORD`, `API_KEY` and so on).

The body of `media_check`:

````markdown
# media_check

Read the facts of the file as JSON and check them against what the work asked for:

```bash
ffprobe -v error -show_format -show_streams -of json "<file>"
```

- Duration: `format.duration`, in seconds.
- Video size: `width` and `height` of the stream whose `codec_type` is `video`.

Success: every stated requirement is met by a value read from this output; report the values you read.

For containers that report no duration, read `$OPENDAN_AGENT_ROOT/cmd_skills/media_check/references/no-duration.md`.
````

The manuals that come with the Jarvis template (in the repository under `src/apps/jarvis_agent/agent/cmd_skills/` and the neighboring directories) are ready-made references. Among them, `skill_authoring` is the format guide the Agent follows when it writes manuals itself; its content matches this section.

## Step 3: Generate the package metadata

Run this in the project directory:

```bash
cd media-check
buckyos --non-interactive pikg init . --name media-check --owner did:bns:<your-name> --kind agent-skills --source ./skills
```

Because `skills/` already exists, it only generates two files (when the source directory does not exist, it also writes a skeleton). `dapp_meta/app.json` is the identity of the package; below is the result with `--owner did:bns:devtest`:

```json
{
  "schema_version": 1,
  "did": "did:bns:media-check.devtest",
  "name": "media-check",
  "version": "0.1.0",
  "owner": "did:bns:devtest",
  "author": "did:bns:devtest",
  "show_name": "media-check",
  "categories": ["agent_skills"],
  "permissions": [],
  "selector_type": "single",
  "service_config_tips": {}
}
```

`categories` must be `["agent_skills"]`. The package's AppId is derived from `did`; here it is `media-check.devtest.bns.did`. All the version rules below go by the AppId.

`dapp_meta/pikg.json` describes how to package: a single subpackage, `agent_skills`, whose content is taken from `../skills` and output to `../dapp_dist`, with the file name `media-check-0.1.0.pikg`.

## Step 4: Check locally

```bash
buckyos pikg doctor ./dapp_meta
```

Run it in the project directory. By default, the command line can only read the current directory, the paths given in the command and a few system directories. If you run it elsewhere, `../skills`, which `pikg.json` points to, is outside the readable range, and you get a `metadata_schema` error ("read access is outside system-default", or `developer-default` when using `npx buckyos`). In that case add the global option `--allow-read <project directory>`; the same applies to other files used later (such as the key used for signing).

The output is JSON. Look at two places: `data.healthy`, and the item named `skill_lint` in `data.checks`. When `media-check` passes, it looks like this (excerpt):

```json
{
  "name": "skill_lint",
  "status": "ok",
  "digest": "sha256:…",
  "skills": [{ "kind": "work", "name": "media_check", "scope": "work", "size": 518, "commands": ["ffprobe"] }],
  "warnings": []
}
```

Checks fall into two groups. Problems that prevent installation are errors: the `status` of `skill_lint` is `error` and `healthy` is `false`. They include a wrong layout, a missing `SKILL.md`, a `tools/` directory, a non-UTF-8 file, a misspelled fixed value, a `name` that differs from the directory name, and a plan or goal skill with `scope` or `commands`. For example, a package that contains `tools/install.sh` gets:

```text
`tools/install.sh`: a skill is text only and brings no command or install script; publish the commands as an extension package and name them in the manual's `commands`
```

Everything else is listed in `warnings`. Each warning has `code`, `level`, `where` and `note`, and does not affect `healthy`:

| `code` | Level | Meaning |
| --- | --- | --- |
| `no_description` | Medium | No `description` |
| `undeclared_commands` | Low | A code block uses a command that `commands` does not list |
| `unused_commands` | Low | A command is listed in `commands` but the body never mentions it |
| `ui_manual_large` | Low | A UI manual is larger than 16 KiB |
| `plan_manual_large` | Low | A plan manual is larger than 3 KiB |
| `plan_depends_on_commands` | Medium | A plan manual contains commands or ways of naming manuals |
| `network_script` | High | Something like `curl … \| sh` |
| `package_manager` | Medium | A package manager is used |
| `privilege` | High | `sudo` is used |
| `secrets` | Medium | A variable whose name looks like a secret appears |
| `ui_scope` | Medium | `scope` contains `ui` |

Note: even when the check finds errors, `doctor` itself exits with 0, so scripts must check `healthy`. The `build` of the next step fails outright on errors.

## Step 5: Package

```bash
buckyos pikg build ./dapp_meta
buckyos pikg pack ./dapp_dist
buckyos pikg info ./dapp_dist/media-check-0.1.0.pikg
```

`build` packs `skills/` into `dapp_dist/agent_skills.tar.gz`, and generates `APPDOC.json` (the package's metadata document), `PACKAGE_META.json` and `.buckyos-pikg-dist.json`, which records the build result. Both `build` and `pack` run the same checks again; if there are errors they produce nothing and report `SKILL_LINT_FAILED` (exit code 6), with each item listed in `details.errors`.

`pack` generates `dapp_dist/media-check-0.1.0.pikg` (about 3 KB in this example) and verifies it on the spot. `info` strictly verifies the whole package and then outputs its identity. For this example, the key points are:

| Field | Value |
| --- | --- |
| `valid` | `true` |
| `app.app_type` | `agent_skills` |
| `app.app_id` | `media-check.devtest.bns.did` |
| `subpackages[0].pkg_id` | `all.agent_skills.media-check.devtest.bns.did#0.1.0` |
| `app_doc_form` | `unsigned` (not signed yet) |
| `signature_validation` | `not-present` |
| `offline_content_validation` | `passed` |

`test/skills_pikg_sample/` in the repository is a complete sample with one work skill and one plan skill. You can copy it elsewhere and run through these steps with it.

## Step 6: Install on your own Agent

### Who can install

| Source | Who can install |
| --- | --- |
| `.pikg` package (file or URL) | The Agent's owner, if the owner is a Zone administrator. A read-write Agent of the owner can also install on the owner's behalf, provided that the package's risk level is not "high" |
| Directory, draft | Only the Agent's owner |

A package's risk level is determined by its signature and its source; the rules are in the "Permissions" section of [xllm: cmd_skills](../doc/xllm-cmd-skills.md). As a developer, remember two points: an unsigned package installed from a URL has a high risk level; and when an Agent installs an unsigned package, it also counts as high, so the command stops with `PASSWORD_REQUIRED` and gives the command the owner must run. A read-only Agent cannot install anything (`PERMISSION_DENIED`).

### Installing from the command line

Run as the owner (`buckyos auth whoami` shows the current identity; the Agent's ID can be looked up with `buckyos agent list` and is the full AgentId, such as `jarvis.test.buckyos.io`):

```bash
# During development, install the directory directly; the package name is the directory name
buckyos skill install ./skills --agent <agent_id>

# Install the built package
buckyos skill install ./dapp_dist/media-check-0.1.0.pikg --agent <agent_id>

# When the package is online, you can also give a URL
buckyos skill install https://example.com/media-check-0.1.0.pikg --agent <agent_id>
```

Installation has two steps. First, the Agent generates an install plan and writes nothing. The plan lists each manual, what it will replace, what will be removed, the version decision, which extension tool package each command comes from and whether the Zone has that package installed (the terminal lists only the commands no installed package provides), and the risk notes (the content risks in the table of the previous step, plus replacing a manual of the same name, a directory installation having no package digest, and so on). In a terminal you are asked `[y/N]`. In a non-interactive run, add the global option `--yes` (such as `buckyos --yes skill install …`); otherwise the command exits with `CONFIRMATION_REQUIRED`, and the error details carry the plan. After confirmation, the Agent verifies the plan digest and copies the files; nothing runs.

A `.pikg` can be at most 64 MiB. The command line first checks it locally, puts it into the Zone through the control panel, and then the Agent reads it back, checks it again and determines its risk level.

The plan checks commands on no execution environment. An extension tool package that is not installed does not block installation; when it is needed, a Zone administrator enables it with `buckyos ext-tools enable <package>`.

During development, installing from a directory over and over is the most convenient. A package installed from a directory takes the directory name as its identity and has no version rules: change the manual and install again, and its manuals are updated and those no longer in the directory are removed.

### Installing from the interface

Open the `.pikg` in Files in Desktop. The system install dialog asks you to choose one of your Agents, shows the same plan, and installs after you confirm. When it is done, you can open this Agent's Skills page directly. The Skills page also lets you view, disable and delete manuals, and manage drafts and the UI manual set.

### After installation

```bash
buckyos skill list --agent <agent_id>
buckyos skill status --agent <agent_id>
```

`list` lists the Agent's manuals; installed ones show their origin and the package and version they came from. Add `--stats` to see how many times each manual has been used by sessions, and how many work sessions took no manual at all. `status` shows, for each work skill, its `scope`, whether it is disabled, its declared platforms, and which extension tool package each command comes from and whether the Zone has that package installed.

An installed manual only applies to work sessions created afterwards; existing work sessions keep using the version frozen when they were created. Work skills are chosen by `description` by the side that creates the work session; you can also ask the Agent in a conversation to use this manual for a task. A manual whose `scope` contains `ui` does not join conversations automatically after installation; the owner must add it to the UI manual set:

```bash
buckyos skill ui-add media_check --agent <agent_id>
```

Once it is added, new conversations take it immediately; existing conversations take it at the next history compression, or when they continue after being idle for more than an hour. `ui-list` shows the current set, `ui-remove` removes a manual from it, and `ui-reset` restores the template's setting. To keep new sessions from taking a manual for a while, disable it with `disable <name>`, and restore it with `enable <name>`.

## Publishing and updating

After changing a manual, raise `version` in `dapp_meta/app.json`, run `build` and `pack` again, and install again. The Agent recognizes packages by AppId:

- A higher version is an upgrade; manuals that are not in the new version are removed;
- The same version with exactly the same content can be reinstalled;
- The same version with different content, or a lower version, is refused. So always change the version number when you change the content.

When a manual's name is the same as one from another origin (one that came with the template, a local one, or one from another package), installation is refused by default; add `--replace` to replace it. Uninstall a whole package with `buckyos skill uninstall <app_id> --agent <agent_id>`, and the template manuals it replaced are restored; remove a single manual with `remove <name>`.

Sign the package before distributing it to others:

```bash
buckyos pikg sign ./dapp_dist/media-check-0.1.0.pikg
```

It signs the AppDoc with the private key of the current identity and writes `APPDOC.jwt` (keeping `APPDOC.json` as well). The current identity is the one selected with `--identity`; when none is selected, the only identity that can be found is used. When run on a BuckyOS node, the command line defaults to the local device identity, so to sign on a node, select your own identity with `--identity`, or use `--key` below. A private key that exists only in the BuckyOS App wallet cannot sign here.

You can also give the key directly with `--key <Ed25519 private key PEM file> --did <DID>`, and use `--out` to write to another file instead of overwriting the original package. Signing does not change the object ID of the AppDoc, only the digest of the whole package; the result contains both the old and the new digest. For a signed package, `info` shows `app_doc_form: both`, `signature_validation: verified` and `signature.signer_did`. `info` only verifies that the signature matches the public key in the package; who the signer is, and whether they are trusted, is decided by the Zone that installs it.

For manuals packaged inside an Agent, sign with `buckyos pikg sign <pikg> --as-agent`: the Zone signs with this Agent's own private key, and the key never leaves the Zone. Such a package counts as self-signed within this Zone, its risk level is low, and the Agent can install it onto itself without the owner's password.

For now, distribution means handing the `.pikg` file to the other party, or putting it at an HTTPS address. `buckyos skill install` does not accept a DID from the app directory as a source (it reports `SKILL_SOURCE_UNSUPPORTED`), and the ordinary `buckyos app install` does not install this kind of package either (it reports `SKILLS_NOT_AN_APP`).

## Another way: let the Agent draft it

If you already have instructions in another format (such as a `SKILL.md` from another Agent product, or a tool's user manual), you can hand them to the Agent to rewrite as a draft, which the owner reviews before installing:

```bash
buckyos skill import ./notes.md --agent <agent_id> --name notes-to-slides
buckyos skill drafts --agent <agent_id>
buckyos skill draft-show notes-to-slides --agent <agent_id>
buckyos skill install --draft notes-to-slides --agent <agent_id>
```

`import` also accepts a URL or standard input (`-`). `--scope work|ui|plan` says which kind you want, and `--runtime` sets the execution environment on which the commands mentioned in the text are verified. The Agent opens a work session that splits the text into the right kinds, writes them in the fixed format, verifies the commands used, and writes a risk statement for the owner in `draft.json`. The draft is placed in `skills_drafts/<slug>/` in the AgentRoot and has no effect until it is installed; if you do not want it, delete it with `draft-discard`. Asking the Agent in a conversation to "make this into a skill" has the same effect.

## Implementation

- `src/frame/lib_opendan/src/skills.rs`: package layout checks (`place`), lint rules, install plans and risk notes, which extension tool package each command comes from (`command_sources`), applying the version rules, updating directory packages, installation and deletion, drafts
- `src/frame/lib_opendan/src/protocol/behavior.rs`: front matter parsing and validation of fixed values
- `src/frame/lib_opendan/src/ids.rs`: the character rules for manual names (`validate_session_id`)
- `src/frame/lib_opendan/src/baseline.rs`: the standard command list `STANDARD_TOOLS`
- `src/frame/opendan/src/skill_packages.rs`: reading skill packages from the Zone, install permissions
- `src/frame/opendan/src/service.rs`, `home.rs`: the `skills.*` interface of the Agent service and permission checks; `home.rs` reads the Zone's extension tool packages and marks where commands come from for the install plan and `skills.status`
- `src/kernel/buckyos-api/src/pikg_trust.rs`: PIKG security levels, risk levels and version rules (`decide_version`)
- `src/kernel/buckyos-api/src/app_doc.rs`: the `agent_skills` package type
- `src/frame/control_panel/src/agent_signing.rs`: `--as-agent` signing
- `src/frame/desktop/src/sysdlg/app_installer/KindFlows.tsx`: the flow for skill packages in the system install dialog
- `src/frame/opendan/web/src/pages/Skills.tsx`: the Agent's Skills page
- `src/apps/jarvis_agent/agent/cmd_skills/skill_authoring/`: the format guide the Agent follows when writing manuals and drafts
- `src/apps/jarvis_agent/agent/behaviors/skill_import.toml`: the behavior that rewrites text into a draft
- `test/skills_pikg_sample/`: skill package sample
- `cli/modules/skill.ts` in the `buckyos-websdk` repository: the `buckyos skill` command
- `cli/modules/skill_lint.ts` in the `buckyos-websdk` repository: the skill checks in `pikg doctor`, `build` and `pack`
- `cli/modules/pikg.ts`, `pikg_archive.ts`, `pikg_protocol.ts` in the `buckyos-websdk` repository: `init`, `doctor`, `build`, `pack`, `info` and `sign` of `buckyos pikg`
- `cli/runtime/host.ts` in the `buckyos-websdk` repository: the read and write path scopes of the command line (`--allow-read`)
- `cli/core/identity.ts` in the `buckyos-websdk` repository: which identity is used when none is selected

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [OpenDAN Agent development guide](../design/sdk/OpenDAN_Agent_Dev_Guide.md) (§2.4 skills)
- [PIKG package types](../design/pikg/types.md)
