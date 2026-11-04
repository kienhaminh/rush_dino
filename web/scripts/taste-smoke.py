#!/usr/bin/env python3
"""Check the production workspace's responsive and interactive UI contracts.

Build web once, then the server, before running. This intentionally imports the
real-runtime fixture from panel-smoke rather than replacing application APIs.
The only browser transport controls hold/fail the tasks list for recovery proof.
"""

import argparse
import importlib.util
import json
import os
import re
from pathlib import Path
import sys
import tempfile
import threading
import traceback
import uuid
from datetime import datetime, timezone

from playwright.sync_api import expect, sync_playwright

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("taste_panel_fixture", ROOT / "web/scripts/panel-smoke.py")
panels = importlib.util.module_from_spec(spec)
assert spec and spec.loader
spec.loader.exec_module(panels)


def in_viewport(locator):
    expect(locator).to_be_visible()
    expect(locator).to_be_in_viewport(ratio=1)
    box = locator.bounding_box()
    assert box is not None
    viewport = locator.page.viewport_size
    assert box["x"] >= -1 and box["y"] >= -1, box
    assert box["x"] + box["width"] <= viewport["width"] + 1, box
    assert box["y"] + box["height"] <= viewport["height"] + 1, box
    return box


def layout(page):
    state = page.evaluate("""() => ({
      width: innerWidth, height: innerHeight,
      documentWidth: document.documentElement.scrollWidth,
      documentHeight: document.documentElement.scrollHeight,
      bodyWidth: document.body.scrollWidth,
      bodyHeight: document.body.scrollHeight,
      frameworkOverlay: !!document.querySelector('vite-error-overlay, nextjs-portal')
    })""")
    assert state["documentWidth"] <= state["width"] + 1, state
    assert state["bodyWidth"] <= state["width"] + 1, state
    assert state["documentHeight"] <= state["height"] + 1, state
    assert not state["frameworkOverlay"], state
    return state


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, default=ROOT / "dist/taste-ui")
    parser.add_argument("--keep-runtime", action="store_true", help="Retain the disposable Rust server, web gateway, and data after a passing run.")
    args = parser.parse_args()
    output = args.out.resolve()
    output.mkdir(parents=True, exist_ok=True)
    binary = Path(os.environ.get("RUSHDINO_WEB_SMOKE_BINARY", ROOT / "target/debug/rushdino-server"))
    assert binary.is_file(), f"Missing server binary: {binary}"
    assert (ROOT / "web/dist/index.html").is_file(), "Build production web first"
    report = {
        "schemaVersion": 1,
        "startedAt": datetime.now(timezone.utc).isoformat(),
        "status": "running",
        "checks": {},
        "browserPath": "Python Playwright, Chrome channel",
        "scope": "Production Rust server, Bun gateway and built web/OpenUI assets; disposable home; local mock LLM only.",
        "limits": [
            "Chromium only; macOS native UI is verified separately.",
            "Screenshots support manual visual review; assertions cover layout and behavior, not aesthetic quality.",
            "Full OpenUI admission/conflict/restart coverage remains owned by panel-smoke.py.",
        ],
    }
    processes, logs = {}, []
    upstream = browser = temporary = page = client = None
    browser_errors, console_errors, failed_responses = [], [], []
    controlled_failure = {"active": False}

    def capture(name):
        page.screenshot(path=str(output / f"{name}.png"), full_page=True, animations="disabled")

    def check(name, run):
        try:
            details = run()
            report["checks"][name] = {"passed": True, **(details or {})}
        except Exception as error:
            report["checks"][name] = {"passed": False, "error": str(error), "traceback": traceback.format_exc()}
            if page:
                try:
                    capture(f"failure-{name}")
                    report["checks"][name]["focusedElement"] = page.evaluate("({tag: document.activeElement?.tagName, label: document.activeElement?.getAttribute('aria-label'), text: document.activeElement?.textContent?.slice(0,200)})")
                    page.reload(wait_until="domcontentloaded")
                except Exception:
                    pass
        (output / "results.json").write_text(json.dumps(report, indent=2) + "\n")
        print(f"{name}: {'PASS' if report['checks'][name]['passed'] else 'FAIL'}", flush=True)

    try:
        temporary = tempfile.TemporaryDirectory(prefix="rushdino-taste-", dir="/private/tmp" if sys.platform == "darwin" else None)
        parent = Path(temporary.name)
        upstream = panels.fixture.MockUpstream(output / "provider.log")
        upstream.RequestHandlerClass = panels.OpenUIProvider
        upstream.turns, upstream.proposals = [], []
        threading.Thread(target=upstream.serve_forever, daemon=True).start()
        backend_port, web_port = panels.free_port(), panels.free_port()
        home = panels.fixture.make_home(parent, backend_port, upstream.base_url)
        workspace = home / "sample-workspace"
        workspace.mkdir()
        (workspace / "README.md").write_text("# UI verification\n\nA disposable project for responsive browser checks.\n")
        for name in ["server", "gateway"]:
            logs.append((output / f"{name}.log").open("w", buffering=1))
        panels.start_backend(binary, home, backend_port, upstream, logs[0], processes)
        client = panels.fixture.Client(backend_port)
        _, project = panels.run_api(client, "POST", "/api/projects", {
            "name": "Taste UI sample project", "path": str(workspace),
            "description": "A project with a deliberately long description. " * 12,
        }, expected=(201,))
        panels.start_gateway(home, backend_port, web_port, logs[1], processes)
        base = f"http://127.0.0.1:{web_port}"
        report["runtime"] = {"url": base, "backendPort": backend_port, "gatewayPort": web_port, "home": str(home) if args.keep_runtime else "temporary; removed after run", "pids": {name: process.pid for name, process in processes.items()}}

        with sync_playwright() as playwright:
            browser = playwright.chromium.launch(channel="chrome", headless=True)
            context = browser.new_context(viewport={"width": 1440, "height": 900}, color_scheme="light")
            context.tracing.start(screenshots=True, snapshots=True, sources=False)
            page = context.new_page()
            page.on("pageerror", lambda error: browser_errors.append(str(error)))
            page.on("console", lambda message: console_errors.append({"message": message.text, "controlled": controlled_failure["active"]}) if message.type == "error" else None)
            page.on("response", lambda response: failed_responses.append({"url": response.url, "status": response.status, "controlled": controlled_failure["active"]}) if response.status >= 400 else None)

            def route(path):
                page.goto(base + "/#" + path, wait_until="domcontentloaded")
                expect(page).to_have_title(re.compile(r"^RushDino(?:\s|$)"))

            def ready(path):
                route(path)
                if path == "/chat":
                    panels.wait_chat(page)
                elif path.startswith("/projects/"):
                    expect(page.get_by_role("heading", name=project["name"], exact=True)).to_be_visible()
                elif path == "/tasks":
                    expect(page.get_by_role("heading", name=re.compile(r"^Tasks\b"))).to_be_visible()
                    expect(page.get_by_role("button", name="New task", exact=True)).to_be_enabled()
                elif path == "/workflows":
                    expect(page.get_by_role("region", name="Workflows", exact=True)).to_be_visible()
                    expect(page.get_by_role("heading", name="Recent tasks", exact=True)).to_be_visible()
                elif path == "/agents":
                    expect(page.get_by_label("Search agents", exact=True)).to_be_visible()
                elif path == "/team-activity":
                    expect(page.get_by_role("heading", name="Team Activity", exact=True)).to_be_visible()
                elif path == "/processes":
                    expect(page).to_have_url(base + "/workflows")
                    expect(page.get_by_role("region", name="Workflows", exact=True)).to_be_visible()
                elif path == "/settings":
                    expect(page.get_by_role("button", name="Light", exact=True)).to_be_visible()

            def navigation():
                ready("/chat")
                page.get_by_role("link", name="Tasks", exact=True).click()
                expect(page).to_have_url(base + "/tasks")
                expect(page.get_by_text("No tasks yet", exact=True)).to_be_visible()
                page.keyboard.press("Meta+k" if sys.platform == "darwin" else "Control+k")
                search = page.get_by_role("dialog", name="Search workspace", exact=True).get_by_role("combobox", name="Search pages and projects", exact=True)
                expect(search).to_be_focused()
                search.fill("Taste UI sample project")
                page.keyboard.press("ArrowDown")
                page.keyboard.press("Enter")
                expect(page).to_have_url(base + "/projects/" + project["id"])
                expect(page.get_by_role("dialog")).to_have_count(0)
                for label in [re.compile(r"^Executions\b"), "Library", "Activity", "Overview"]:
                    page.get_by_role("tab", name=label, exact=True).click()
                    expect(page.get_by_role("tab", name=label, exact=True)).to_have_attribute("aria-selected", "true")
                capture("desktop-project")
                return {"keyboardSearchNavigated": True, "projectTabsResponded": True}
            check("navigation-and-keyboard", navigation)

            paths = ["/chat", "/projects/" + project["id"], "/tasks", "/workflows", "/agents", "/processes", "/team-activity", "/settings"]
            for width in [320, 390, 768, 1440]:
                page.set_viewport_size({"width": width, "height": 700 if width < 768 else 900})
                for path in paths:
                    name = path.split("/")[1]
                    def responsive(path=path, name=name, width=width):
                        ready(path)
                        if path == "/chat":
                            in_viewport(page.get_by_label("Message RushDino", exact=True))
                        elif path == "/tasks":
                            in_viewport(page.get_by_role("button", name="New task", exact=True))
                        elif path == "/agents":
                            in_viewport(page.get_by_role("button", name="New agent", exact=True))
                        if path == "/settings" and width < 768:
                            in_viewport(page.get_by_role("tab", name="General", exact=True))
                            page.get_by_role("tab", name="Providers", exact=True).click()
                            expect(page.get_by_role("button", name="Add provider", exact=True)).to_be_visible()
                            page.get_by_role("tab", name="General", exact=True).click()
                            expect(page.get_by_role("button", name="Light", exact=True)).to_be_visible()
                        if width < 768:
                            page.get_by_role("button", name="Toggle sidebar", exact=True).click()
                            expect(page.get_by_role("dialog")).to_be_visible()
                            page.keyboard.press("Escape")
                            expect(page.get_by_role("dialog")).to_have_count(0)
                            in_viewport(page.get_by_role("button", name="Toggle sidebar", exact=True))
                        result = layout(page)
                        capture(f"{width}-{name}")
                        return result
                    check(f"layout-{width}-{name}", responsive)

            def compact_inspector():
                for width in [390, 768]:
                    page.set_viewport_size({"width": width, "height": 560})
                    ready("/chat")
                    composer = page.get_by_label("Message RushDino", exact=True)
                    composer_box = in_viewport(composer)
                    assert composer_box["x"] + composer_box["width"] >= width - 48, composer_box
                    page.get_by_role("button", name="Show runtime status", exact=True).click()
                    dialog = page.get_by_role("dialog", name="Runtime status", exact=True)
                    expect(dialog).to_be_visible()
                    in_viewport(dialog.get_by_role("button", name="Close runtime status", exact=True))
                    dialog.get_by_role("button", name="Running tasks", exact=True).click()
                    expect(dialog.get_by_text("No active tasks or sessions.", exact=True)).to_be_visible()
                    capture(f"{width}-runtime-sheet")
                    page.keyboard.press("Escape")
                    expect(dialog).to_have_count(0)
                    expect(page.get_by_role("button", name="Show runtime status", exact=True)).to_be_focused()
                    in_viewport(composer)
                return {"widths": [390, 768], "sheetClosedByEscape": True, "focusRestored": True, "composerUsesAvailableWidth": True}
            check("compact-runtime-inspector", compact_inspector)

            def project_form():
                page.set_viewport_size({"width": 320, "height": 560})
                ready("/projects/" + project["id"])
                content = page.get_by_label("Project content", exact=True)
                content.focus()
                page.keyboard.press("End")
                expect(content.get_by_text(str(workspace), exact=True)).to_be_in_viewport(ratio=1)
                capture("mobile-project-content-bottom")
                page.get_by_role("button", name="Project settings", exact=True).click()
                dialog = page.get_by_role("dialog", name="Edit project", exact=True)
                expect(dialog).to_be_visible()
                expect(dialog.get_by_label("Name", exact=True)).to_be_focused()
                in_viewport(dialog.get_by_role("button", name="Close dialog", exact=True))
                in_viewport(dialog.get_by_role("button", name="Save changes", exact=True))
                path = dialog.get_by_label("Workspace path", exact=True)
                path.scroll_into_view_if_needed()
                in_viewport(path)
                in_viewport(dialog.get_by_role("button", name="Save changes", exact=True))
                layout(page)
                capture("mobile-project-dialog-bottom")
                page.keyboard.press("Escape")
                expect(dialog).to_have_count(0)
                expect(page.get_by_role("button", name="Project settings", exact=True)).to_be_focused()
                opener = page.get_by_role("button", name="Project settings", exact=True)
                for action in ["Cancel", "Close dialog", "Save changes"]:
                    opener.click()
                    expect(dialog).to_be_visible()
                    dialog.get_by_role("button", name=action, exact=True).click()
                    expect(dialog).to_have_count(0)
                    expect(opener).to_be_focused()
                opener.click()
                expect(dialog).to_be_visible()
                dialog.get_by_role("button", name="Delete project…", exact=True).click()
                expect(dialog).to_have_count(0)
                confirmation = page.get_by_role("dialog", name="Delete " + project["name"] + "?", exact=True)
                expect(confirmation).to_be_visible()
                assert confirmation.evaluate("element => element.contains(document.activeElement)"), "Delete confirmation did not retain dialog focus"
                capture("mobile-project-delete-confirmation")
                confirmation.get_by_role("button", name="Cancel", exact=True).click()
                expect(confirmation).to_have_count(0)
                expect(opener).to_be_focused()
                _, remaining = panels.run_api(client, "GET", "/api/projects/" + project["id"])
                assert remaining["project"]["id"] == project["id"], remaining
                return {"closeAndSaveVisible": True, "bottomFieldReachable": True, "projectBottomReachableByKeyboard": True, "focusRestoredAfter": ["Escape", "Cancel", "Close dialog", "Save changes", "Delete confirmation cancel"], "deleteTransitionKeptFocusInsideDialog": True, "projectRetained": True}
            check("short-mobile-project-form", project_form)

            def short_form():
                page.set_viewport_size({"width": 390, "height": 560})
                ready("/tasks")
                page.get_by_role("button", name="New task", exact=True).click()
                dialog = page.get_by_role("dialog", name="New task", exact=True)
                expect(dialog).to_be_visible()
                assert dialog.evaluate("element => element.contains(document.activeElement)"), "New task did not receive dialog focus"
                title = page.get_by_label("Task title", exact=True)
                for _ in range(12):
                    if title.evaluate("element => element === document.activeElement"):
                        break
                    page.keyboard.press("Tab")
                expect(title).to_be_focused()
                in_viewport(dialog.get_by_role("button", name="Cancel", exact=True))
                in_viewport(dialog.get_by_role("button", name="Save draft", exact=True))
                page.get_by_label("Task title", exact=True).fill("Review responsive task form")
                page.get_by_label("Task Project", exact=True).select_option(project["id"])
                page.get_by_label("Task request", exact=True).fill("Check that the form body scrolls and its save action stays reachable.")
                criteria = page.get_by_label("Acceptance criteria", exact=True)
                criteria.scroll_into_view_if_needed()
                criteria.fill("The draft remains visible after reloading the task board.")
                criteria.hover()
                page.mouse.wheel(0, 180)
                in_viewport(criteria)
                form_region = dialog.get_by_label("Task form", exact=True)
                form_region.focus()
                page.keyboard.press("End")
                in_viewport(dialog.get_by_label("Preferred Workflow", exact=True))
                in_viewport(dialog.get_by_role("button", name="Save draft", exact=True))
                capture("mobile-task-dialog-bottom")
                dialog.get_by_role("button", name="Save draft", exact=True).click()
                expect(dialog).to_have_count(0)
                expect(page.get_by_role("link", name="Review responsive task form", exact=True)).to_be_visible()
                page.reload(wait_until="domcontentloaded")
                expect(page.get_by_role("link", name="Review responsive task form", exact=True)).to_be_visible()
                page.get_by_label("Search tasks", exact=True).fill("no-matching-task-731")
                expect(page.get_by_text("No matching tasks", exact=True)).to_be_visible()
                page.get_by_role("button", name="Clear filters", exact=True).last.click()
                expect(page.get_by_role("link", name="Review responsive task form", exact=True)).to_be_visible()
                page.get_by_role("link", name="Review responsive task form", exact=True).click()
                expect(page.get_by_role("heading", name="Review responsive task form", exact=True)).to_be_visible()
                expect(page.get_by_role("button", name="Start task", exact=True)).to_be_enabled()
                layout(page)
                capture("mobile-task-detail")
                return {"footerVisibleWithoutScrolling": True, "bottomFieldReachable": True, "draftSurvivedReload": True, "filteredEmptyStateRecovered": True, "savedDraftDetailRendered": True}
            check("short-mobile-task-form", short_form)

            def theme_and_scroll():
                ready("/settings")
                page.get_by_role("button", name="Dark", exact=True).click()
                expect(page.get_by_role("button", name="Dark", exact=True)).to_have_attribute("aria-pressed", "true")
                dark_color = page.locator("body").evaluate("el => getComputedStyle(el).backgroundColor")
                page.reload(wait_until="domcontentloaded")
                expect(page.get_by_role("button", name="Dark", exact=True)).to_have_attribute("aria-pressed", "true")
                assert page.locator("body").evaluate("el => getComputedStyle(el).backgroundColor") == dark_color
                region = page.get_by_role("region", name="Settings", exact=True)
                region.focus()
                page.keyboard.press("End")
                bottom = page.get_by_text("Runtime home", exact=True)
                expect(bottom).to_be_in_viewport()
                capture("mobile-settings-bottom-dark")
                region.press("Home")
                page.get_by_role("button", name="Light", exact=True).click()
                expect(page.get_by_role("button", name="Light", exact=True)).to_have_attribute("aria-pressed", "true")
                light_color = page.locator("body").evaluate("el => getComputedStyle(el).backgroundColor")
                assert dark_color != light_color, {"dark": dark_color, "light": light_color}
                return {"themeSurvivedReload": True, "settingsBottomReachableByKeyboard": True, "darkBackground": dark_color, "lightBackground": light_color}
            check("theme-and-keyboard-scroll", theme_and_scroll)

            def failure_recovery():
                panels.run_api(client, "POST", "/api/tasks", {
                    "commandId": str(uuid.uuid4()), "expectedVersion": 0,
                    "title": "Recover the saved task list", "request": "A saved fixture must remain available after a temporary transport failure.",
                    "criteria": ["Retry displays this persisted task."], "projectId": project["id"], "workflowSelection": "auto",
                }, expected=(200, 201))
                page.set_viewport_size({"width": 1440, "height": 900})
                held = []
                page.route("**/api/tasks", lambda request: held.append(request))
                page.goto(base + "/?taste-loading/tasks", wait_until="domcontentloaded")
                expect(page.get_by_text("Loading tasks…", exact=True)).to_be_visible()
                capture("tasks-loading")
                page.unroute("**/api/tasks")
                for request in held:
                    request.continue_()
                expect(page.get_by_role("button", name="New task", exact=True)).to_be_enabled()
                controlled_failure["active"] = True
                page.route("**/api/tasks", lambda request: request.fulfill(status=503, content_type="application/json", body=json.dumps({"error": "Controlled UI smoke outage"})))
                page.reload(wait_until="domcontentloaded")
                alert = page.get_by_role("alert").filter(has_text="Unable to load tasks")
                expect(alert).to_be_visible(timeout=15000)
                expect(page.get_by_role("button", name="New task", exact=True)).to_be_disabled()
                capture("tasks-recoverable-error")
                page.unroute("**/api/tasks")
                alert.get_by_role("button", name="Retry", exact=True).click()
                expect(page.get_by_role("link", name="Recover the saved task list", exact=True)).to_be_visible()
                expect(alert).to_have_count(0)
                expect(page.get_by_role("button", name="New task", exact=True)).to_be_enabled()
                controlled_failure["active"] = False
                return {"loadingVisible": True, "failureVisible": True, "retryRestoredSavedTask": True}
            check("loading-error-retry", failure_recovery)

            def populated_details():
                _, agents = panels.run_api(client, "GET", "/api/agents")
                agent = agents["items"][0]
                _, runtime = panels.run_api(client, "GET", "/api/agents/" + agent["id"] + "/runtime")
                file = next(file for file in runtime["files"] if file.get("content"))
                for width in [320, 1440]:
                    page.set_viewport_size({"width": width, "height": 700 if width < 768 else 900})
                    route("/agents/" + agent["id"])
                    expect(page.get_by_role("heading", level=1)).to_contain_text(agent["name"])
                    page.get_by_role("button", name=re.compile(r"^" + re.escape(file["name"]))).click()
                    expect(page.locator("pre").first).to_contain_text(file["content"].strip()[:80])
                    expect(page.locator("pre").first).to_be_visible()
                    layout(page)
                    capture(f"{width}-agent-detail")
                graph = {
                    "schemaVersion": 3, "objective": "Inspect the prepared sample", "criteria": ["The sample can be reviewed."],
                    "maxConcurrency": 1, "input": {}, "inputSchema": {"type": "object"}, "edges": [],
                    "nodes": [{"id": "review_sample", "capability": "agent_session", "agentId": agent["id"],
                               "instructions": "Review the supplied sample without changing any files.", "dependsOn": [], "inputs": [], "outputs": [],
                               "arguments": {}, "inputSchema": {"type": "object"}, "outputSchema": {"type": "string"},
                               "timeoutSeconds": 60, "maxAttempts": 1}],
                }
                _, workflow = panels.run_api(client, "POST", "/api/workflows", {"commandId": str(uuid.uuid4()), "expectedVersion": 0, "projectId": project["id"], "graph": graph}, expected=(200, 201))
                for width in [320, 1440]:
                    page.set_viewport_size({"width": width, "height": 560 if width < 768 else 900})
                    # Chrome's native headless window must contain the emulated
                    # viewport; otherwise bottom-panel wheel events fall outside
                    # its input bounds even though DOM hit-testing succeeds.
                    cdp = context.new_cdp_session(page)
                    window = cdp.send("Browser.getWindowForTarget")
                    cdp.send("Browser.setWindowBounds", {
                        "windowId": window["windowId"],
                        "bounds": {"width": 1440, "height": 1000},
                    })
                    cdp.detach()
                    route("/workflows/" + workflow["workflowId"])
                    expect(page.locator(".workflow-canvas-stage")).to_be_visible()
                    collapse = page.get_by_role("button", name="Collapse workflow details", exact=True)
                    if collapse.is_visible():
                        collapse.click()
                    in_viewport(page.get_by_role("button", name="Fit graph", exact=True))
                    page.get_by_role("button", name="Fit graph", exact=True).click()
                    node = page.get_by_role("button", name=re.compile(r"^Review sample,.*Select to inspect details\.$", re.I))
                    node.click()
                    expect(node).to_have_attribute("aria-pressed", "true")
                    # Scroll only after the panel has reached its expanded size.
                    page.locator(".workflow-hub").evaluate("async el => { await Promise.all(el.getAnimations({subtree: true}).map(a => a.finished.catch(() => {}))); }")
                    instructions = page.get_by_text(graph["nodes"][0]["instructions"], exact=True)
                    instructions.evaluate("el => el.scrollIntoView({block: 'center'})")
                    expect(instructions).to_be_in_viewport(ratio=1)
                    inspector = page.locator(".workflow-hub")
                    in_viewport(inspector)
                    node_tab = inspector.get_by_role("tab", name="Node", exact=True)
                    expect(node_tab).to_have_attribute("aria-selected", "true")
                    panel = inspector.get_by_role("tabpanel", name="Node", exact=True)
                    expect(panel).to_contain_text("Time limit")
                    expect(panel).to_contain_text("1 min")
                    expect(panel.get_by_text("Queued", exact=True)).to_have_count(1)
                    node_tab.focus()
                    page.keyboard.press("ArrowRight")
                    expect(inspector.get_by_role("tabpanel", name=re.compile("Criteria"))).to_be_visible()
                    page.keyboard.press("Home")
                    expect(inspector.get_by_role("tabpanel", name=re.compile("Executions"))).to_be_visible()
                    node_tab.click()
                    scroll = inspector.locator('[data-slot="scroll-area-viewport"]')
                    capture(f"{width}-workflow-inspector-before-scroll")
                    scroll.hover()
                    page.mouse.wheel(0, 1500)
                    expect(panel.get_by_text("No attempts yet.", exact=True)).to_be_in_viewport(ratio=1)
                    # Switch to short content and back before keyboard scrolling;
                    # do not race a native animation with a scripted scroll reset.
                    inspector.get_by_role("tab", name=re.compile("Criteria")).click()
                    node_tab.click()
                    scroll.focus()
                    page.keyboard.press("End")
                    expect(panel.get_by_text("No attempts yet.", exact=True)).to_be_in_viewport(ratio=1)
                    inspector.get_by_role("button", name="Collapse workflow details", exact=True).click()
                    expect(inspector.get_by_role("tablist")).to_have_count(0)
                    inspector.get_by_role("button", name="Expand workflow details", exact=True).click()
                    expect(inspector.get_by_role("tabpanel", name="Node", exact=True)).to_be_visible()
                    scroll.evaluate("el => el.scrollTop = 0")
                    layout(page)
                    capture(f"{width}-workflow-detail")
                return {"widths": [320, 1440], "agentInstructionsExpanded": True, "workflowNodeInspected": True, "inspectorKeyboardTabs": True, "inspectorWheelAndBottomContent": True, "workflowStartCommandSent": False}
            check("populated-agent-and-workflow-details", populated_details)

            def openui():
                ready("/chat")
                panels.send_panel_prompt(page, "valid", 1)
                frame = panels.show_panel(page, 0, output, [])
                expect(frame.get_by_role("table")).to_be_visible(timeout=15000)
                light_panel_color = frame.locator("body").evaluate("el => getComputedStyle(el).backgroundColor")
                initial_sort = frame.get_by_label("Sort Projects", exact=True).input_value()
                frame.get_by_label("Filter Projects by status", exact=True).select_option("active")
                frame.get_by_role("checkbox", name="I reviewed this snapshot", exact=True).check()
                meta = panels.panel_metadata(page, "root = Panel")
                panels.wait_panel_values(page, meta, {"filter": "active", "sort": initial_sort, "reviewed": True}, output, [])
                ready("/settings")
                page.get_by_role("button", name="Dark", exact=True).click()
                ready("/chat")
                frame = panels.show_panel(page, 0, output, [])
                expect(frame.get_by_role("table")).to_be_visible(timeout=15000)
                expect(frame.get_by_label("Filter Projects by status", exact=True)).to_have_value("active")
                expect(frame.get_by_role("checkbox", name="I reviewed this snapshot", exact=True)).to_be_checked()
                assert frame.locator("body").evaluate("el => getComputedStyle(el).backgroundColor") != light_panel_color, "Panel did not render the selected dark palette"
                page.set_viewport_size({"width": 390, "height": 560})
                frame.get_by_role("checkbox", name="I reviewed this snapshot", exact=True).scroll_into_view_if_needed()
                layout(page)
                iframe = page.locator('iframe[title="Interactive snapshot"]').element_handle().content_frame()
                assert iframe.evaluate("document.documentElement.scrollWidth <= document.documentElement.clientWidth"), "OpenUI panel has horizontal page overflow"
                assert page.locator(panels.PANEL).first.evaluate("el => el.getBoundingClientRect().right <= window.innerWidth"), "Inline OpenUI panel is wider than the viewport"
                capture("mobile-openui-dark")
                frame.get_by_role("button", name="Open " + project["name"], exact=True).click()
                expect(page).to_have_url(base + "/projects/" + project["id"])
                expect(page.get_by_role("heading", name=project["name"], exact=True)).to_be_visible()
                capture("mobile-project-after-openui-action-dark")
                return {"stateSurvivedThemeAndReopen": True, "projectActionNavigated": True, "mobileInlinePanelFits": True}
            check("production-openui-theme-and-action", openui)

            report["browser"] = browser.version
            report["pageErrors"] = browser_errors
            report["consoleErrors"] = console_errors
            report["httpFailures"] = failed_responses
            check("runtime-health", lambda: {
                "pageErrors": assert_empty(browser_errors),
                "unexpectedConsoleErrors": assert_empty([error for error in console_errors if not error["controlled"]]),
                "unexpectedHttpFailures": assert_empty([error for error in failed_responses if not error["controlled"]]),
            })
            context.tracing.stop(path=str(output / "trace.zip"))
            context.close()
            browser.close()
            browser = None
        report["status"] = "passed" if all(check["passed"] for check in report["checks"].values()) else "failed"
    except (Exception, KeyboardInterrupt) as error:
        report.update(status="failed", error=str(error), traceback=traceback.format_exc())
    finally:
        if browser:
            try:
                browser.close()
            except Exception:
                pass
        if client and client.conn:
            client.conn.close()
        keep_runtime = args.keep_runtime and report["status"] == "passed"
        if not keep_runtime:
            for process in reversed(list(processes.values())):
                panels.stop_process(process)
        if upstream:
            upstream.shutdown()
            upstream.server_close()
        for log in logs:
            log.close()
        if temporary:
            if keep_runtime:
                temporary._finalizer.detach()
            else:
                temporary.cleanup()
        report["cleanup"] = "Rust server, gateway, and disposable home retained; local mock provider stopped" if keep_runtime else "Rust server and Bun gateway stopped; disposable home removed"
        report["finishedAt"] = datetime.now(timezone.utc).isoformat()
        (output / "results.json").write_text(json.dumps(report, indent=2) + "\n")
        print(json.dumps({"status": report["status"], "checks": {name: result["passed"] for name, result in report["checks"].items()}, "evidence": str(output)}, indent=2))
    return 0 if report["status"] == "passed" else 1


def assert_empty(values):
    assert values == [], values
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
