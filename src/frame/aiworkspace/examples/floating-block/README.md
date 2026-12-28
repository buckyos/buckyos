# Floating Block sample

Build `controls/trip-days` with `ext.build` in a new workspace. Call `floatingPage('flow', built.def_entity_id)` from `template.ts` and submit the returned operations in a single protocol 1.3 commit. For the free canvas variant, use a separate workspace and pass `'free'`. The two samples intentionally use the same entity IDs.

In view mode select a date, open Plan and type a note. The flow page has a map and a table of 36 stops. On the free canvas the original position of the bar is far from the other Block. Fit all should still show the other Block at a useful size. Unpin the bar to recover its original position and rotation. Dates and Plan are local to this example and never filter another Block.

The Desktop test `tests/aiworkspace/floating-block.spec.ts` builds the control from these files. It also assembles a pair of bound hello-card instances inside hello-board, saves workspace and canvas templates using `ext.install`, creates a workspace and appends two independent copies. Run the test from `src/frame/desktop` with the AI Workspace Playwright configuration.

```sh
pnpm exec playwright test --config=playwright.aiworkspace.config.ts floating-block.spec.ts
```
