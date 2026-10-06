#!/usr/bin/env python3
"""Render docs/brand/preview.html from docs/brand/tokens.json and fail on contrast misses."""
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TOKENS = json.loads((ROOT / "docs/brand/tokens.json").read_text())
OUT = ROOT / "docs/brand/preview.html"
MODES = ("dark", "light")

PAIRS = [
    ("text", "canvas", 15.0),
    ("text", "fill", 12.0),
    ("text", "selection", 12.0),
    ("text", "accentSurface", 12.0),
    ("text", "surface", 15.0),
    ("text", "surfaceSunken", 15.0),
    ("textMuted", "canvas", 7.0),
    ("textMuted", "surface", 7.0),
    ("textMuted", "fill", 5.5),
    ("textMuted", "selection", 5.5),
    ("textMuted", "chrome", 5.5),
    ("textMuted", "accentSurface", 5.5),
    ("textSubtle", "canvas", 4.5),
    ("textSubtle", "surface", 4.5),
    ("textSubtle", "fill", 3.5),
    ("textSubtle", "selection", 3.5),
    ("accentText", "surface", 5.5),
    ("accentText", "accentSurface", 5.5),
    ("onAccent", "accent", 4.5),
    ("onAccent", "accentHover", 4.5),
    ("accent", "canvas", 3.0),
    ("accent", "attentionSurface", 3.0),
    ("onAttention", "attention", 4.5),
    ("attentionFill", "canvas", 3.0),
    ("attention", "surface", 5.5),
    ("attention", "attentionSurface", 5.5),
    ("success", "surface", 5.5),
    ("danger", "surface", 5.5),
    ("danger", "dangerSurface", 5.5),
    ("syntaxKeyword", "surfaceSunken", 5.5),
    ("syntaxString", "surfaceSunken", 5.5),
    ("syntaxNumber", "surfaceSunken", 5.5),
    ("borderStrong", "surface", 1.3),
    ("icon", "surface", 3.0),
    ("successFill", "canvas", 3.0),
    ("textMuted", "surfaceSunken", 3.0),
]
SERIES_MIN = 3.0


def resolve(ref):
    if ref.startswith("#"):
        return ref
    ramp, step = ref.split(".")
    return TOKENS["ramps"][ramp][step]


def semantic(mode, native=False):
    """Brand and web tokens; with `native`, the macOS app's overrides on top."""
    tokens = {k: resolve(v[mode]) for k, v in TOKENS["semantic"].items()}
    if native:
        tokens.update({k: resolve(v[mode]) for k, v in TOKENS["nativeSemantic"].items()})
    return tokens


def luminance(hex_color):
    def channel(c):
        c = c / 255
        return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4

    r, g, b = (int(hex_color[i : i + 2], 16) for i in (1, 3, 5))
    return 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b)


def contrast(a, b):
    la, lb = sorted((luminance(a), luminance(b)), reverse=True)
    return (la + 0.05) / (lb + 0.05)


def css_vars(mode, native=False):
    return "".join(f"--{k}:{v};" for k, v in semantic(mode, native).items())


def ramp_html():
    rows = []
    for name, steps in TOKENS["ramps"].items():
        cells = "".join(
            f'<div class="sw" style="background:{hx}"><span style="color:{"#000" if luminance(hx) > 0.3 else "#fff"}">{step}<br>{hx}</span></div>'
            for step, hx in steps.items()
        )
        rows.append(f'<div class="ramp"><div class="rname">{name}</div><div class="cells">{cells}</div></div>')
    return "".join(rows)


