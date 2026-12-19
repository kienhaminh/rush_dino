// Regenerate only the portrait layers of the Rive project from the layered SVGs.
// CLI 1.14.1 emits one wrapper group and hoists clip paths to the artboard root.
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('.', import.meta.url));
const read = (path) => readFileSync(join(root, path), 'utf8');
const { species } = JSON.parse(read('character.json'));
const scene = read('motion/art.rml');
const start = scene.indexOf('        <Node name="' + species[0].slug + '"');
const end = scene.indexOf('        <Shape name="Proof background"');
if (start < 0 || end < start) throw new Error('Cannot locate portrait layers');
const temp = mkdtempSync(join(tmpdir(), 'rushdino-import-'));

function importHead({ slug }, index) {
  const source = join(root, 'vector', slug + '.svg');
  const out = join(temp, slug + '.rml');
  execFileSync('rive', ['svg', source, '--out=' + out, '--quiet']);
  const masks = new Map();
  const imported = readFileSync(out, 'utf8').replace(
    /^        <Node name="clip-.*?" id="(0:\d+)">\n[\s\S]*?^        <\/Node>\n/gm,
    (block, id) => {
      masks.set(id, block);
      return '';
    },
  );
  const first = imported.indexOf('            <Node name="' + slug + '">');
  const last = imported.lastIndexOf('        </Node>\n    </Artboard>');
  if (first < 0 || last <= first) throw new Error('Unexpected SVG wrapper in ' + slug);
  // Put each clip into the group that moves with it. Reserve ID namespaces
  // 0 and 1 for the artboard and data model. Each head gets a separate one.
  const tree = imported.slice(first, last)
    .replace(/^( +)<ClippingShape sourceId="(0:\d+)".*?\/>/gm, (block, indent, id) => {
      if (!masks.has(id)) throw new Error('Missing or reused mask in ' + slug);
      const mask = masks.get(id);
      masks.delete(id);
      return mask.replace(/^        /gm, indent) + block;
    })
    .replace(/^    /gm, '')
    .replace(/(<Node name="(?!Group|clip-)[^"]+")>/g, '$1 exportName="true">')
    .replace(/"0:(\d+)"/g, '"' + (index + 2) + ':$1"');
  if (masks.size || /<Image/.test(tree)) throw new Error('Check masks and fills in ' + slug);
  for (const part of ['eyeL', 'eyeR', 'lookL', 'lookR', 'browL', 'browR', 'jaw', 'smile', 'bill']) {
    if (!tree.includes('name="' + slug + '-' + part + '"')) throw new Error(slug + ' missing ' + part);
  }
  return tree;
}

try {
  const updated = scene.slice(0, start) + species.map(importHead).join('') + scene.slice(end);
  if (process.argv.includes('--check')) {
    if (updated !== scene) throw new Error('Rive art differs from the SVG sources');
  } else {
    writeFileSync(join(root, 'motion/art.rml'), updated);
  }
} finally {
  rmSync(temp, { recursive: true, force: true });
}
