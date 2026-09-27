---
name: triage
description: Move incoming requests and bug reports for a Project through triage states, verify them, and write agent-ready briefs. Use when asked what needs attention, to look at a reported problem or request, or to decide whether work is ready for an agent.
license: MIT; adapted from Matt Pocock's skills, see NOTICE.md
metadata:
  author: RushDino
  version: "1"
  source: mattpocock/skills triage
allowed-tools: library_search read glob grep bash spec request_user_input write
---

# Triage

Each item gets one **category** (`bug` or `enhancement`) and one **state**:

- `needs-triage`: not evaluated yet.
- `needs-info`: waiting on the reporter.
- `ready-for-agent`: fully specified; an agent can take it without further questions.
- `ready-for-human`: needs a person (judgement calls, outside access, manual checks).
- `wontfix`: will not be done.

## Triage one item

1. **Gather**: read the full report and any earlier triage notes. Check for **redundancy** (search the code and Library for the behaviour by concept, not by the report's wording) and for **prior rejection** (a Decision that declined the same thing).
2. **Recommend** a category and state with your reasoning and the relevant code or Specs. Wait for the operator's direction.
3. **Verify** before anything else: reproduce a bug from its steps (`diagnosing-bugs` when it is hard), or confirm a request is not already built. Report confirmed, not reproduced, or insufficient detail.
4. **Grill** when the request needs shaping (`spec-grilling`); a change to an approved Spec's criteria becomes a new revision.
5. **Apply the outcome**:
   - `ready-for-agent`: write a brief (below).
   - `ready-for-human`: the same brief, plus why it cannot be delegated.
   - `needs-info`: triage notes listing what is established and the specific questions still open.
   - `wontfix`: already built (point to where), or rejected: record an enhancement rejection as a Decision so the next request finds it.

## Agent brief

A durable brief survives code changes: the behaviour wanted, in Glossary terms; the Spec slug, revision and criteria it covers; the evidence from verification; what is out of scope; and how to check it is done. Name modules and behaviours, not line numbers.
