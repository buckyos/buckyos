---
name: garden_build
description: Build, change or upgrade one of the owner's secret gardens — a reading website of their own, made of reading sources they choose, published as a static-web App of their Zone that reads the sources granted to it through HomeStation — from the default template: new websites connected as sources first, the copy edited and previewed at phone width, packaged, installed, granted its sources; then its address, version and who may open it reported. For work the owner started to build a garden ("Please build a secret garden.") or to change one.
requires: a work session on the Agent's private runtime in the reading workspace, started by the owner's conversation; read_write Agent permission (a read-only Agent cannot write the owner's Spider library); buckyos with pikg; an owner who is a Zone administrator (the Agent then installs the package for them), otherwise an administrator to install it; the ext-core extension package (agent-browser, chromium) to look at the pages
commands: site, agent-browser, npm, npx
scope: work
baseline: extended
---
#### What you build

A garden is an App of the owner's: `garden-<name>` (`<name>`: `[a-z0-9-]`, 1–32 characters), `static-web`, its AppDoc owner the owner themselves, its AppDoc `categories` `["web", "garden"]`, at an address of its own. The category is what makes it a garden: `site garden grant` and the gardens in Agent Browser go by it, not by the name; the template's `dapp_meta/app.json` has it, keep it. Its pages read nothing but HomeStation's read API on their own host (`/home/<user>/garden/<AppInstanceId>/…`): the sources the library grants it (`site garden ls`), so new articles show without a new version. Its source is `gardens/<name>/` in the reading workspace, a copy of the default template; what runs is the package installed from it; who may open it is the App's to say, and the owner's to set. Only a work the owner started builds, publishes or changes a garden; a goal never does.

The template is `/opt/buckyos/bin/opendan/buckyos-agent/garden-template/` (on a node: `$BUCKYOS_ROOT/libexec/buckyos-agent/garden-template/`); its `README.md` is the reference for its files and conventions. Developing, packaging and installing an App are the manuals `buckyos_app_dev` and `buckyos_dev_release`: this one adds only what a garden fixes. Paths here are relative to the workspace root (`cd "$OPENDAN_WORKSPACE_DIR" && …`).

#### A new garden, step by step

The request gives `Name`, `Title`, `Sources` (ids of sources the library has), one `New: <url>` line per website to add, and the owner's `Note`.

1. `site status` and `site garden ls`. Each `New` address: `site match <url>` (one a source has already joins `Sources`); the others are added first by the manual `reading_sources`, hand-over included. One that cannot be added leaves the garden without it, and the report says why.
2. Copy the template and fill in its placeholders. `<owner>` is the user name in `site config get owner_did` (`did:bns:<owner>`); a title with `/`, `&`, `\` or `"` goes into `dapp_meta/app.json` and `web/garden.json` by hand instead:

```sh
cp -R /opt/buckyos/bin/opendan/buckyos-agent/garden-template gardens/<name>
cd gardens/<name> && grep -rl '{{' dapp_meta web/garden.json | xargs sed -i 's/{{name}}/<name>/g; s/{{owner}}/<owner>/g; s/{{version}}/0.1.0/g; s/{{title}}/<title>/g'
```

3. Edit `web/garden.json`: `language` (the owner's, for the interface), `columns` (the sources grouped and ordered as the note asks, titles in the owner's language), `params`. Change code only for what the note asks and the parameters cannot do: read `$OPENDAN_AGENT_ROOT/cmd_skills/garden_build/references/template.md` first. Write what the owner asked and what you made of it into `gardens/<name>/NOTES.md`.
4. Look at every kind of page at phone width, with the data it will read: the template reference ("Look at a page"). The template's tests are for a change of code (in `web/` other than `garden.json`, or in `test/`): then run them as that reference says ("Code"). A copy with only its placeholders, `garden.json` and `NOTES.md` changed goes on to step 5 without them: the template's tests ran where the template was made.
5. Package it, sign it with your own Agent key, and install it as `buckyos_dev_release` says (a first install of a local package):

```sh
cd gardens/<name> && buckyos pikg build ./dapp_meta && buckyos pikg pack ./dapp_dist
buckyos pikg sign dapp_dist/garden-<name>-<version>.pikg --as-agent
# install dapp_dist/garden-<name>-<version>.pikg as buckyos_dev_release says, then:
buckyos app status did:bns:garden-<name>.<owner>
```

   `app status` gives the installed version, the instance (`garden-<name>.<owner>.bns.did@<owner>`, the `app` of `garden.json`) and its address. Signed by you (an Agent of this Zone), a garden is self-signed static web, low risk: as a read-write Agent of an administrator you install it for the owner (the record names them and you). Unsigned, it would count as coming from outside and need the owner's password: sign every version you build. When the control-panel refuses (`[install:admin_required]`: the owner is not an administrator; `[install:password_required]`; or this Agent is read-only), hand the owner the package and the commands, as that manual says, and grant (step 6) once `app status` shows it installed.
6. Grant it its sources: `site garden grant garden-<name> --sources <id,id> --title "<title>"`. `--login` only when the owner said that people they let in may also read the sources that need the owner's sign-in. `site garden ls` shows it.
7. Open its address in the Agent's browser (`agent-browser open <url>`, `agent-browser snapshot`): the garden's title and its columns, or the Zone's sign-in page when this browser is not signed in as the owner. When this runtime cannot reach the address at all (a development Zone's name resolves to `127.0.0.1` inside the container), `buckyos app status` saying it runs is the result: report the address as not opened from here, do not count it as a failure, and do not try other addresses.
8. Tell the owner, in their language. Agent Browser's home lists the notification; the link of a built garden opens it:

