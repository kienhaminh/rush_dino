"""Render a single local HTML document; the browser never receives file URLs."""
import mimetypes
from pathlib import Path
import sys
from urllib.parse import unquote, urlsplit

try:
    from playwright.sync_api import sync_playwright
except ImportError:
    sys.exit("Install the Python Playwright package and a local Chromium or Chrome browser to render HTML previews.")

origin = "https://preview.invalid"
assets = {".css", ".png", ".jpg", ".jpeg", ".gif", ".webp", ".svg", ".avif", ".ico", ".woff", ".woff2", ".ttf", ".otf"}


def asset_path(url, root):
    parsed = urlsplit(url)
    if parsed.scheme != "https" or parsed.netloc != "preview.invalid":
        return None
    parts = unquote(parsed.path).split("/")
    if any(part.startswith(".") or "\\" in part or "\x00" in part for part in parts if part):
        return None
    path = root
    for part in parts:
        if part:
            path = path / part
            if path.is_symlink():
                return None
    if path.suffix.lower() not in assets or not path.is_file():
        return None
    try:
        path.resolve(strict=True).relative_to(root)
    except (ValueError, OSError):
        return None
    return path


def main():
    source = Path(sys.argv[1])
    root = source.parent.resolve(strict=True)
    profile = sys.argv[2]
    width, height = int(sys.argv[3]), int(sys.argv[4])
    with sync_playwright() as playwright:
        def launch(channel=None):
            return playwright.chromium.launch_persistent_context(
                profile, channel=channel, headless=True, chromium_sandbox=True,
                java_script_enabled=False, service_workers="block",
                viewport={"width": width, "height": height},
                proxy={"server": "http://127.0.0.1:9", "bypass": "<-loopback>"},
                args=["--host-resolver-rules=MAP * ~NOTFOUND"],
            )

        try:
            browser = launch("chrome")
        except Exception:
            browser = launch()
        remaining = 64 * 1024 * 1024

        def serve(route, path, content_type):
            nonlocal remaining
            limit = min(16 * 1024 * 1024, remaining)
            with path.open("rb") as stream:
                body = stream.read(limit + 1)
            if len(body) > limit:
                route.abort()
                return
            remaining -= len(body)
            route.fulfill(status=200, content_type=content_type, body=body)

        try:
            def route_request(route):
                request = route.request
                if request.url == origin + "/__document__" and request.is_navigation_request() and request.frame == page.main_frame:
                    serve(route, source, "text/html; charset=utf-8")
                    return
                path = asset_path(request.url, root)
                if path is not None and not request.is_navigation_request():
                    serve(route, path, mimetypes.guess_type(path.name)[0] or "application/octet-stream")
                else:
                    route.abort()

            browser.route("**/*", route_request)
            page = browser.pages[0] if browser.pages else browser.new_page()
            page.goto(origin + "/__document__", wait_until="load", timeout=15000)
            sys.stdout.buffer.write(page.screenshot(type="png", animations="disabled", timeout=10000))
        finally:
            browser.close()


if __name__ == "__main__":
    try:
        main()
    except Exception as error:
        sys.exit("Could not render with sandboxed Chromium or Chrome. Install Playwright and a compatible local browser; check that the browser sandbox is available. " + str(error)[:600])
