<!-- source: doc/zh_CN/agent-session.md blob: 44a6fc6d70ac2ddb1d6ebec42e2f77cd8d3557e1 -->
# Agent Session: processes in the AI OS

In a traditional operating system, a program is a file on disk and a process is one run of it. A process has its own number, address space, state, input and output, and parent-child relations; it can be scheduled, receive signals, be suspended and be resumed. In the AI OS of BuckyOS, the corresponding thing is called an Agent Session (below simply a session): the execution unit in which an Agent handles one thing. This article follows the idea that "a session is like a process" and explains, point by point, what a session has, who schedules it, how it receives input and control, how it spawns sub sessions, and how it recovers after a crash. It is written for contributors who want to understand how Agents run, and for developers who write skills, templates or external control programs for Agents. After reading it, you should be able to read a session directory, know when stop, pause and resume take effect, and know how a long-term goal is woken again and again.

Sessions are implemented in `libopendan` (`src/frame/lib_opendan/`). The service that loads and hosts sessions is OpenDAN's Agent Loader (`src/frame/opendan/`). How an Agent is loaded, how behaviors switch and where commands run are covered in [xllm: Agent Runtime](xllm-agent-runtime.md). What happens inside one loop of inference and tools is covered in [xllm: LLM context](xllm-llm-context.md). This article covers only the session layer.

## Why think of a session as a process

An Agent is not a process. An Agent is a principal with its own DID (see [AI OS overview](aios-overview.md)), and the same Agent does many things at once: chatting with the user, carrying out several tasks, keeping an eye on a few goals over a long time. Each of these needs its own continuous context, its own progress and its own outcome, and they must not get mixed up. This is exactly the problem that operating systems solve with processes: the same program can have several running instances, each scheduled, waiting and terminated independently.

The main difference between a session and a process is that a session does not hold an operating system process for long. Its whole state is in the session directory on disk. The Agent Loader loads the session only when it needs to drive it, and unloads it when it is idle. A session is therefore more like a "persistent process": after the machine restarts or the session moves to another host, it continues from the last committed position, as long as its directory is still there.

The table below is the map of the article:

| Process concept | Counterpart in a session | Main implementation |
| --- | --- | --- |
| Program | The Agent template, the session classes in `agent.toml`, behaviors and skills; frozen into the session's configuration when the session is created | `protocol/config.rs` |
| Process type | UI session, work session, Goal session | `SessionKind` |
| PID | The sid, for example `work-20261203-1` | `state/registry.rs` |
| Address space | The session directory: configuration, state, worklog, run snapshots | `session/mod.rs`, `protocol/mod.rs` |
| Process state | `RunState` plus a pause flag | `protocol/state.rs` |
| Scheduler | The Supervisor in the Agent Loader and the `drive` loop | `host/mod.rs`, `runner/drive.rs` |
| Call stack | `process_stack`: suspended behavior contexts | `runner/` |
| Standard input, standard output | The input bus, `outbox` | `protocol/input.rs`, `runner/outbound.rs` |
| Signals | `control` records on the input bus | `runner/inputs.rs` |
| fork and wait | Sub sessions and `wait_children` | `api.rs`, `runner/children.rs` |
| Daemons and scheduled jobs | Goals and the GoalHost that wakes them | `goal.rs`, `host/goals.rs` |
| Exit code | `Outcome`, the final report and the acceptance status | `protocol/state.rs` |
| File lock | The drive lease | `lock.rs` |

Paths below without a prefix are relative to `src/frame/lib_opendan/src/`.

One point is easy to confuse: `process_stack`, `ProcessFrame` and `max_process_depth` in the code refer to the behavior contexts inside one session, the equivalent of a process's call stack. They are not the "process" meant in this article. On the other hand, each command a session runs in its execution environment (a program started by the `shell` tool) is a real operating system process.

## Three kinds of sessions

An operating system has interactive shells, batch jobs that end once they have run, and resident daemons. Sessions are likewise divided into three kinds by their role, defined by `SessionKind` in `protocol/config.rs`:

