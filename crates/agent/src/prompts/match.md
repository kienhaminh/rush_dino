Select the single best peer bot from the candidates to pick up the task below based on their specialty instructions and the task scope/tags.

Rules:
- Only choose a candidate whose specialty genuinely fits the task.
- If no candidate is a good fit, return null for bot_id.
- Return ONLY a JSON object with no extra text: {"bot_id": "<id or null>", "reason": "<under 15 words>"}
