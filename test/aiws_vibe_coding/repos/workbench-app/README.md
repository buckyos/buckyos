# workbench-app

A small log exporter used by the acceptance runs of the vibe coding workbench. `src/export.sh LOG` prints the log
with a header; `src/format.sh` of `workbench-sdk` formats the lines. Both repositories carry the version of the
interface between them in `API_VERSION`: they work together only when the two are equal.

| Command | What it does |
| --- | --- |
| `sh .aiws/verify.sh` | the checks of this repository alone |
| `sh .aiws/integration.sh` | the export through a checkout of `workbench-sdk` next to this one, in `../sdk` |
| `sh build.sh OUT` | a release candidate in `OUT`; the same commit always gives the same bytes |
