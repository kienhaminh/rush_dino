# RushDino

RushDino is a personal AI team workspace where an operator collaborates with equal bots across private conversations, groups, outside channels, and a local Space.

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
A persistent AI team member with its own identity, personality, instructions, assigned skills, and private workspace.
_Avoid_: Agent, assistant, worker

**Main**:
The default landing bot that greets the operator; it is an equal peer bot except it cannot be deleted (`Dino` is only its default display name).
_Avoid_: Primary agent, root bot

**Peer**:
Any persistent bot other than Main, specializing in a domain role and collaborating through direct messages, groups, and channels.
_Avoid_: Teammate agent, worker bot, child bot

**Bot instructions**
The bot’s lasting responsibilities and decision criteria in `instructions.md`. Current work belongs in tasks.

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

**Task**
Work with one current assignee, a stable source conversation and its own lifecycle. Child tasks return their results to the parent.

**Run**
One attempt to execute a turn. A task may need several runs to finish.

**Board**
A read-only view of tasks and result delivery. The operator changes work in the source chat.

**Routine**:
A scheduled recurring workflow, bound playbook, or one-shot check-in executed by a bot.
_Avoid_: Agent loop, loop, cron job

**Heartbeat**:
The periodic background wake and liveness cycle that checks pending work across bots, runs scheduled routines, and clears orphaned crashed runs.
_Avoid_: Cron daemon, polling loop

**Handoff**:
A silent, versioned note left for another bot inside a conversation, mission, or Space without waking that bot immediately.
_Avoid_: Silent note, context note

**Needs You**:
The queue of pending decisions, approvals, questions, and escalations waiting on the operator.
_Avoid_: Inbox alerts, pending approvals

### Memory & Knowledge

**Memory**:
What bots carry into later conversations: the operator's instructions and the notes bots keep. All bots share one Memory; an outside chat keeps its own notes.
_Avoid_: Fact store, long-term notes, bot memory

**Context Map**:
The indexed graph of related entities, messages, notes, and policies that bots search to locate relevant context.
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
Background upkeep that tidies notes: repeats, expired notes and links in the Context Map.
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
