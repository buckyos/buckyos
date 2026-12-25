---
name: buckyos_dev_release
description: Shared BuckyOS develop-and-release loop — where to work, system build vs App build, PIKG build/pack/info, test install (first install, local new version, catalog upgrade) with versions/digests/task evidence, what App publish really does, and how system/SDK/image releases are made.
requires: buckyos command (agent container: /opt/buckyos/bin/agent-tools/buckyos with the host Tool mounted; host: $BUCKYOS_ROOT/bin/buckyos); installs need a Zone administrator (their command line or the installer dialog) or a read-write Agent of one, which installs for its owner what is not high risk; system builds, Docker images and releases need the host repo and the owner
commands: git, uv, node, npm, npx, deno, python3
---
## Build a package

Check the running CLI and identity with `buckyos --version --verbose` and `buckyos auth whoami`. Discover actual syntax and access with `buckyos command describe <module> <verb>`. Work under the session/project directory. Build App output with its own toolchain before packaging. Keep `dapp_meta/` and copy any PIKG you deliver out of regenerated `dapp_dist/`.

```sh
buckyos --non-interactive pikg init . --name <app> --owner did:bns:<owner> --kind static-web --source ./web/dist
buckyos pikg build ./dapp_meta && buckyos pikg pack ./dapp_dist
buckyos pikg info ./dapp_dist/<app>-<ver>.pikg
```

Use a one-label owner DID. Set the init kind/source for your package; templates have a separate layout (`opendan_agent_dev`). Record the version, `pikg_digest`, `app_doc_object_id` and subpackage IDs from package metadata. A valid object graph alone proves neither signature nor publication. A package others will install can be signed with `buckyos pikg sign <file.pikg>` (the selected identity's key writes `APPDOC.jwt`; the AppDoc object ID stays, `pikg_digest` changes); the installer then shows the verified signer and its security level. A signature is `trusted` in a Zone only when that Zone's publisher trust table lists your DID with the signing key and trust above 0 for the domain `pikg` (or `*`): its administrator adds you in Settings → Network & Security → Configuration subscription (`config_feed.publishers.set`); otherwise it is self-, friend- or stranger-signed there. As an Agent, sign what you built before you install it: `buckyos pikg sign <file.pikg> --as-agent` — the Zone signs with your own Agent key (it never leaves the Zone; `signer_source: agent`, `signature.signer_did` your DID), and in this Zone a package signed by one of its Agents is self-signed, like its users'. Sign only what you built: your signature vouches for the package.

## Pick the install path

Installing, upgrading, rolling back, reconfiguring, removing and publishing a package is a Zone administrator's, from their own command line or the system installer dialog (opening the `.pikg` in Files or from a message) — or a read-write Agent's of an administrator, acting for its owner without a password, when the package's `risk_level` is not `high` (the preflight's `actor` says `{kind: "agent", needs_password}`; the record names the owner in `approved_by` and you in `acting_agent`). When an Agent installs it, a package nobody in this Zone signed (`unsigned`, or a `stranger`'s signature) counts as coming from outside, whatever `--source` says (`counted_as_outside: true`): its code needs the owner's password (a static web App or a skill package is then high risk, a node-code App always was), while one without code (an `aiws` package without HTML controls) stays low. Sign what you built first (`buckyos pikg sign <file.pikg> --as-agent`): self-signed web and skill packages are low risk, self-signed node code is medium, and you install them yourself. A high-risk package, and `app uninstall --data delete`, fail with `PASSWORD_REQUIRED` (`[install:password_required]`, exit 4) and change nothing: do not retry; attach the PIKG to your report (`report.artifacts`) and give the owner the commands below to run on their own command line (signed in with their private key, or with their password, asked again at the submit). A read-only Agent cannot install (`[install:session_not_allowed]`); its owner or another of the owner's Agents does it. The install policy follows the package's security level (only a trusted signature installs as `NORMAL`; self-signed, friend-signed, stranger-signed and unsigned packages install as local development); the preflight prints `security_level`, `risk_level`, `risk_items`, `high_risk_params` (`start_param`/`container_param`, used verbatim) and `blockers`.

1. **First install, local package.** As an Agent, sign it first; then save and use the same plan:

```sh
buckyos pikg sign <file.pikg> --as-agent
buckyos --non-interactive app fetch <file.pikg> --plan plan.json
buckyos --non-interactive --yes --timeout 10m app install <file.pikg> --plan plan.json
```

2. **Existing App, local new version.** Increase `app.json.version`, update `pikg_file`, build/pack. Preview with `buckyos app install <new.pikg> --dry-run` (expect `plan_use UPGRADE`), then install without the old plan, using `--yes --timeout 10m`; add `--grant-new-permissions` when the preflight lists `new_permissions`. The same version with the same content is satisfied; the same version with new content is refused (`VERSION_REJECTED`): raise the version. Only a Zone administrator signed in with their private key overwrites it, with `--policy local-developer` (recorded as `dev_overwrite`); an Agent or a password session gets `POLICY_NOT_ALLOWED`. A lower version is refused; `buckyos app rollback <app>` goes back to the version the last upgrade replaced (data stays), `buckyos app reconfigure <app> --input '{"install_params":…}'` changes the installed version's parameters.
3. **Catalog upgrade.** `buckyos app upgrade [<app_did>] [--dry-run]` resolves the DID through BNS. Local-only packages lack a catalog record.
4. Record task ID, wait for Succeeded (ordinary installs finish on publication, managed SQLite plans also require activation), then `buckyos app status <full_app_did_or_instance>` and read `status.deployment.state` (`running`, `deployed`, `config_published`, `deploy_failed`, `start_failed`, `stopped`, `unknown`). For a script upgrade check `serving_version` and `rdb_upgrade` for outstanding reads. Test resumption before retiring a source. Compare installed `app_version`, `desired_deployment.pikg_digest`, actual served version and data created before upgrade. A timeout may leave a running task; query it before retry. An `aiws` install returns the library result immediately without a task.

For PIKG reproducibility, identity, install errors, library packages, removal and Zone Repo publish, read `$OPENDAN_AGENT_ROOT/cmd_skills/buckyos_dev_release/references/packages.md`. `buckyos app publish <file.pikg>` puts your package on this Zone's shelf (its Repo); `app published` lists, `app unpublish` takes it down. Hand over the locally built PIKG when requested.

## System, SDK and images

- For host build/apply, worker images, standalone Agent Daemon, Desktop pkg, source/license catalog or credentials migration, read `$OPENDAN_AGENT_ROOT/cmd_skills/buckyos_dev_release/references/host-build.md`. Owner authorization is needed to restart the Zone.
- For system release workflows, image tags, R2, SDK/npm, installer artifacts, licensing and Desktop Node Updater checks, read `$OPENDAN_AGENT_ROOT/cmd_skills/buckyos_dev_release/references/releases.md`. Maintainers run release steps using their own push/CI rights.

Use `buckyos_app_dev` to write/debug Apps, `opendan_agent_dev` for Agent templates/skills, and `buckyos_admin` to inspect the running Zone.
