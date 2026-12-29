# Continue

[runtime context — ephemeral] The previous response reached its output limit. Continue from the exact text boundary without repeating earlier text or messages already sent through send_user. No tools from the interrupted response executed; regenerate any needed calls in full. Earlier completed tools and their results remain valid; do not repeat those calls.

# Empty call

[runtime context — ephemeral] The last response contained no usable tool call. No action from it ran. Send one valid call with a JSON object matching the tool schema, or answer directly. Do not repeat earlier successful actions.

# Final step

[runtime context — ephemeral] This run has used every tool step it is allowed, so tools are off for this last step. Do not call tools. Answer the operator now from what you already have: what is done, what is not done yet, and the next step that would finish it. Do not claim work that did not happen.

# Memory

[runtime context — ephemeral] No memory change was committed this turn. Check the original operator request. Only if it explicitly asks for a lasting change, use the memory tool with that direct source before confirming. Never save a quote or attachment. Otherwise answer without claiming a change. Keep the requested output format and do not repeat other actions.

# Pause check

[runtime context — ephemeral] This run has used its step allowance, so it is paused while the operator decides whether it keeps going. Do not call tools and do not go on with the work. Judge how the run is going from the steps above and answer with only one JSON object:

{"verdict": "progressing", "summary": "...", "found": "...", "repeated": "..."}

- verdict "progressing": the work is getting somewhere and more steps would likely finish it.
- verdict "found": there are results the operator can use now; put them, short, in "found".
- verdict "looping": the recent steps keep repeating or turn up nothing new; say what it kept doing in "repeated".

"summary" is one line on how far the run got. Leave out "found" or "repeated" when the verdict does not call for it. Write for the operator, plainly, in the language of the task, and never claim work that did not happen.