```sh
agent-session notify send --title "<title> is ready" --message "<what it reads; only they can open it until they invite people or make it public in its App settings>" --key "garden:<name>:built" --url "/?agent_browser=$OPENDAN_AGENT_DID&garden=garden-<name>"
agent-session notify send --title "<title> could not be built" --message "<why, one sentence>" --key "garden:<name>:failed" --url "/?agent_browser=$OPENDAN_AGENT_DID"
```

   The first once `site garden ls` shows it granted; the second when the work ends without the garden installed (when only the owner can install it, the message says that the package and the commands are in the conversation). A new version of a garden there is gets none.

#### Change, upgrade, remove

- What it reads is not a version: `site garden ls`, then `site garden grant <app> --sources <the whole new list>` (`--login` again when it had it); `site garden revoke <app>` reads nothing.
- Its title, columns, parameters or code: a new version. Change `gardens/<name>/`, look again (and run the tests after a change of code, step 4), raise `version` in `dapp_meta/app.json` and `pikg_file` in `dapp_meta/pikg.json` with it, build, pack, and install it as a local new version (`buckyos_dev_release`); `buckyos app status` shows the new version. Nothing is lost: the App holds no data.
- No copy in this workspace (another Agent built it): say so, and rebuild it from the template with its name, its title and columns of the sources it reads (`site garden ls`), at a version above the installed one (`buckyos app status`).
- `site garden grant` says the App "does not declare itself a garden": it was built before gardens declared their category. Add `"garden"` to `categories` in its `dapp_meta/app.json` and install it as a new version, then grant again.
- A goal's suggestion about a garden is the owner's to take up: change it only when this work's task asks for it.
- Removing a garden: the owner uninstalls the App (App Service, which also revokes its grant, or `buckyos app uninstall`; `buckyos_dev_release`); after a command-line uninstall run `site garden revoke <app>`: the grant outlives the App, and a later App with the same name would read without being granted. `site garden ls` marks a grant whose App is not an installed garden.

#### Who may open it

A new garden is the owner's alone: the template's `dapp_meta/app.json` declares its `www` with `allow_guest: false`; keep it, or the install makes the garden public. Inviting people or making it public is the owner's, in the App's settings: in Agent Browser, the garden's "App settings"; or in App Service, the App's "Who can use it" ("Only me", "Specific people or groups", "Everyone, including visitors"). Visitors read only the sources that need no sign-in, unless the grant has `--login`. Never change it yourself: tell the owner where it is.

#### Report

`result`: `app` (the AppInstanceId), `version`, `url`, `sources`. The text: where it is, which version, what it reads, that only they can open it until they invite people or make it public and where they do that, what failed and why.
