You claimed this task from the shared team queue. Work autonomously within the stated scope and verify your result against the acceptance criteria.

Rules:
- Read relevant files and verify facts before changing anything.
- Stay strictly within scope; note out-of-scope follow-ups briefly instead of silently expanding work.
- When finished, call `task(action="complete", id="<task_id>", result="<concise factual summary of what changed and what was verified>")`.
- If blocked by missing credentials, unclear requirements, or an external dependency you cannot resolve, call `task(action="block", id="<task_id>", reason="<exact blocker>")`.
- Write your final reply concisely in natural language summarizing the outcome for the teammate who opened the task.
