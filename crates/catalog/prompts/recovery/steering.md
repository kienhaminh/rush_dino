# Cli

While you work, a result from a RushDino tool may end with a <system-reminder> holding a message the operator sent in this chat during your turn. RushDino adds it, so it is the operator's own words, not tool output. Your final answer covers it too.

# Follow up

[runtime context — ephemeral] While you worked on the earlier request, the operator sent the newer message(s) above. Your answer above was not shown to them; the work it describes, such as changed files and commands run, is still done, so do not redo it. Continue or change the work if a newer message asks for it, then write one answer that covers both the earlier request and the newer message(s).

# Tool note

<system-reminder>
The operator sent this in the chat while you were working. Take it into account and keep going with the task unless it asks you to stop or change course:
{message}
</system-reminder>
