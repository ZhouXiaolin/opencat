import { OMP_TA_KINDS, OMP_TA_SIZE } from '../generated/omp-schema.generated';


type OcBundleInst = {
  __ocHeader: () => number[];
  __ocRow: (rowVal: number) => Float64Array;
  __ocSetCaps: (...caps: unknown[]) => void;
  __ocNext: () => number;
  __ocSetPrng: (buf: Float64Array) => void;
  capsKey?: string;
  engaged?: boolean;
};

const TA_KINDS = OMP_TA_KINDS;
const TA_SIZE = OMP_TA_SIZE;

const OMP_WORKER_TA_DECL = `const TA_KINDS = [${OMP_TA_KINDS.map((c) => c.name).join(',')}]; const TA_SIZE = [${OMP_TA_SIZE.join(',')}];`;

const bundles = new Map<string, OcBundleInst>();

function rebuildShared(
  v: unknown,
  bytes: Uint8Array[],
  kinds: number[],
): unknown {
  if (typeof v !== 'object' || v === null) return v;
  const d = (v as Record<string, unknown>).__ocOmpShared;
  if (d !== undefined) {
    const { slot, len } = d as { slot: number; len: number };
    const kind = kinds[slot];
    const buf = bytes[slot];
    if (buf.length !== len * TA_SIZE[kind]) {
      throw new Error('shared: byte size mismatch');
    }
    return new TA_KINDS[kind](buf.buffer as ArrayBufferLike, buf.byteOffset, len);
  }
  if (Array.isArray(v)) return v.map((m) => rebuildShared(m, bytes, kinds));
  const src = v as Record<string, unknown>;
  const out: Record<string, unknown> = {};
  for (const k of Object.keys(src)) {
    out[k] = rebuildShared(src[k], bytes, kinds);
  }
  return out;
}

function ensureCaps(
  inst: OcBundleInst,
  argsJson: string,
  bytes: Uint8Array[],
  kinds: number[],
): void {
  if (inst.capsKey === argsJson) return;
  const parsed = JSON.parse(argsJson) as unknown[];
  const args = parsed.map((a) => rebuildShared(a, bytes, kinds));
  inst.__ocSetCaps(...args);
  inst.capsKey = argsJson;
}

type WorkerPool = {
  bundleKey: string;
  threads: number;
  workers: Worker[];
  sab: SharedArrayBuffer;
  board: Int32Array;
  prng: Float64Array;
  ys: Float64Array;
  results: Float64Array;
  textU8: Uint8Array;
  bytesU8: Uint8Array;
  textOff: number;
  bytesOff: number;
  prngCap: number;
  nCap: number;
  rowStride: number;
  textCap: number;
  bytesCap: number;
  phase: number;
  ready: number;
  announced?: boolean;
};

function capsBudget(
  argsJson: string,
  bytes: Uint8Array[],
  kinds: number[],
): { textNeed: number; bytesNeed: number } {
  const enc = capsEnc();
  const utf8 = enc.encode(argsJson);
  const textNeed = 8 + kinds.length + utf8.length;
  const align8 = (x: number) => (x + 7) & ~7;
  let bytesNeed = align8(4 * (bytes.length + 1));
  for (const b of bytes) bytesNeed += align8(b.length);
  return { textNeed: align8(textNeed * 2 + 65536), bytesNeed: align8(bytesNeed * 2 + 65536) };
}

let _capsEnc: TextEncoder | null = null;
function capsEnc(): TextEncoder {
  if (!_capsEnc) _capsEnc = new TextEncoder();
  return _capsEnc;
}

function writeCaps(
  p: WorkerPool,
  argsJson: string,
  bytes: Uint8Array[],
  kinds: number[],
): boolean {
  const utf8 = capsEnc().encode(argsJson);
  const textLen = 8 + kinds.length + utf8.length;
  const align8 = (x: number) => (x + 7) & ~7;
  let bytesLen = align8(4 * (bytes.length + 1));
  for (const b of bytes) bytesLen += align8(b.length);
  if (textLen > p.textCap || bytesLen > p.bytesCap) return false;
  const tHead = new Uint32Array(p.sab, p.textOff, 2);
  tHead[0] = kinds.length;
  tHead[1] = utf8.length;
  p.textU8.set(kinds, 8);
  p.textU8.set(utf8, 8 + kinds.length);
  const bHead = new Uint32Array(p.sab, p.bytesOff, bytes.length + 1);
  bHead[0] = bytes.length;
  let off = align8((bytes.length + 1) * 4);
  for (let i = 0; i < bytes.length; i++) {
    bHead[i + 1] = bytes[i].length;
    p.bytesU8.set(bytes[i], off);
    off = align8(off + bytes[i].length);
  }
  return true;
}

