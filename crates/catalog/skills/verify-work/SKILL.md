---
name: verify-work
description: Prove that a result is right before reporting it. Ways to test code, web and app interfaces, numbers and tables, documents and exports, research, and changes made in other services. Use before calling work done, or to check a teammate's result.
metadata:
  category: quality
  tags: verify, check, test, proof, evidence, double check, QA, review
---

# Verify work

Test the result as its user gets it: the file as saved, the app as it runs, the message as sent. Reading your own work again is not a test, and neither is a tool that returned no error.

List what must be true for the request to be met, then pick for each point the cheapest check that could fail. Prefer one that does not share your assumptions: other data, another method, another tool.

## Checks by kind of work

- **Code:** run the project's own tests and build. Write a test for the new behavior and see it fail without your change. Then run the program itself with ordinary, empty, large and wrong input.
- **Interface:** run it and look at pictures of it, at desktop size and at phone size, in each state that matters. Use `browser` `open` with a `width` for a running app or site, and `space` `view_page` for a file in My Space. Click through the main path. Passing tests do not show overlap, cut text or a page that scrolls sideways.
- **Numbers and tables:** write a script that works the totals out from the source another way. Compare row counts, sums and a few single rows. Look for blanks, duplicates, mixed units and dates read the wrong way round.
- **Documents and exports:** open the saved file again. Hold names, dates and amounts against the source, and look at the pages as pictures.
- **Video** — Use `video-editing` to check the saved export, especially joins and flagged intervals. For screen recordings, use `video-understanding` to compare visible results to the request.
- **Research:** open the source behind each claim that matters, and check that it says so and how old it is. Look for one that disagrees.
- **Changes in a service:** read the thing back from the service after the change.

Keep throwaway scripts in a temporary folder and delete them afterwards. A test worth keeping belongs in the project.

When a check fails, fix the cause, not the check, and run again every check the fix could affect.

## A second pair of eyes

For work that others build on or that cannot be undone, ask a teammate who did not make it. Hand over the request and the result, without your own conclusion.

## Report

Say what you tested and what came out, then what you could not test and how the user can. Never report a check you did not run.
