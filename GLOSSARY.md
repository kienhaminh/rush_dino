# RushDino

RushDino is a personal AI team workspace where an operator collaborates with specialized bots across private conversations, groups, outside channels, a shared Board, and a local Space.

## Language

### People & Roles

**Operator**:
The single authenticated human owner of a RushDino instance who configures bots, approves sensitive actions, and owns private conversations and My Space.
_Avoid_: User, admin, owner

**Person**:
An external human participant who communicates through an outside channel and holds a platform-wide role such as staff, customer, or blocked.
_Avoid_: External user, participant, sender

### Bots & Teams

**Bot**:
A persistent AI team member with its own identity, personality, rules, assigned skills, and private workspace.
_Avoid_: Agent, assistant, worker

**Main**:
The primary bot role that greets the operator, coordinates the team, and manages bot definitions; `Dino` is only its default display name.
_Avoid_: Primary agent, root bot

**Peer**:
Any persistent bot other than Main, specializing in a domain role and collaborating through conversations, groups, channels, and the Board.
_Avoid_: Teammate agent, worker bot, child bot

**Subagent**:
An ephemeral child run spawned inside a turn to perform a bounded subtask without becoming a persistent team member.
_Avoid_: Peer, background bot

**Bot Rules**:
The lasting role contract for a bot defining owned work, independent authority, handoff triggers, and escalation thresholds.
_Avoid_: Standing instructions, system rules

**Bot Notes**:
A bot's private operational notes and lessons maintained for its own future turns.
_Avoid_: Seat notes, scratchpad

### Conversations & Spaces

**Conversation**:
A persisted message thread between the operator, bots, or channel participants.
_Avoid_: Session, thread, chat history

**Group**:
A persistent multi-bot conversation where several bots collaborate and reply under a shared lead.
_Avoid_: Team chat, channel group

**Channel**:
An outside messaging integration, such as Telegram, connecting RushDino bots to external people and chats.
_Avoid_: Bridge, external chat

**Seat**:
A bot's assigned role (`lead`, `member`, or `observer`) inside a specific outside channel.
_Avoid_: Slot, membership note

**My Space**:
The single local folder on the operator's computer containing files, canvases, decks, songs, videos, and documents edited in place.
_Avoid_: Project, mission folder, linked folders, workspace

**Session**:
An ephemeral live connection or runtime execution window, never a persisted conversation thread.
_Avoid_: Conversation, persisted thread

### Work & Automation

**Board**:
The shared Kanban workspace where bots and the operator track work across `todo`, `in_progress`, `needs_you`, and `completed`.
_Avoid_: Task list, tracker

**Task**:
A tracked work item on the Board with an owner, status, expected proof, comments, and optional dependencies or waits.
_Avoid_: Ticket, card, job, goal

**Routine**:
A scheduled recurring workflow, bound playbook, long-horizon goal, or one-shot check-in executed by a bot.
_Avoid_: Agent loop, loop, cron job

**Heartbeat**:
The periodic background wake and liveness cycle that drives persistent bots, pending work checks, scheduled routines, and deterministic runtime self-healing.
_Avoid_: Cron daemon, polling loop

**Task Follow-up**:
A private scheduled check watching a specific Board task's assignment until it is checked once or claimed.
_Avoid_: Heartbeat goal, reminder loop

**Event Trigger**:
An automated rule that fires a bot action when an external event or matching condition occurs.
_Avoid_: Webhook rule, listener

**Handoff**:
A silent, versioned note left for another bot inside a conversation, mission, or Space without waking that bot immediately.
_Avoid_: Silent note, context note

**Needs You**:
The queue of pending decisions, approvals, questions, and escalations waiting on the operator.
_Avoid_: Inbox alerts, pending approvals

### Memory & Knowledge

**Memory**:
Persistent recalled facts and observations retained across conversations for future turns.
_Avoid_: Fact store, long-term notes

**Context Map**:
The indexed graph of related entities, notes, tasks, and policies that bots search to locate relevant context.
_Avoid_: Knowledge graph, OKF graph

**Context Source**:
A versioned file or attachment registered in a conversation that bots can inspect and cite under access checks.
_Avoid_: Context Hub source, uploaded blob

**Policy**:
A curated, versioned guidance page authored and revised for consistent operational rules.
_Avoid_: OKF page, knowledge doc

**Skill**:
A reusable, installable procedure bundle that extends how a bot handles a specialized kind of work.
_Avoid_: Plugin, macro

**Dreaming**:
Background consolidation that reviews completed episodes and distills durable observations and guidance for future turns.
_Avoid_: Sleep consolidation, nightly sync

### Execution & Devices

**Device**:
A linked computer belonging to the operator that executes local Space file operations and authorized client capabilities.
_Avoid_: Client node, remote agent

**Runtime**:
An execution target where commands run, either the cloud sandbox or a connected Device.
_Avoid_: Runner, execution host

**Sandbox**:
The isolated execution environment used to run commands safely away from the operator's computer.
_Avoid_: Container, jail

**Connector**:
An external tool service linked to RushDino via MCP so bots can call its capabilities.
_Avoid_: Integration, MCP bridge

**Provider Profile**:
A configured model-provider credential and endpoint entry that bots and routines can select.
_Avoid_: Model key, LLM config

**Eval**:
A repeatable scenario suite measuring bot behavior, routing, and system regressions across model configurations.
_Avoid_: Benchmark, smoke test
