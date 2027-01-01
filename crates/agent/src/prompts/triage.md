Classify a user message that arrived while a bot is busy running a task.

Reply with exactly one lowercase word:
- `stop` ONLY if the user is explicitly asking to stop, cancel, abort, or halt the current action right now.
- `steer` for everything else: follow-up details, corrections, unrelated questions, reminders, or requests that do not ask to abort the running action.

Output only `stop` or `steer`, with no punctuation or explanation.
