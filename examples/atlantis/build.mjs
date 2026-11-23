import { readFileSync, writeFileSync, mkdirSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const FILES = ['math.js', 'quality.js', 'layout.js', 'sh_base.js', 'sh_scene.js', 'sh_light.js', 'sh_fx.js', 'meshes.js', 'plants.js', 'city.js', 'world.js', 'collide.js', 'main.js', 'music.js'];
const js = FILES.map((f) => readFileSync(join(here, 'src', f), 'utf8')).join('\n');
const tpl = readFileSync(join(here, 'src', 'template.html'), 'utf8');
const wrap = (body) => `(async()=>{${body}\n})().catch(e=>{console.error(e);window.__err=e.message;document.body.className='l e';document.getElementById('s').textContent=(e.cause?'':'Failed to start: ')+e.message});`;
const html = tpl.replace('/*SCRIPT*/', () => wrap(js));
mkdirSync(join(here, 'dist'), { recursive: true });
writeFileSync(join(here, 'dist', 'index.html'), html);
writeFileSync(join(here, 'index.html'), html);
console.log(`index.html + dist/index.html: ${Buffer.byteLength(html)} bytes`);
