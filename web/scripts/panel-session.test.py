"""Regression checks for the panel smoke fixture's explicit session transport."""
import importlib.util
import json
from pathlib import Path
import subprocess
import unittest

spec = importlib.util.spec_from_file_location("panel_smoke", Path(__file__).with_name("panel-smoke.py"))
panel = importlib.util.module_from_spec(spec)
spec.loader.exec_module(panel)


class PanelSession(unittest.TestCase):
    def test_second_context_gets_only_the_workspace_session(self):
        class Context:
            def storage_state(self):
                return {"cookies": [{"name": "legacy", "value": "not-authority"}], "origins": [
                    {"origin": "http://localhost:5183", "localStorage": [
                        {"name": "rushdino.browser-session", "value": "fixture-session"},
                        {"name": "draft", "value": "not-transferred"},
                    ]},
                    {"origin": "http://localhost:9999", "localStorage": [{"name": "rushdino.browser-session", "value": "foreign"}]},
                ]}
        state = panel.browser_session_storage(Context(), "http://localhost:5183")
        self.assertEqual(state, {"cookies": [], "origins": [{"origin": "http://localhost:5183", "localStorage": [{"name": "rushdino.browser-session", "value": "fixture-session"}]}]})

    def test_probe_auth_is_lexical_same_origin_and_never_installed_in_frames(self):
        source = panel.authenticated_probe("async path => fetch(path)")
        script = """
const assert = require('node:assert/strict');
const vm = require('node:vm');
const seen = [];
const fetch = (input, init) => {seen.push(init); return Promise.resolve(1)};
const window = {fetch}; window.top = window;
const context = {window, URL, Headers, location: new URL('http://localhost:5183/chat'), localStorage: {getItem: () => 'fixture-session'}};
const probe = vm.runInNewContext(SOURCE, context);
(async () => {
  for (const path of ['/api/projects', 'http://localhost:9999/api/projects', '/openui/panel.html']) await probe(path);
  assert.equal(seen[0].headers.get('x-rushdino-session'), 'fixture-session');
  for (const init of seen.slice(1)) assert.equal(init.headers.has('x-rushdino-session'), false);
  for (const init of seen) {assert.equal(init.credentials, 'omit'); assert.equal(init.redirect, 'error')}
  assert.equal(window.fetch, fetch);
  window.top = {};
  assert.throws(() => probe('/api/projects'));
})().catch(error => { console.error(error); process.exitCode = 1 });
""".replace("SOURCE", json.dumps(source))
        subprocess.run(["node", "-e", script], check=True, capture_output=True, text=True)


if __name__ == "__main__":
    unittest.main()
