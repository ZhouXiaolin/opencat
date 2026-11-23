import { spawn, spawnSync } from 'node:child_process';
import { mkdtempSync, mkdirSync, writeFileSync, copyFileSync, rmSync, statSync, existsSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const arg = (name, def) => {
  const i = process.argv.indexOf(`--${name}`);
  return i >= 0 && process.argv[i + 1] ? process.argv[i + 1] : def;
};

const ROOT = resolve(import.meta.dirname, '..');
const DIST = join(ROOT, 'examples', 'atlantis', 'dist', 'index.html');
const OUT = resolve(arg('out', join(ROOT, 'out', 'atlantis')));
const FRAMES = +arg('frames', 192);
const FPS = +arg('fps', 24);
const WD_S = +arg('timeout', 1500);
const CHROME = arg('chrome', '/usr/bin/google-chrome');
const PORT = 19200 + Math.floor(Math.random() * 1000);

const log = [];
const say = (m) => { console.log(m); log.push(`${new Date().toISOString()} ${m}`); };

const framesDir = join(OUT, 'frames');
const samplesDir = join(OUT, 'samples');
mkdirSync(framesDir, { recursive: true });
mkdirSync(samplesDir, { recursive: true });

const userData = mkdtempSync(join(tmpdir(), 'atlantis-swgl-'));
let chrome = null;
let cleaning = false;

const cleanup = (code) => {
  if (cleaning) return;
  cleaning = true;
  try {
    if (chrome && chrome.exitCode === null && !chrome.killed) {
      chrome.kill('SIGTERM');
      const t0 = Date.now();
      while (chrome.exitCode === null && Date.now() - t0 < 5000) Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 100);
      if (chrome.exitCode === null) chrome.kill('SIGKILL');
    }
  } catch {}
  try { rmSync(userData, { recursive: true, force: true }); } catch {}
  process.exit(code);
};

const watchdog = setTimeout(() => {
  say(`WATCHDOG timeout after ${WD_S}s`);
  writeFileSync(join(OUT, 'swgl-ref.log'), log.join('\n') + '\n');
  cleanup(1);
}, WD_S * 1000);
process.on('SIGINT', () => { say('interrupted'); cleanup(130); });
process.on('SIGTERM', () => { say('terminated'); cleanup(143); });

class CDP {
  constructor(url) {
    this.nextId = 1;
    this.pending = new Map();
    this.onEvent = null;
    this.ws = new WebSocket(url);
    this.ws.addEventListener('message', (ev) => {
      const msg = JSON.parse(ev.data);
      if (msg.id && this.pending.has(msg.id)) {
        const { resolve, reject } = this.pending.get(msg.id);
        this.pending.delete(msg.id);
        if (msg.error) reject(new Error(`${msg.error.message} ${msg.error.data || ''}`));
        else resolve(msg.result);
      } else if (this.onEvent) this.onEvent(msg);
    });
  }
  open() {
    return new Promise((resolve, reject) => {
      this.ws.addEventListener('open', resolve, { once: true });
      this.ws.addEventListener('error', () => reject(new Error('ws error')), { once: true });
    });
  }
  send(method, params = {}, awaitPromise = false) {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      setTimeout(() => { if (this.pending.has(id)) { this.pending.delete(id); reject(new Error(`cdp timeout: ${method}`)); } }, 120000);
      this.ws.send(JSON.stringify({ id, method, params }));
    });
  }
  async evalExpr(expr, awaitPromise = false) {
    const r = await this.send('Runtime.evaluate', { expression: expr, returnByValue: true, awaitPromise }, awaitPromise);
    if (r.exceptionDetails) throw new Error(`page eval failed: ${r.exceptionDetails.exception?.description || r.exceptionDetails.text}`);
    return r.result.value;
  }
}

const t0 = Date.now();
say(`chrome: ${CHROME} port ${PORT} frames ${FRAMES} fps ${FPS}`);
chrome = spawn(CHROME, [
  `--remote-debugging-port=${PORT}`,
  `--user-data-dir=${userData}`,
  '--headless=new',
  '--no-sandbox',
  '--disable-dev-shm-usage',
  '--enable-unsafe-webgpu',
  '--enable-unsafe-swiftshader',
  '--use-gl=angle',
  '--use-angle=vulkan',
  '--enable-features=Vulkan',
  '--use-vulkan=native',
  '--use-webgpu-adapter=swiftshader',
  '--force-device-scale-factor=1',
  '--window-size=1280,720',
  'about:blank',
], { stdio: ['ignore', 'ignore', 'pipe'] });
let chromeErr = '';
chrome.stderr.on('data', (d) => { chromeErr += d.toString(); if (chromeErr.length > 20000) chromeErr = chromeErr.slice(-10000); });
chrome.on('exit', (code, sig) => { if (!cleaning) { say(`chrome exited early code=${code} sig=${sig}`); writeFileSync(join(OUT, 'swgl-ref.log'), log.join('\n') + '\n'); cleanup(1); } });

let page = null;
for (let i = 0; i < 150; i++) {
  try {
    const r = await fetch(`http://127.0.0.1:${PORT}/json/list`);
    if (r.ok) {
      const list = await r.json();
      page = list.find((t) => t.type === 'page');
      if (page) break;
    }
  } catch {}
  await new Promise((r) => setTimeout(r, 200));
}
if (!page) { say('devtools endpoint never appeared'); cleanup(1); }

