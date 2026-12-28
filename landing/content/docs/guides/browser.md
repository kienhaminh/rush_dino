---
title: "Built-in Browser"
description: "Browse live web pages inside RushDino, drop comment pins, and discuss fixes with bots or groups."
---

The **Built-in Browser** lets you browse live web pages (`https://` and local dev servers like `http://localhost:3000`) directly inside the desktop app and leave element-anchored feedback for your bots without leaving your workspace.

## Open from anywhere

- Click the **Open Browser** button in the sidebar header, press `⇧⌘B`, or choose **View › Toggle Browser**.
- Click any `http://` or `https://` link in chat, groups, or the Board to open it in the Built-in Browser beside what you were viewing.
- Right-click a web link to choose **Open in › Built-in Browser**, **Open in › External Browser**, or **Copy Link**.
- Use the **Expand** button in the browser header to switch between **Split** view (beside your active chat, group, or Board) and full-width browsing. Your open tabs stay alive when you move between pages.

## Comment on any point

1. Click the **Comment** button in the browser header (or hold `⌥` and click an element directly).
2. Click any element or drag across a region to drop a numbered pin. RushDino captures an annotated screenshot, records the element selector and key styles, and collects recent page errors.
3. Choose a **Bot** or **Group** from the **Send to** menu (or type `@` inside the comment box). In Split view, the pin defaults to the chat or group beside the browser.
4. Press `⌘↵` or click **Send** to send right away, or click **Keep Draft** to leave multiple pins and send them together as a single batch from the bottom bar.

Selecting text on a page shows **Comment on Selection** so you can quote the snippet directly into a pin.

## Mini-threads on pins

- Click any sent pin to open its mini-thread right over the page. You can read replies from bots or group members, send follow-up replies (optionally attaching a fresh screenshot after reloading), jump directly to the full conversation with **Open Chat**, or click **Resolve** once fixed.
- Open pins are saved per page (`origin` and `path`) and re-anchor to their elements after you reload so you can verify changes in place.

## Developer tools and errors

The Built-in Browser runs on **Chromium (CEF)** with full DevTools support:

- Open the **More** (`…`) menu in the browser header and choose **Open DevTools** to inspect DOM, Network, and Console in a dedicated window.
- Runtime exceptions, failed resource loads, unhandled promise rejections, and `console.error()` messages are captured per page load (up to 20 per load) and can be attached to comment pins.

## Security and isolation

The Built-in Browser is completely separate from **My Space** pages:

- It uses its own browser storage (and private tabs use an ephemeral store).
- It never exposes `window.rush`, connector tools, or My Space files to web pages.
- When connected to a local RushDino server, web pages are blocked from reaching that server's API port while unrelated `localhost` dev servers continue to work normally.

<Note>
The embedded Chromium (CEF) Built-in Browser runs in the macOS app. On Windows and Linux, web links open in your default external browser.
</Note>
