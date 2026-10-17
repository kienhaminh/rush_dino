"""Verify the shared bundle in Chromium. Requires the local Playwright Python package."""
import argparse
import json
import math
import subprocess
from pathlib import Path
from playwright.sync_api import sync_playwright, expect

parser = argparse.ArgumentParser()
parser.add_argument('--url', default='http://127.0.0.1:4174')
parser.add_argument('--out', default='/tmp/rushdino-openui-web')
args = parser.parse_args()
out = Path(args.out)
out.mkdir(parents=True, exist_ok=True)

with sync_playwright() as p:
    browser = p.chromium.launch(channel='chrome', headless=True)
    page = browser.new_page(viewport={'width': 1280, 'height': 900})
    cdp = browser.new_browser_cdp_session()
    memory = []
    def record_memory(stage):
        processes = cdp.send('SystemInfo.getProcessInfo')['processInfo']
        ids = ','.join(str(process['id']) for process in processes)
        raw = subprocess.check_output(['ps', '-p', ids, '-o', 'pid=,rss=,pcpu=,comm='], text=True)
        memory.append({'stage': stage, 'processInfo': processes, 'ps': raw})
    errors, requests = [], []
    page.on('pageerror', lambda e: errors.append(str(e)))
    page.on('console', lambda m: errors.append({'message': m.text, 'location': m.location}) if m.type == 'error' else None)
    page.on('response', lambda r: errors.append({'status': r.status, 'url': r.url}) if r.status >= 400 else None)
    page.on('request', lambda r: requests.append(r.url))
    page.goto(args.url)
    expect(page).to_have_title('RushDino OpenUI prototype')
    panel = page.frame_locator('iframe').first
    expect(panel.get_by_role('heading', name='Project snapshot')).to_be_visible()
    expect(page.locator('#status')).to_contain_text('Panel ready')
    page.locator('#count').select_option('0')
    expect(page.locator('iframe')).to_have_count(0)
    record_memory('zero-panels')
    page.locator('#count').select_option('1')
    expect(page.locator('#status')).to_contain_text('Panel ready')
    record_memory('one-panel')
    panel.get_by_label('Task filter').select_option('Pending')
    expect(panel.locator('tbody tr')).to_have_count(2)
    panel.get_by_role('checkbox').check()
    panel.get_by_role('button', name='Open sample project').click()
    expect(page.locator('#status')).to_contain_text('Host accepted')
    page.get_by_role('button', name='Remount', exact=True).click()
    expect(panel.get_by_role('checkbox')).to_be_checked()
    expect(panel.get_by_label('Task filter')).to_have_value('Pending')
    page.screenshot(path=str(out / 'desktop.png'))
    page.get_by_role('button', name='Toggle theme').click()
    expect(panel.locator('html')).to_have_class('dark')
    page.locator('#count').select_option('2')
    expect(page.frame_locator('iframe').nth(1).get_by_role('checkbox')).not_to_be_checked()
    page.screenshot(path=str(out / 'two-panels-dark.png'))
    record_memory('two-panels')
    page.locator('#count').select_option('1')
    page.locator('#fixture').select_option('long')
    expect(panel.locator('tbody tr')).to_have_count(200)
    panel.locator('[data-slot=scroll-area-viewport]').click(position={'x': 12, 'y': 12})
    page.keyboard.press('End')
    panel.get_by_role('checkbox').scroll_into_view_if_needed()
    expect(panel.get_by_role('checkbox')).to_be_visible()
    page.locator('#fixture').select_option('invalid')
    expect(panel.get_by_role('alert')).to_contain_text('Text summary')
    page.locator('#fixture').select_option('oversized')
    expect(panel.get_by_role('alert')).to_contain_text('64 KiB')
    page.locator('#fixture').select_option('dashboard')
    expect(panel.get_by_role('checkbox')).to_be_checked()
    # Old/wrong sender cannot inject a host action.
    page.evaluate("window.postMessage({protocolVersion:1,panelId:'panel-0',generationId:'old',eventId:999,type:'openEntity',body:{entityId:'sample-project'}}, '*')")
    expect(page.locator('#status')).not_to_contain_text('Host accepted')
    for _ in range(20):
        page.get_by_role('button', name='Remount', exact=True).click()
        expect(page.locator('#status')).to_contain_text('Panel ready')
        expect(panel.get_by_role('checkbox')).to_be_checked()
    with page.expect_download() as download:
        page.get_by_role('button', name='Export metrics').click()
    download.value.save_as(str(out / 'metrics.json'))
    record_memory('after-20-remounts')
    page.locator('#count').select_option('0')
    expect(page.locator('iframe')).to_have_count(0)
    page.wait_for_timeout(2000)
    record_memory('zero-after')
    page.reload()
    expect(panel.get_by_role('checkbox')).not_to_be_checked()
    expect(panel.get_by_label('Task filter')).to_have_value('All')
    page.set_viewport_size({'width': 390, 'height': 700})
    panel.get_by_role('checkbox').scroll_into_view_if_needed()
    expect(panel.get_by_role('checkbox')).to_be_visible()
    assert page.evaluate('document.documentElement.scrollWidth <= innerWidth')
    page.screenshot(path=str(out / 'mobile.png'))
    assert not errors, errors
    assert all(u.startswith(args.url) or u.startswith('blob:') for u in requests), requests
    metrics = json.loads((out / 'metrics.json').read_text())
    durations = sorted(s['elapsedMs'] for s in metrics['samples'])
    report = {'passed': True, 'browser': browser.version, 'samples': len(durations),
              'parseRenderP50Ms': durations[math.ceil(len(durations)*.5)-1],
              'parseRenderP95Ms': durations[math.ceil(len(durations)*.95)-1],
              'consoleErrors': errors, 'networkRequests': sorted(set(requests)),
              'memory': memory, 'memoryNote': 'RSS snapshots of this Chromium session from CDP process IDs, not private footprint. Baseline follows the first mount.'}
    (out / 'results.json').write_text(json.dumps(report, indent=2))
    print(json.dumps({key: value for key, value in report.items() if key not in ['memory', 'networkRequests']}, indent=2))
    browser.close()