function workerBootstrap(): string {
  return `
try { self.postMessage({ type: 'boot' }); } catch (e) { self.postMessage({ type: 'fail', msg: 'boot: ' + e }); }
self.onmessageerror = () => { self.postMessage({ type: 'fail', msg: 'messageerror' }); };
self.onmessage = (e) => {
  const m = e.data;
  if (!m || m.type !== 'init') return;
  try {
    ${OMP_WORKER_TA_DECL}
    function rebuild(v, bytes, kinds) {
      if (typeof v !== 'object' || v === null) return v;
      const d = v.__ocOmpShared;
      if (d !== undefined) {
        const kind = kinds[d.slot];
        const buf = bytes[d.slot];
        if (buf.length !== d.len * TA_SIZE[kind]) throw new Error('shared: byte size mismatch');
        return new TA_KINDS[kind](buf.buffer, buf.byteOffset, d.len);
      }
      if (Array.isArray(v)) return v.map((x) => rebuild(x, bytes, kinds));
      const out = {};
      for (const k of Object.keys(v)) out[k] = rebuild(v[k], bytes, kinds);
      return out;
    }
    const inst = new Function('return ' + m.src + '\\n//# sourceURL=oc-ompw-' + m.key)();
    const board = new Int32Array(m.sab, 0, 16);
    const textU8 = new Uint8Array(m.sab, m.textOff, m.textCap);
    const bytesU8 = new Uint8Array(m.sab, m.bytesOff, m.bytesCap);
    const prng = new Float64Array(m.sab, m.prngOff, m.prngCap);
    const ys = new Float64Array(m.sab, m.ysOff, m.nCap);
    const results = new Float64Array(m.sab, m.resOff, m.nCap * m.rowStride);
    const dec = new TextDecoder();
    const a8 = (x) => (x + 7) & ~7;
    let capsSeq = 0;
    function loadCaps() {
      const t = new Uint32Array(m.sab, m.textOff, 2);
      const kindsLen = t[0], argsLen = t[1];
      const kinds = Array.from(textU8.subarray(8, 8 + kindsLen));
      // TextDecoder.decode 拒绝 SAB 视图（"must not be shared"）——slice
      // 拷出独立 ArrayBuffer 副本再解码。
      const argsText = dec.decode(textU8.subarray(8 + kindsLen, 8 + kindsLen + argsLen).slice());
      const nBytes = new Uint32Array(m.sab, m.bytesOff, 1)[0];
      const head = new Uint32Array(m.sab, m.bytesOff, nBytes + 1);
      const bytes = [];
      let off = a8((nBytes + 1) * 4);
      for (let i = 0; i < nBytes; i++) { bytes.push(bytesU8.subarray(off, off + head[i + 1])); off = a8(off + head[i + 1]); }
      inst.__ocSetCaps(...JSON.parse(argsText).map((a) => rebuild(a, bytes, kinds)));
      capsSeq = Atomics.load(board, 8);
    }
    let seen = Atomics.load(board, 0);
    // 就绪标记走 SAB（board[7]）：worker→main 消息要等主线程真实事件循
    // 环轮转（oracle 渲染循环几乎不 yield），共享内存原子计数立即可见。
    Atomics.add(board, 7, 1);
    // 空闲等待 = futex park（无超时 Atomics.wait——唤醒只来自派发侧的
    // Atomics.notify，不涉定时器/任务队列，虚拟时钟管不到）。判定实验
    // （render-session 探针，2026-11-17）：主线程 sync 段 notify，park
    // 的 worker 同一时间片内醒来跑完应答（spins=0）——真并行；忙等轮
    // 询版空闲烧一核/worker 反拖慢主线程串行帧，已退役。wait 前值检查
    // （第三参 seen）保证 store-then-notify 与 park 竞态不丢唤醒。
    for (;;) {
      try {
        const p0 = Atomics.load(board, 0);
        if (p0 === seen) {
          Atomics.wait(board, 0, seen);
          continue;
        }
        seen = p0;
        if (Atomics.load(board, 8) !== capsSeq) loadCaps();
        const n = Atomics.load(board, 3);
        const stride = Atomics.load(board, 4);
        const isStatic = Atomics.load(board, 9) === 1;
        const chunk = Math.max(1, Atomics.load(board, 10));
        const runRow = (r) => {
          try {
            inst.__ocSetPrng(prng.subarray(r * stride, (r + 1) * stride));
            const copy = inst.__ocRow(ys[r]).slice();
            if (copy.length > m.rowStride) Atomics.store(board, 5, 1);
            else results.set(copy, r * m.rowStride);
          } catch (err) {
            Atomics.store(board, 6, r);
            try { self.postMessage({ type: 'rowerr', r, n, msg: String(err).slice(0, 160) }); } catch {}
          }
          Atomics.add(board, 2, 1);
        };
        if (isStatic) {
          // static：连续行段预分（engine team.rs with_max_len(n/ceil(W))
          // 同构——每 worker 一段 ceil(n/W)，段内顺序跑，不参与认领）。行
          // 号即输入，段划分不进行体，产出按行槽归位与划分无关。
          const seg = Math.ceil(n / m.workers);
          const r0 = m.idx * seg;
          const r1 = Math.min(r0 + seg, n);
          for (let r = r0; r < r1; r++) {
            if (Atomics.load(board, 0) !== p0) break;
            runRow(r);
          }
        } else {
          // dynamic(chunk)/缺省/auto/guided/runtime：workIdx 原子按 chunk
          // 行块认领（chunk=1 即原 work-stealing 形态；engine
          // with_min_len(chunk) 同构）。
          for (;;) {
            if (Atomics.load(board, 0) !== p0) break;
            const c0 = Atomics.add(board, 1, chunk);
            if (c0 >= n) break;
            const c1 = Math.min(c0 + chunk, n);
            for (let r = c0; r < c1; r++) runRow(r);
          }
        }
      } catch (err) {
        try {
          // 错误全文 → text 区尾部预留位（textLen ≤ cap-64K，永不相撞；
          // charCode 直写免 TextEncoder——realm shim 可能裁全局；非原子
          // 写，watchdog 同步读只是诊断，容忍撕裂）。
          const s = String(err).slice(0, 200);
          new Uint32Array(m.sab, m.textOff + m.textCap - 256, 1)[0] = s.length;
          const tail = new Uint8Array(m.sab, m.textOff + m.textCap - 252, 200);
          for (let i = 0; i < s.length; i++) tail[i] = s.charCodeAt(i) & 0xFF;
        } catch {}
        try { self.postMessage({ type: 'fail', msg: 'loop: ' + String(err).slice(0, 160) }); } catch {}
        return;
      }
    }
  } catch (err) {
    self.postMessage({ type: 'fail', msg: String(err) });
  }
};
`;
}

