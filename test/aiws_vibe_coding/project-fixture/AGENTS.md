# Workbench project

The approved product entry is `.aiws/prepare`. Its versioned `.aiws/project.json` names the
application and SDK repositories and their target branches. AIWS provides the task and verified Git
sources. Keep GitHub credentials on the GitHub executor.

The layout has sibling directories `app` and `sdk`. Analysis starts in their parent directory. A
single-repository task starts in its writable repository. Joint development starts in the parent.
Only modify repositories marked `write` in the approved task. Leave commits and pushes to AIWS.

Run `sh .aiws/verify.sh` from each changed repository. The application integration test runs
`sh .aiws/integration.sh` from `app` and reads `../sdk`. Both `API_VERSION` files must agree for
integration to pass. Keep the first output line unchanged. Check the sample logs before changing
the export format.
