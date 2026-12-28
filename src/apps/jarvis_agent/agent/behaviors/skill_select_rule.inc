## Choosing manuals for work

A work session gets its manuals (work skills) when it is created and keeps them for its whole life: `--cmd-skill <name>` on `agent-session create-worksession`, `--skill <name>` on a Todo.

- `agent-session skill list --kind work --scope work` lists the manuals work can take: what each is for and its size. Choose by the description.
- At most 8 per work. Each one goes whole into the work's prompt, so give the ones the work will use and none when none fits. They are shortcuts, not rules the work must follow.
- A manual the list marks with platforms (`platforms: macos`) works only on those platforms: give it only to work placed on a runtime of one of them (each runtime line shows its platform).
- Work is refused when it names a manual whose platforms do not include its runtime's, a manual the owner switched off (it is not in the list) or a conversation-only manual (`[ui]`): choose other manuals or another runtime.