def contrast_rows():
    rows, failures = [], []
    for native in (False, True):
        palette = "macOS" if native else "brand"
        for fg, bg, target in PAIRS:
            cells = []
            if bg not in semantic(MODES[0], native):
                continue
            for mode in MODES:
                s = semantic(mode, native)
                ratio = contrast(s[fg], s[bg])
                ok = ratio >= target
                if not ok:
                    failures.append(f"{palette} {mode}: {fg} on {bg} = {ratio:.2f} < {target}")
                cells.append(
                    f'<td><span class="chip" style="background:{s[bg]};color:{s[fg]}">Aa</span> '
                    f'{ratio:.2f} {"✓" if ok else "✗"}</td>'
                )
            rows.append(
                f"<tr><td>{palette}</td><td><code>{fg}</code> / <code>{bg}</code></td><td>{target}</td>{''.join(cells)}</tr>"
            )
        for mode in MODES:
            surface = semantic(mode, native)["surface"]
            for ref in TOKENS["series"][mode]:
                ratio = contrast(resolve(ref), surface)
                if ratio < SERIES_MIN:
                    failures.append(f"{palette} {mode}: series {ref} on surface = {ratio:.2f} < {SERIES_MIN}")
    return "".join(rows), failures


def series_html(mode):
    return "".join(
        f'<span class="dot" style="background:{resolve(r)}"></span>' for r in TOKENS["series"][mode]
    )


def specimen(mode, native=False):
    t = TOKENS["type"]
    return f"""
<section class="mode" style="{css_vars(mode, native)}">
  <div class="eyebrow">{"macOS " if native else ""}{mode} mode</div>
  <div class="row">
    <div>
      <div style="font:700 {t['display']['size']}px var(--display)">RushDino</div>
      <div style="font:600 {t['title']['size']}px var(--display)">Your agent team, on your machine</div>
      <p style="font-size:{t['body']['size']}px">Delegated work you can trust. Every tool call is traced, every risky step waits for you.</p>
      <p class="muted" style="font-size:{t['secondary']['size']}px">Secondary text for context and hints.</p>
      <div class="meta">run_01J9Z · 12.4k tokens · 00:42</div>
    </div>
  </div>
  <div class="row wrap">
    <button class="btn primary">Approve</button>
    <button class="btn">Reject</button>
    <button class="btn ghost">View trace</button>
    <span class="badge acc">Running</span>
    <span class="badge ok">Done</span>
    <span class="badge att">Awaiting approval</span>
    <span class="badge err">Failed</span>
  </div>
  <div class="card gate">
    <div class="eyebrow" style="color:var(--attention)">Tool request · needs approval</div>
    <div><code>exec.process</code> wants to run <code>cargo test --workspace</code> in <code>~/Code/RushDino</code></div>
    <div class="row"><button class="btn primary">Approve once</button><button class="btn">Deny</button></div>
  </div>
  <div class="card">
    <div class="eyebrow">Workflow · 3 of 5 steps</div>
    <div class="step"><span class="dot" style="background:var(--success)"></span>Read the failing test</div>
    <div class="step"><span class="dot live" style="background:var(--accent)"></span>Patch the parser</div>
    <div class="step muted"><span class="dot" style="background:var(--borderStrong)"></span>Run the CI gate</div>
  </div>
  <pre class="card code" style="background:var(--surfaceSunken)"><span style="color:var(--syntaxKeyword)">fn</span> main() {{ <span style="color:var(--textMuted)">// retry</span>
    run(<span style="color:var(--syntaxString)">"cargo test"</span>, <span style="color:var(--syntaxNumber)">3</span>);
}}</pre>
  <div class="card err-card"><div><span style="color:var(--danger)">Provider returned 429.</span> Retrying in 8s.</div></div>
  <div class="row"><span class="muted">Chart series</span>{series_html(mode)}</div>
</section>"""