let pool: WorkerPool | null = null;
let poolPoisoned = false;
const rowStrideMeasure = new Map<string, number>();
const capHighWater = new Map<string, { n: number; prngLen: number; textNeed: number; bytesNeed: number }>();
let graceFrames = 0;
let errRespawns = 0;

function onRealTask(fn: () => void): void {
  const ch = new MessageChannel();
  ch.port1.onmessage = () => {
    ch.port1.close();
    fn();
  };
  ch.port2.postMessage(0);
}

function killPool(p: WorkerPool | null): void {
  if (!p) return;
  for (const w of p.workers) w.terminate();
}

function resolveThreads(numThreads: number | null): number {
  const base = (globalThis as unknown as { __ocOmpThreads?: number }).__ocOmpThreads
    ?? Math.max(2, Math.min(8, (navigator.hardwareConcurrency || 4) - 1));
  if (numThreads !== null && Number.isFinite(numThreads) && numThreads > 0) {
    return Math.max(1, Math.min(base, Math.floor(numThreads)));
  }
  return base;
}

function spawnPool(
  bundleSrc: string,
  bundleKey: string,
  argsJson: string,
  bytes: Uint8Array[],
  kinds: number[],
  n: number,
  rowStride: number,
  prngCap: number,
  textCap: number,
  bytesCap: number,
  threads: number,
): WorkerPool | null {
  try {
    if (typeof SharedArrayBuffer === 'undefined' || typeof Worker === 'undefined' || typeof Atomics.wait !== 'function') return null;
    const nw = Math.max(1, Math.floor(threads));
    const textOff = 64;
    const bytesOff = textOff + textCap;
    const prngOff = bytesOff + bytesCap;
    const ysOff = prngOff + prngCap * 8;
    const resOff = ysOff + n * 8;
    const sab = new SharedArrayBuffer(resOff + n * rowStride * 8);
    const p: WorkerPool = {
      bundleKey,
      threads: nw,
      workers: [],
      sab,
      board: new Int32Array(sab, 0, 16),
      prng: new Float64Array(sab, prngOff, prngCap),
      ys: new Float64Array(sab, ysOff, n),
      results: new Float64Array(sab, resOff, n * rowStride),
      textU8: new Uint8Array(sab, textOff, textCap),
      bytesU8: new Uint8Array(sab, bytesOff, bytesCap),
      textOff,
      bytesOff,
      prngCap,
      nCap: n,
      rowStride,
      textCap,
      bytesCap,
      phase: 0,
      ready: 0,
    };
    if (!writeCaps(p, argsJson, bytes, kinds)) return null;
    Atomics.store(p.board, 8, 1);
    const url = URL.createObjectURL(new Blob([workerBootstrap()], { type: 'text/javascript' }));
    for (let i = 0; i < nw; i++) {
      const w = new Worker(url);
      w.onmessage = (e) => {
        if (e.data?.type === 'ready') {
          p.ready += 1;
        } else if (e.data?.type === 'rowerr') console.info(`[ompw] rowerr r=${e.data.r}/${e.data.n}: ${e.data.msg}`);
        else if (e.data?.type === 'fail') console.info(`[ompw] worker fail: ${e.data.msg}`);
      };
      w.onerror = (e) => console.info(`[ompw] worker error: ${e.message}`);
      try {
        w.postMessage({
          type: 'init', sab, textOff, bytesOff, prngOff, ysOff, resOff,
          nCap: n, rowStride, prngCap, textCap, bytesCap,
          src: bundleSrc, key: bundleKey, idx: i, workers: nw,
        });
      } catch (err) {
        console.info(`[ompw] init postMessage threw: ${err}`);
      }
      p.workers.push(w);
    }
    URL.revokeObjectURL(url);
    return p;
  } catch (err) {
    console.info(`[ompw] spawn failed: ${err}`);
    return null;
  }
}

