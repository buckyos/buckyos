# Front-end macro samples

A front-end macro runs in the page of the person who presses a button. It reads the Blocks the button binds, asks, and starts one published background macro. The API is described in [Front-end macros](../../../../../sdk/zh_CN/app-aiws-ui-macros.md) (Chinese).

| File | What it shows |
| --- | --- |
| `ask.js` | The smallest one: one question, one notice. It binds nothing |
| `run-selected.js` | Reads the selected row of a table, asks for a note, starts the background macro bound as `run` with `todo` and `hint` |
| `ask-card/` | An HTML control that takes the place of the standard form of `run-selected.js` |

In data mode choose ＋ beside Macros, pick a button-interaction purpose and replace the source with one of the files. Put a button on a page and choose the macro. The button's properties list the names to bind. `run-selected.js` needs a published background macro that takes a `record` parameter `todo` and an optional `text` parameter `hint`.

Build the control into the workspace, place it anywhere on the page and choose it as the window `ask` in the button's properties:

```sh
buckyos aiws build src/frame/aiworkspace/examples/ui-macros/ask-card --workspace "$WS"
```

`tests/aiworkspace/ui-macros.spec.ts` of the Desktop runs these files as they are.