| Kind | sid prefix | Role | How it ends |
| --- | --- | --- | --- |
| UI session | `ui` | Responds to the user over a long time; one conversation with the user corresponds to one UI session | Never stops, only gets archived: after archiving, the next message in the same conversation starts a new generation |
| Work session | `work` | Carries out a task that is already clear; succeeds within its boundaries, and must also be able to fail clearly | Succeeds or fails, and leaves a final report |
| Goal session | `goal` | Works around a long-term goal; each time it is woken, it observes, judges and acts | When the goal is achieved or archived; the end of one wake-up is not the end of the goal |

The classification is based on role, not on "whether there is user input" or on running time. A UI session hands the work that needs doing to work sessions and keeps only the user's decisions and the results, so the main conversation is not flooded with long tool output. A Goal session can do nothing when there is no concrete work. When something needs doing, it can act directly or create a work session.

Within one kind there can be different session classes, configured under `[session.<class>]` in the Agent's `agent.toml`; the default is `work`. For example, the long-term plan that carries a TodoList and spawns a work session per item is the class `plan_simple` (`work_card.rs`), and the class of Goal sessions is `goal`. A class provides default policies for the lifecycle, input, budget and so on. How the session actually reasons is decided by a behavior (the configuration that decides how a session reasons at a given stage).

## Identity: the sid and ownership

Each session has a sid in the format `<kind prefix>-<YYYYMMDD>-<sequence>`, for example `work-20261203-1`. The sequence number is this Agent's counter for the day, allocated under the lock `.locks/session-ids.lock` (`reserve_session_id` in `state/registry.rs`).

When a session is created, a key is computed first. For all three kinds the key contains the Agent's DID. A UI session adds the conversation's routing key; a work session adds its creator and the idempotency key given by the caller; a Goal session adds the Goal's ID and epoch (`ids.rs`). The mapping from keys to sids is kept under `state/sessions/.ids/`, so creating a session again with the same key gives the same session. This way, situations such as "a tool call was replayed once" or "a message was delivered twice" do not produce an extra session. A work session whose caller gave no idempotency key uses a random key, so every creation gives a new session.

A session's configuration records who it belongs to: `agent_did` (which Agent it belongs to), `created_by` (who created it, and through which route), `owner`, and `driver`, the only principal allowed to drive it (the appid of the driving process). A process that is not the driver and tries to drive the session gets `NotDriver`.

## Address space: the session directory

A process's address space holds code, data and stack. A session's "address space" is a directory, by default `sessions/<sid>/` in the Agent's root directory (the AgentRoot, located at `data/home/<owner>/agents/<agent_id>/` once deployed):

```text
sessions/<sid>/
  readme.md, report.md            Description and final report, for people
  .runtime/bin/                   Session-specific commands (such as agent-session)
  .opendan_agent_session/
    session_config.json           Configuration frozen at creation: kind, policies, prompts, behaviors, subscriptions, channels
    state.json                    Current state, the commit point
    worklog.jsonl                 Append-only worklog
    summary.json                  Summary after history compression
    static.json                   Statistics: tokens, inference count, turns, runs
    usage.jsonl                   Usage of each inference
    lease.json                    Drive lease
    binding.json                  Execution environment binding, written on the first drive
    runs/<run_id>/                Record and snapshots of each LLM context run
```

A few design points:

- The configuration is frozen at creation. If the Agent's template, prompts, behaviors or manuals are changed later, work sessions and Goal sessions that are already running are not affected, and what they do stays predictable; to use the new configuration, open a new session. UI sessions are an exception. After the Agent's prompts change, a UI session is frozen once more, with the current identity text, behaviors and manuals, the next time its history is compressed, or when it continues after being idle for more than an hour (`prompt_cache_idle`; by then the model service's prefix cache has most likely expired). OpenDAN's session panel lists the differences between the current configuration and the frozen one (`prompt.changed` in the kRPC `ui.conversation`). Runtime parameters such as subscriptions and group chat routing can be changed by control commands while the session runs.
- `state.json` is the only commit point. Every state change replaces this file atomically as a whole, increments `rev`, and records how far the worklog has been committed. The tail of the worklog beyond the committed position is cut off at the next load. So there is no intermediate state between "committed" and "not committed".
- The worklog `worklog.jsonl` records everything that happens in the session: turn start and end, input batches, user messages, model replies, every step of a behavior, tool results, control commands, report delivery and so on (`WorklogBody`). It is both the audit record and the source from which the conversation history is rebuilt.
- The directory does not depend on its location. A session directory does not have to be under the AgentRoot; the Agent's registry (`state/sessions/<sid>.json` in the AgentRoot) records where it is. The state in the registry is only a cache; the truth is the session's own `state.json`.

Unlike a process, a session directory is not an isolation boundary. The sessions of one Agent share the Agent's file system, memory and external identity. Sessions do not exchange information through each other's directories, but through results flowing back and through input (see "Parents and children" below).

## State and scheduling

### State

`protocol/state.rs` defines the state of a session:

- `RunState`: `created`, `ready`, `running`, `waiting`, `finished`.
- The `Outcome` at the end: `succeeded`, `failed`, `stopped`.
- Pausing is a flag in another dimension, `paused`, with a pause source `PauseSource`: `user` (someone asked for it), `parent` (the parent session was paused), `interrupted` (the session was working when the host restarted), `goal` (its Goal went to sleep), `budget` (the Goal's period budget or the Agent's total background budget ran out), `queue` (the same conversation does one thing at a time, and the task ahead has not finished).

Pause sources are recorded separately because the conditions for resuming differ. When the parent session resumes, the session resumes with it. When the Goal wakes up, the session resumes with it. When the budget period resets, it resumes automatically. A queued session resumes automatically after the task ahead of it succeeds. An interruption caused by a restart is resumed only after a person confirms.

### Scheduling

The scheduler is the Supervisor in the Agent Loader (`host/mod.rs`). It periodically scans the registry, finds the unfinished sessions that it drives, and gives each one a service loop: it calls `runner::drive` to drive the session until it is idle, waits for the session's wake-up event (emitted when new input arrives), and drives it again. When new input arrives, `ensure_task` starts a service loop for the session immediately. A session that has been idle longer than the configured time is unloaded, and only its state on disk remains. Top-level sessions and sub sessions each have their own service loop.

`drive` (`runner/drive.rs`) is the only entry point for driving a session. It first takes the drive lease, then loops: take a batch of input, hand it to the current LLM context run to advance, interpret the run's outcome, decide whether the turn ends. It stops when the stop condition the caller asked for is met (idle, finished, turn closed and so on).

### A session drives one thing at a time

At any moment, a session has only one run being driven (`live_run` in `state.json`). When a behavior switches or calls a sub-context, the current run is suspended and pushed onto `process_stack`, with the role `parked` (switched to another context, may be switched back later) or `caller` (waiting for the sub-context to return a result). When the sub-context ends, the caller is popped and continues. Like a process's call stack, this is serial. For details, see [xllm: Agent Runtime](xllm-agent-runtime.md).

Driving serially is a deliberate trade-off. Parallel work goes to sub sessions, each with its own loop. Inside one session, input stays ordered and the state is changed by only one inference at a time, so that recovery can replay deterministically.

### The right to drive: the lease

Driving a session requires holding its lease: an exclusive file lock on `lease.json` (`lock.rs`). The lock is held for the whole drive and is released by the operating system when the holder exits or crashes. There is no timeout and no renewal, and nothing depends on clocks. Each time the lease is taken, its epoch increases by one, and before writing, the holder can check that it still holds the lease (`fenced`). Runs, memory maintenance, artifacts and others use the same kind of lock.

## Turns: from one input to one result

A process handles a request; a session handles a turn: from one batch of input, through a number of inferences, tool calls and context switches, until a result is delivered or there is a clear outcome.

- When no turn is open, a committed input batch opens a new turn (`runner/receipts.rs`). Input that arrives while a turn is open is merged into the current turn.
- Only the session can close a turn. The outcome is one of `TurnStatus`: `completed` (a result was delivered), `failed` (an unrecoverable error), `budget_exhausted` (the budget ran out), `stopped` (stopped by stop).
- Interruptions, retryable errors, a context that no longer fits, and waiting for long tasks or sub sessions started by this run do not end the turn. After recovery, the same turn continues.
- Each turn is also a task in the task manager (`runner/turn_task.rs`), so Task Center shows what the Agent is doing. When this task is cancelled in Task Center, a UI session or a Goal session ends only this one turn, while a work session stops the whole work (`CancelBridge` in `src/frame/opendan/src/tasks.rs`).

When a session ends is decided by the end conditions in its configuration (`EndConditionType`): the model explicitly reports completion, the output satisfies a schema, or the number of completed turns reaches a limit.

## Input and output

### The input bus

Each session has an input bus, the equivalent of its standard input, but typed. Records on the bus (schema `opendan.session_input/3`, `protocol/input.rs`) are of three types:

| Type | Content |
| --- | --- |
| `msg` | A message: words sent by the user or by another principal |
| `event` | An event, with its source: an object, a session, a task, a timer or the system |
| `control` | A control command (see the next section) |

In the Zone, the bus is implemented with kmsg, the kernel's reliable message queue, with one queue per session (`channel/kmsg.rs`). A sender checks the capacity before appending. At most 64 records can be pending (`MAX_PENDING_INPUTS`); when the queue is full, the sender gets `InputFull`. The outside world comes in through bridges: `msg` (MessageHub messages), `task` (task completion), `timer` (timers) and `kevent` (kernel events) under `bridge/` only deliver. They do not decide how events are handled.

A session can subscribe to events, in two modes (`SubscriptionMode`):

- Active subscription (`active`): the event becomes input, wakes the session and brings a new chance to run.
- Semi-subscription (`semi`): the event is merged into the list of things to observe in the state, and appears as background before the next batch of controlled input. It does not wake the session on its own and causes no extra inference. It suits cases where an inference should "glance at changes in the environment along the way", such as the user's time zone, the state of the browser, or a task being followed.

Each consumed batch of input has a receipt. `(run_id, input_seq)` identifies the batch. The receipt is saved with the run snapshot and records which turn the batch opened and which inputs it contained. The consumption progress of each source is kept separately in the state, and a deduplication cache prevents the same input from being consumed twice.

One key constraint: nothing waits inside the inference loop. If a tool has not finished within its wait budget, it returns a task ID. The session follows up these tasks and sub sessions outside the loop, and the results come back to the same run as `event` input. Asking the user a question works the same way: the question is a task, and the user's answer is its result.

### Output

The session's replies are written to the `outbox` in its state, in the same commit that closes the turn (`runner/outbound.rs`). Only after the commit are they handed to the sender. Until a record is sent successfully, it carries a fixed key; after a host restart it is sent again with the same key, and the recipient deduplicates by that key. A reply's destination (`ReplyRoute`) can be a message (sent back to the conversation) or the parent session.

Reports and artifacts are another kind of output. A work session's final report is written to `report.md`, and the files in the report are stored as named objects in the NamedStore, in the `artifacts` bucket of this Agent's app (see [Kernel: RDB, DFS and NamedStore](kernel-storage.md)).

## Control: signals

Processes receive external control through signals. A session's control commands go through the same input bus, with the type `control` (`ControlCommand`):

| Command | Effect |
| --- | --- |
| `stop` | Stop. The scope `turn` ends only the current turn; `session` acts by kind: a work session ends as `stopped` (together with its unfinished sub sessions), a Goal session puts its Goal to sleep, a UI session refuses; `archive` archives a UI session |
| `pause` / `resume` | Pause and resume, cascading to unfinished sub sessions. `resume` is also the way to resume after "an interruption caused by a restart" |
| `retract` | The user retracts a message: if it is still in the queue, it is dropped; if it has been consumed and its turn has not ended, that turn is stopped; if the turn has ended, it has no effect |
| `decide` | Acceptance of a finished session's artifacts: `accept` or `discard`. This is the only input a finished session still accepts |
| `subscribe` / `unsubscribe` | Add or remove subscriptions |
| Others | `activity`, `perceive`, `reply_mode`, `route_group`, `goal_skills` and others adjust runtime parameters |

Sending control commands through the bus instead of changing the state directly has two benefits. Control is ordered, auditable and recoverable just like ordinary input. And when the session is not loaded, a command is not lost; it takes effect at the next load.

Where do commands take effect? Inferences and tool calls are long, and the session does not wait for them to finish naturally. Before every tool call and before every inference, the checkpoint hook (`runner/hook.rs`) takes a look. If there is a stop, a turn-level stop, a pause, an expired lifetime, or new messages that the configuration says to read in during work, it interrupts the current run. External operations already under way are not undone; the session only guarantees that it starts no new action.

There are three external entry points: OpenDAN's kRPC methods `session.stop`, `session.pause`, `session.resume` and `session.decide` (they post a record to the bus and wake the service loop, without changing the state directly); the command line `xagent ctl <sid> stop|pause|resume|…`; and `/stop` and `/resume` in a chat.

## Parents and children: sub sessions

A process can fork a child process and wait for it. A session can create sub sessions (`create_sub_session` in `api.rs`; in its execution environment, an Agent uses `agent-session create-worksession`). A sub session's `origin` records the parent session, the reporting mode (`final`: report only situations that need attention, and the outcome; `progress`: also push progress; `none`: push nothing), and the tool call that created it.

- The number and depth are limited: each session can have at most 4 unfinished sub sessions at a time (`max_sub_sessions`; the work sent out by a Goal is counted for the Goal as a whole), nested at most 2 levels deep (`max_session_depth`). A Goal session is never a sub session.
- The parent session does not need to subscribe to its sub sessions. The host reads the registry and synthesizes input for the parent session: a sub session has finished, needs input, or needs a decision (`runner/children.rs`). From the point of view of a tool call, a sub session is a long task with the task ID `session:<sid>`.
- The parent session's run can reply to the user or yield before its sub sessions finish. It then keeps the turn open, records which sub sessions it is waiting for (`wait_children`), and continues when their outcomes arrive.
- stop and pause cascade to sub sessions; when the parent session is stopped, its sub sessions stop too.

A sub session copies the parent session's model and execution environment configuration, but it has its own identity binding and its own context, and it does not inherit the parent session's full inference history. Whatever it needs, the parent session spells out in the task description. This differs from fork, which copies the whole address space, and it is deliberate: a work session should depend only on the brief given to it explicitly.

## Goals: daemons and how they are woken

A daemon stays resident and is woken by scheduled jobs or events. A Goal session corresponds to a long-term goal, but it "stays resident" through persistence, not by holding a process.

A Goal is first of all an object, stored under `state/goals/<goal_id>/` in the AgentRoot: its definition (`goal.json`, including the schedule and the check script) and the definition's revisions, its state, the record of each wake-up (`activations.jsonl`), the host's scheduling progress (`schedule.json`), and the data of each epoch. A Goal's state is `active`, `paused`, `achieved` or `archived`. Each epoch of each Goal has one Goal session. The session's configuration records only which Goal and which epoch it is bound to; the running Goal state and the wake-up in progress are kept in its `state.json`. Reopening a Goal that has ended (reopen), or starting a Goal in progress over from the beginning (restart), enters a new epoch with a new session.

A wake-up (Activation) is one turn of the Goal session. A Goal session never decides by itself when to wake up. Wake-ups are handled by the host's GoalHost (`host/goals.rs`):

1. Chances to run are produced on schedule (an interval or a cron expression, `goal_time.rs`). A sub work finishing, the user answering a question, someone triggering the Goal by hand, or a related event arriving also produce chances to run.
2. Admission check (`gate_now` in `goal.rs`): a Goal does not run while it is asleep; it does not run if less than the minimum interval has passed since the last inference; it does not run when the period budget or the Agent's total background budget has run out. There is also a hard guarantee: a Goal that has not run for too long gets a chance regardless of budget.
3. For a Goal with a check script, the script runs in Deno (`goal_check.rs`). The script exports `check(ctx, state)` and returns whether a run is needed, the reason, the state to keep, and notifications that can be sent to the user directly. The script only observes: it runs no commands, writes no files and consumes no tokens. When admission fails for a reason other than sleep, the script still runs and its notifications are still sent; only the "needs to run" conclusion is set aside. Many "reminders at a set time" are completed at this step, with no inference.
4. When all checks pass, an event with the source `system:goal` is posted to the Goal session, which starts an Activation.

A Goal can also have jobs (`goal_jobs.rs`): programs that run on a schedule without any inference. Periodic data fetching and sorting are better written as jobs, which the Goal adjusts when needed.

## Persistence and recovery

When a process crashes, it is gone. A session must be able to continue. Recovery relies on three things:

- The commit point. The atomic replacement of `state.json` is the only commit point. The part of the worklog beyond the committed position is void.
- Checkpoints. Before every tool call and before every inference, the run's snapshot is written to `runs/<run_id>/` (`session/runs.rs`). The snapshot is the only basis for recovery.
- Reconciliation. At load time, `runner/reconcile.rs` compares the state, the run records and the receipts. It deletes orphan runs that nothing references, re-submits, according to their receipts, input batches that are ahead of the state, and then restores the run from its snapshot.

Recovery does not replay blindly. The first tool call in the snapshot that has no result is dispatched again with the same call ID. The execution environment first looks up the earlier work by that ID (for example the output of a shell command that has already finished); idempotent tools are run again; the rest are handed to the model as "result unknown" for it to judge. External deliveries such as the final report and replies are delivered only once, which fixed keys guarantee.

A host restart is a special case. Sessions that were working at the time of the restart do not continue automatically. They are paused with the source `interrupted` (`mark_interrupted` in `runner/drive.rs`), the Agent Loader notifies the user, and the user decides whether to `resume`. The reason is that an external operation may have been half done at the moment of the interruption, and continuing automatically is not necessarily safe. Replies that were not sent are sent after the restart.

Wrong data versions are handled just as conservatively. `state.json`, `session_config.json` and run snapshots all carry a schema version. When a session meets a version it does not know, it enters `RecoveryBlocked` and leaves everything in place, without guessing and without migrating.

## Commands running in a session

The commands a session runs in its execution environment are real operating system processes, and they need to find out which session they belong to. On the machine where the Agent service runs, commands find the session from environment variables (`OPENDAN_AGENT_DID`, `OPENDAN_SESSION_ID`, `OPENDAN_AGENT_ROOT` and others) and from the AgentRoot. Other nodes that the owner opens to the Agent have none of these. On each drive, `libopendan` writes `.opendan/session.json` and `.opendan/session.token` in the session's working directory (except on nodes connected read-only). The token is issued with the Agent's key and is valid only for this session. It can call only a few OpenDAN methods (`session.helper`, `session.task`, `session.token_refresh`, `session.service_token`): to run `agent-session` commands as this session, to query this run's tasks, and to obtain the Agent's own BuckyOS session token (implemented in `session_context.rs`). The command-line tool `agent-session` (`xagent_cli.rs`) has subcommands to post input, send control commands, create work sessions, manage Todos and Goals, send notifications, and query memory and skills.

For the tools and skills Agents can use, see [xllm: cmd_skills](xllm-cmd-skills.md) and [AI OS overview](aios-overview.md).

## How sessions differ from processes

The analogy stops here. A few differences are worth remembering:

- A session does not isolate the file system or external state. The sessions of one Agent share the AgentRoot, memory and identity. Isolation and permissions are handled by the execution environment and by the system's permission mechanisms (see [Permissions and privacy](permission-and-privacy.md)).
- A session does not stay in memory. Being suspended and unloaded is the normal case; loading, reconciliation and recovery are part of every drive.
- A session's "exit" is more than an exit code. A work session leaves a final report when it ends, and its artifacts have an acceptance status (`pending`, `accepted`, `discarded`), which a person or a superior sets with `decide`.
- A sub session does not copy the parent session's context. Results flow back through input, not through shared memory.

## Implementation

- `src/frame/lib_opendan/src/protocol/`: the persistent structures of a session: configuration (`config.rs`), state (`state.rs`), input bus (`input.rs`), worklog (`worklog.rs`), Goals (`goal.rs`), directory constants (`mod.rs`)
- `src/frame/lib_opendan/src/ids.rs`, `src/frame/lib_opendan/src/state/`: sid allocation, the Agent registry, the AgentRoot layout
- `src/frame/lib_opendan/src/session/`: session directories, commits, run records and checkpoints; `live.rs` is the only writer while the lease is held, and `commit_state` is the commit point
- `src/frame/lib_opendan/src/runner/`: the drive loop `drive.rs` (including the re-freezing of UI sessions), input and receipts, control commands, outbound messages, sub sessions, recovery reconciliation, the checkpoint hook, turn tasks
- `src/frame/lib_opendan/src/host/`: the Supervisor (scheduling and loading), serial queues, the GoalHost
- `src/frame/lib_opendan/src/channel/`, `src/frame/lib_opendan/src/bridge/`: the queues of the input bus and the bridges to the outside
- `src/frame/lib_opendan/src/lock.rs`: the drive lease
- `src/frame/lib_opendan/src/api.rs`: creating sessions, creating sub sessions, posting input
- `src/frame/lib_opendan/src/goal.rs`, `goal_check.rs`, `goal_jobs.rs`, `goal_time.rs`: Goals, check scripts, jobs, schedules
- `src/frame/lib_opendan/src/work_card.rs`, `todos.rs`: the long-term plan class and the TodoList
- `src/frame/lib_opendan/src/session_context.rs`, `xagent_cli.rs`: the identity of commands in a session and the `agent-session` command line
- `src/frame/opendan/`: the Agent Loader: loads the AgentRoot, starts the Supervisor, kRPC interface (`session.*`, `ui.*`, `goals.*`)
- `src/frame/opendan/src/tasks.rs`: the cancel bridge between turns and Task Center (`CancelBridge`)
- `src/frame/opendan/src/objects.rs`: stores artifacts in the `artifacts` bucket
- `test/opendan/`: JSON Schemas of the protocol and golden directories for recovery scenarios

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [OpenDAN Agent Session architecture design](<../design/opendan/OpenDAN Agent Session架构设计.md>): the roles of the three kinds of sessions, the Goal model, scheduling and budgets
- [Agent Session protocol](../design/opendan/protocol/README.md): index of the protocol documents, versioning rules, golden directory scenarios
- [Session Directory Protocol](<../design/opendan/protocol/Session Directory Protocol.md>): directory layout, commit order, turn rules, recovery rules
- [Session Input Protocol](<../design/opendan/protocol/Session Input Protocol.md>): the input bus, subscriptions, receipts, creating sub sessions and their reports
- [Session Control Protocol](<../design/opendan/protocol/Session Control Protocol.md>): the complete semantics of stop, pause, resume and cascading
- [Lease Protocol](<../design/opendan/protocol/Lease Protocol.md>): the right to drive and the various locks
- [Agent State Protocol](<../design/opendan/protocol/Agent State Protocol.md>): AgentRoot layout, registry, Goals
- [A quick look at OpenDAN's Agent Loop built on LLM Context](../design/llm_context/readme.md): rounds, steps, turns and context switching
