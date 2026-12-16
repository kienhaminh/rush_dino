// Regenerate the review reel from the Rive artboard with a deterministic 60 Hz clock.
import { execFileSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const titles = ['Nghỉ', 'Suy nghĩ', 'Đọc', 'Viết', 'Chờ', 'Gặp trở ngại', 'Hoàn thành', 'Chào', 'Tập trung'];
const timeline = [[0, 80], [1, 118], [2, 107], [3, 110], [8, 96], [4, 86], [5, 91], [6, 114], [7, 104], [0, 54]];
const fps = 60;
const output = resolve(process.argv[2] || 'RushDino-Rive.mp4');
const project = fileURLToPath(new URL('./motion', import.meta.url));
const temp = mkdtempSync(join(tmpdir(), 'rushdino-preview-'));
const commands = ['data background=FFF6F7FE'];
const font = process.env.RUSHDINO_FONT || '/System/Library/Fonts/Supplemental/Arial Bold.ttf';
function title(text, x, y, size, color) {
  return `drawtext=fontfile='${font}':text='${text}':x=${x}:y=${y}:fontsize=${size}:fontcolor=0x${color}`;
}
const filters = [
  'pad=960:1050:0:90:color=0xF6F7FE',
  title('RushDino', 44, 34, 31, '262742'),
  title('RIVE   /   16 LOÀI', 220, 41, 17, '666B88'),
  'drawbox=x=0:y=86:w=iw:h=2:c=0xE2E6F3:t=fill',
];
let frame = 0;
for (const [state, count] of timeline) {
  commands.push('data state=' + state);
  const label = title(titles[state], 'w-text_w-44', 36, 28, '4B54CD');
  filters.push(label + `:enable='between(n,${frame},${frame + count - 1})'`);
  for (let i = 0; i < count; i++) {
    // Mid-stream data changes already advance one tick in CLI 1.14.1.
    if (frame === 0 || i > 0) commands.push('advance 1');
    commands.push('screenshot ' + join(temp, String(frame++).padStart(4, '0') + '.png'));
  }
}
const script = join(temp, 'replay.txt');
try {
  writeFileSync(script, [...commands, 'quit', ''].join('\n'));
  execFileSync('rive', [project, '--viewport=960x960', '--fit=contain', '--commands=' + script], {stdio: 'inherit'});
  execFileSync('ffmpeg', [
    '-loglevel', 'error', '-y', '-framerate', String(fps), '-i', join(temp, '%04d.png'),
    '-vf', filters.join(','), '-frames:v', String(frame), '-r', String(fps),
    '-c:v', 'libx264', '-profile:v', 'high', '-pix_fmt', 'yuv420p', '-preset', 'fast',
    '-crf', '15', '-movflags', '+faststart', output,
  ], {stdio: 'inherit'});
} finally {
  rmSync(temp, {recursive: true, force: true});
}