function runSerial(
  inst: OcBundleInst,
  ys: number[],
  prng: Float64Array,
  stride: number,
  measure?: { max: number },
): Float64Array {
  const segs: Float64Array[] = [];
  let total = 0;
  for (let i = 0; i < ys.length; i++) {
    if (stride > 0) {
      inst.__ocSetPrng(prng.subarray(i * stride, (i + 1) * stride));
    }
    const seg = inst.__ocRow(ys[i]).slice();
    if (measure && seg.length > measure.max) measure.max = seg.length;
    segs.push(seg);
    total += seg.length;
  }
  const out = new Float64Array(total);
  let off = 0;
  for (const s of segs) {
    out.set(s, off);
    off += s.length;
  }
  return out;
}

export function ompExecute(
  bundleSrc: string,
  bundleKey: string,
  argsJson: string,
  sharedBytes: Uint8Array[],
  sharedKinds: number[],
  prng: Float64Array,
  staticFlag: boolean,
  chunk: number,
  numThreads: number | null,
): Float64Array {
  let inst = bundles.get(bundleKey);
  if (!inst) {
    inst = new Function(
      `return ${bundleSrc}\n//# sourceURL=oc-omp-${bundleKey}`,
    )() as OcBundleInst;
    bundles.set(bundleKey, inst);
  }
  ensureCaps(inst, argsJson, sharedBytes, sharedKinds);
  if (!inst.engaged) {
    inst.engaged = true;
    console.info(`[omp] web team engaged: ${bundleKey}`);
  }
  const ys = inst.__ocHeader();
  const n = ys.length;
  if (n === 0) return new Float64Array(0);
  const stride = prng.length / n;
  if (!Number.isInteger(stride)) {
    throw new Error(`prng ${prng.length} not divisible by rows ${n}`);
  }

  const measured = rowStrideMeasure.get(bundleKey);
  const schedChunk = Math.max(1, Math.floor(chunk) || 1);
  const wantThreads = resolveThreads(numThreads);
  const budget = capsBudget(argsJson, sharedBytes, sharedKinds);
  const hw = capHighWater.get(bundleKey) ?? { n: 0, prngLen: 0, textNeed: 0, bytesNeed: 0 };
  hw.n = Math.max(hw.n, n);
  hw.prngLen = Math.max(hw.prngLen, prng.length);
  hw.textNeed = Math.max(hw.textNeed, budget.textNeed);
  hw.bytesNeed = Math.max(hw.bytesNeed, budget.bytesNeed);
  capHighWater.set(bundleKey, hw);
  if (!pool || pool.bundleKey !== bundleKey || poolPoisoned) {
    if (pool && pool.bundleKey !== bundleKey) killPool(pool);
    pool = null;
  }
  if (measured === undefined) {
    const measure = { max: 16 };
    const out = runSerial(inst, ys, prng, stride, measure);
    rowStrideMeasure.set(bundleKey, measure.max);
    onRealTask(() => {
      if (pool || poolPoisoned) return;
      pool = spawnPool(bundleSrc, bundleKey, argsJson, sharedBytes, sharedKinds, hw.n * 2 + 128, measure.max, hw.prngLen * 2 + 65536, hw.textNeed, hw.bytesNeed, wantThreads);
      if (!pool) poolPoisoned = true; // 结构性不可用（无 SAB/Worker）→ 不再重试
      else console.info(`[ompw] pool spawned workers=${pool.workers.length} sab=${pool.sab.byteLength}B rowStride=${pool.rowStride}`);
    });
    return out;
  }

  if (pool && (pool.nCap < n || pool.prngCap < prng.length || pool.rowStride < measured || pool.threads !== wantThreads)) {
    const why = pool.nCap < n ? `n ${n}>${pool.nCap}` : pool.prngCap < prng.length ? `prng ${prng.length}>${pool.prngCap}` : pool.rowStride < measured ? `rowStride ${measured}>${pool.rowStride}` : `threads ${pool.threads}->${wantThreads}`;
    console.info(`[ompw] respawn (pool cap exceeded: ${why})`);
    killPool(pool);
    pool = null;
    onRealTask(() => {
      if (pool || poolPoisoned) return;
      pool = spawnPool(bundleSrc, bundleKey, argsJson, sharedBytes, sharedKinds, hw.n * 2 + 128, measured, hw.prngLen * 2 + 65536, hw.textNeed, hw.bytesNeed, wantThreads);
      if (!pool) poolPoisoned = true;
      else console.info(`[ompw] pool respawned workers=${pool.workers.length} sab=${pool.sab.byteLength}B rowStride=${pool.rowStride}`);
    });
  }

  const p = pool;
  const readyN = p ? Atomics.load(p.board, 7) : 0;
  if (!p || readyN < p.workers.length) {
    if (p) {
      graceFrames += 1;
      if (graceFrames > 60) {
        console.info(`[ompw] pool never became ready after 60 frames (ready=${readyN}/${p.workers.length}) → poison serial`);
        killPool(p);
        pool = null;
        poolPoisoned = true;
      }
    }
    return runSerial(inst, ys, prng, stride);
  }

  if (!writeCaps(p, argsJson, sharedBytes, sharedKinds)) {
    console.info(`[ompw] respawn (writeCaps overflow: raw caps size > SAB region)`);
    killPool(p);
    pool = null;
    onRealTask(() => {
      if (pool || poolPoisoned) return;
      pool = spawnPool(bundleSrc, bundleKey, argsJson, sharedBytes, sharedKinds, hw.n * 2 + 128, measured, hw.prngLen * 2 + 65536, hw.textNeed, hw.bytesNeed, wantThreads);
      if (!pool) poolPoisoned = true;
    });
    return runSerial(inst, ys, prng, stride);
  }
  p.prng.set(prng);
  for (let i = 0; i < n; i++) p.ys[i] = ys[i];
  const b = p.board;
  Atomics.store(b, 1, 0);
  Atomics.store(b, 2, 0);
  Atomics.store(b, 5, 0);
  Atomics.store(b, 6, -1);
  Atomics.store(b, 3, n);
  Atomics.store(b, 4, stride);
  Atomics.store(b, 9, staticFlag ? 1 : 0);
  Atomics.store(b, 10, schedChunk);
  p.phase += 1;
  Atomics.store(b, 8, Atomics.load(b, 8) + 1);
  Atomics.store(b, 0, p.phase);
  Atomics.notify(b, 0, Number.POSITIVE_INFINITY);
  if (!p.announced) {
    p.announced = true;
    const schedTxt = staticFlag ? 'static' : `dynamic,${schedChunk}`;
    console.info(`[ompw] first dispatch n=${n} stride=${stride} sched=${schedTxt} nt=${numThreads ?? '*'} workers=${p.workers.length} ready=${readyN}`);
  }
  let spins = 0;
  while (Atomics.load(b, 2) !== n) {
    if (++spins > 300_000_000) {
      let eTxt = '';
      try {
        const eLen = Math.min(new Uint32Array(p.sab, p.textOff + p.textCap - 256, 1)[0], 200);
        const tail = new Uint8Array(p.sab, p.textOff + p.textCap - 252, eLen);
        let s = '';
        for (let i = 0; i < eLen; i++) s += String.fromCharCode(tail[i]);
        eTxt = s;
      } catch { /* 诊断读失败不碍降级 */ }
      console.info(`[ompw] spin watchdog (rowsDone=${Atomics.load(b, 2)} n=${n}) msg="${eTxt}" → poison serial`);
      killPool(p);
      pool = null;
      poolPoisoned = true;
      return runSerial(inst, ys, prng, stride);
    }
  }
  const ovf = Atomics.load(b, 5);
  const errRow = Atomics.load(b, 6);
  if (ovf !== 0 || errRow !== -1) {
    console.info(`[ompw] fallback overflow=${ovf} errRow=${errRow} n=${n} rowStride=${p.rowStride}`);
    if (ovf !== 0) {
      rowStrideMeasure.set(bundleKey, Math.max(measured, p.rowStride + (p.rowStride >> 1) + 64));
    } else if (++errRespawns > 3) {
      console.info('[ompw] row errors persist after 3 pool rebuilds → poison serial');
      killPool(p);
      pool = null;
      poolPoisoned = true;
      return runSerial(inst, ys, prng, stride);
    }
    killPool(p);
    pool = null;
    onRealTask(() => {
      if (pool || poolPoisoned) return;
      pool = spawnPool(bundleSrc, bundleKey, argsJson, sharedBytes, sharedKinds, hw.n * 2 + 128, rowStrideMeasure.get(bundleKey) as number, hw.prngLen * 2 + 65536, hw.textNeed, hw.bytesNeed, wantThreads);
      if (!pool) poolPoisoned = true;
    });
    return runSerial(inst, ys, prng, stride);
  }
  const rs = p.rowStride;
  let total = 0;
  const lens = new Int32Array(n);
  for (let r = 0; r < n; r++) {
    const nSlots = p.results[r * rs];
    const nOvals = p.results[r * rs + 1];
    const len = 2 + nSlots * 4 + nOvals * 7;
    lens[r] = len;
    total += len;
  }
  const out = new Float64Array(total);
  let off = 0;
  for (let r = 0; r < n; r++) {
    const len = lens[r];
    out.set(p.results.subarray(r * rs, r * rs + len), off);
    off += len;
  }
  return out;
}

export function installOmpRunner(): void {
  const g = globalThis as unknown as Record<string, unknown>;
  if (typeof g.__ocOmpExecute === 'function') return;
  g.__ocOmpExecute = ompExecute;
}