def main():
    rows, failures = contrast_rows()
    html = f"""<!doctype html><html><head><meta charset="utf-8"><title>RushDino brand preview</title>
<style>
:root{{--display:-apple-system,"SF Pro Display","Inter",system-ui,sans-serif}}
*{{box-sizing:border-box}}
body{{margin:0;font:15px/1.5 -apple-system,"SF Pro Text","Inter",system-ui,sans-serif;background:#17181C;color:#F9FAFE}}
header{{padding:32px 40px 8px}} h1{{font:700 32px var(--display);margin:0}} h2{{font:600 20px var(--display);margin:32px 40px 12px}}
.ramps{{padding:0 40px}} .ramp{{display:flex;align-items:center;gap:12px;margin:6px 0}} .rname{{width:60px;font:600 12px ui-monospace,monospace}}
.cells{{display:flex;flex-wrap:wrap}} .sw{{width:78px;height:52px;display:flex;align-items:flex-end;padding:4px}} .sw span{{font:10px/1.2 ui-monospace,monospace}}
.modes{{display:grid;grid-template-columns:1fr 1fr}}
.mode{{min-width:0;background:var(--canvas);color:var(--text);padding:32px 40px;display:flex;flex-direction:column;gap:16px}}
.row{{display:flex;gap:12px;align-items:center}} .wrap{{flex-wrap:wrap}}
.muted{{color:var(--textMuted)}} .meta{{font:11px ui-monospace,"SF Mono","JetBrains Mono",monospace;color:var(--textMuted)}}
.eyebrow{{font:600 11px ui-monospace,"SF Mono",monospace;letter-spacing:.08em;text-transform:uppercase;color:var(--textMuted)}}
.card{{background:var(--surface);border:1px solid var(--border);border-radius:12px;padding:14px 16px;display:flex;flex-direction:column;gap:8px;}}
.gate{{background:var(--attentionSurface);border-color:color-mix(in srgb,var(--attention) 45%,transparent)}}
.err-card{{background:var(--dangerSurface);border-color:color-mix(in srgb,var(--danger) 40%,transparent);flex-direction:row}}
.btn{{font:600 13px system-ui;border-radius:8px;padding:7px 14px;border:1px solid var(--borderStrong);background:var(--surfaceRaised);color:var(--text)}}
.btn.primary{{background:var(--accent);color:var(--onAccent);border-color:transparent;}}
.btn.ghost{{background:transparent;border-color:transparent;color:var(--accentText)}}
.badge{{font:600 11px system-ui;border-radius:999px;padding:3px 10px}}
.acc{{background:var(--accentSurface);color:var(--accentText)}} .ok{{color:var(--success);border:1px solid currentColor}}
.att{{background:var(--attentionSurface);color:var(--attention)}} .err{{background:var(--dangerSurface);color:var(--danger)}}
.dot{{display:inline-block;width:10px;height:10px;border-radius:50%;margin-right:8px}} .live{{box-shadow:0 0 0 4px color-mix(in srgb,var(--accent) 25%,transparent)}}
.step{{display:flex;align-items:center}} .code{{margin:0;font:12px/1.6 ui-monospace,"SF Mono","JetBrains Mono",monospace;color:var(--text)}}
table{{margin:0 40px 40px;border-collapse:collapse;font-size:13px}} td,th{{padding:6px 14px;border-bottom:1px solid #2A2B2F;text-align:left}}
.chip{{display:inline-block;padding:2px 8px;border-radius:4px;font-weight:600}}
</style></head><body>
<header><h1>RushDino brand preview</h1><p class="meta">Generated by scripts/brand-preview.py from docs/brand/tokens.json</p></header>
<h2>Ramps</h2><div class="ramps">{ramp_html()}</div>
<h2>Semantic tokens in use</h2><div class="modes">{specimen("dark")}{specimen("light")}</div>
<h2>macOS app palette</h2><div class="modes">{specimen("dark", True)}{specimen("light", True)}</div>
<h2>Contrast (WCAG 2.x)</h2>
<table><tr><th>Palette</th><th>Pair</th><th>Target</th><th>Dark</th><th>Light</th></tr>{rows}</table>
</body></html>"""
    OUT.write_text(html)
    print(f"wrote {OUT.relative_to(ROOT)}")
    for f in failures:
        print("FAIL", f)
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()