const cdp = new CDP(page.webSocketDebuggerUrl);
await cdp.open();
await cdp.send('Page.enable');
await cdp.send('Runtime.enable');
const consoleTail = [];
cdp.onEvent = (msg) => {
  if (msg.method === 'Runtime.consoleAPICalled' && ['error', 'warning'].includes(msg.params.type)) {
    const text = msg.params.args.map((a) => a.value ?? a.description ?? '').join(' ');
    consoleTail.push(`[${msg.params.type}] ${text}`);
    if (consoleTail.length > 60) consoleTail.shift();
  } else if (msg.method === 'Runtime.exceptionThrown') {
    consoleTail.push(`[exception] ${msg.params.exceptionDetails.exception?.description || msg.params.exceptionDetails.text}`);
    if (consoleTail.length > 60) consoleTail.shift();
  }
};

say(`navigating ${DIST}`);
await cdp.send('Page.navigate', { url: pathToFileURL(DIST).href });
let loaded = false;
cdp.onEvent = ((base) => (msg) => {
  if (msg.method === 'Page.loadEventFired') loaded = true;
  base(msg);
})(cdp.onEvent);
for (let i = 0; i < 300 && !loaded; i++) await new Promise((r) => setTimeout(r, 100));

let ready = false, err = null;
for (let i = 0; i < 1200; i++) {
  const st = await cdp.evalExpr(`JSON.stringify({ ready: !!(window.__hf && typeof window.__hf.seek === 'function' && window.__hf.duration > 0), err: window.__err || null })`).catch((e) => JSON.stringify({ ready: false, err: e.message }));
  const v = JSON.parse(st);
  if (v.err) { err = v.err; break; }
  if (v.ready) { ready = true; break; }
  await new Promise((r) => setTimeout(r, 250));
}
if (err) { say(`page failed to start: ${err}`); say(consoleTail.join('\n')); writeFileSync(join(OUT, 'swgl-ref.log'), log.join('\n') + '\n'); cleanup(1); }
if (!ready) { say('page never became ready'); writeFileSync(join(OUT, 'swgl-ref.log'), log.join('\n') + '\n'); cleanup(1); }
const initS = (Date.now() - t0) / 1000;
say(`ready after ${initS.toFixed(1)}s`);

const info = await cdp.evalExpr('window.__info || ""');
say(`adapter: ${info}`);

const grabExpr = (k) => `(async()=>{const f=window.__hf.seek(${k}/${FPS});await window.__hfWaitForSeekCompletion();const d=document.getElementById('c').toDataURL('image/png');return {f,d};})()`;
let slowest = 0, slowestK = -1, sumMs = 0;
for (let k = 0; k < FRAMES; k++) {
  const fs = Date.now();
  const { f, d } = await cdp.evalExpr(grabExpr(k), true);
  if (typeof d !== 'string' || !d.startsWith('data:image/png;base64,')) {
    say(`frame ${k}: bad dataURL`);
    writeFileSync(join(OUT, 'swgl-ref.log'), log.join('\n') + '\n');
    cleanup(1);
  }
  const png = Buffer.from(d.slice(d.indexOf(',') + 1), 'base64');
  const name = `frame_${String(k).padStart(4, '0')}.png`;
  writeFileSync(join(framesDir, name), png);
  const ms = Date.now() - fs;
  sumMs += ms;
  if (ms > slowest) { slowest = ms; slowestK = k; }
  say(`frame ${k} t=${(k / FPS).toFixed(4)}s ${ms}ms png=${png.length}B total=${((Date.now() - t0) / 1000).toFixed(1)}s`);
}

for (const k of [0, Math.floor(FRAMES / 2), FRAMES - 1]) {
  const name = `frame_${String(k).padStart(4, '0')}.png`;
  copyFileSync(join(framesDir, name), join(samplesDir, name));
}
say(`samples copied: frame_0000, frame_${String(Math.floor(FRAMES / 2)).padStart(4, '0')}, frame_${String(FRAMES - 1).padStart(4, '0')}`);

const grabS = (Date.now() - t0) / 1000;
say(`all ${FRAMES} frames in ${grabS.toFixed(1)}s (avg ${(sumMs / FRAMES).toFixed(0)}ms, slowest frame ${slowestK} at ${slowest}ms)`);

const mp4 = join(OUT, 'atlantis-swgl.mp4');
const ff = spawnSync('ffmpeg', ['-y', '-framerate', String(FPS), '-i', join(framesDir, 'frame_%04d.png'), '-c:v', 'libx264', '-pix_fmt', 'yuv420p', mp4], { encoding: 'utf8' });
log.push(`ffmpeg status=${ff.status}`);
if (ff.stderr) log.push(ff.stderr.split('\n').filter((l) => l.includes('frame=') || l.includes('video:') || l.includes('Stream')).join('\n'));
if (ff.status !== 0 || !existsSync(mp4) || statSync(mp4).size === 0) { say('ffmpeg failed'); writeFileSync(join(OUT, 'swgl-ref.log'), log.join('\n') + '\n'); cleanup(1); }
say(`mp4 written: ${mp4} ${statSync(mp4).size}B`);

log.push(`chrome stderr tail:\n${chromeErr.slice(-4000)}`);
if (consoleTail.length) log.push(`page console tail:\n${consoleTail.join('\n')}`);
log.push(`total wall time ${((Date.now() - t0) / 1000).toFixed(1)}s`);
writeFileSync(join(OUT, 'swgl-ref.log'), log.join('\n') + '\n');
say(`log written: ${join(OUT, 'swgl-ref.log')}`);

clearTimeout(watchdog);
cleanup(0);
