import { afterAll, beforeAll, describe, expect, it } from 'bun:test';
import { mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { ompExecute } from './omp-runner';

const RealBlob = Blob;
class TestBlob extends RealBlob {
  src: string;
  constructor(parts: BlobPart[], opts?: BlobPropertyBag) {
    super(parts, opts);
    this.src = parts.map((p) => (typeof p === 'string' ? p : '')).join('');
  }
}
(globalThis as unknown as { Blob: unknown }).Blob = TestBlob;
const tmpDir = mkdtempSync(join(tmpdir(), 'oc-ompw-test-'));
let workerFileSeq = 0;
URL.createObjectURL = ((obj: Blob): string => {
  const file = join(tmpDir, `worker-${workerFileSeq++}.js`);
  writeFileSync(file, (obj as TestBlob).src ?? '');
  return file;
}) as typeof URL.createObjectURL;
URL.revokeObjectURL = (() => {}) as typeof URL.revokeObjectURL;

const logs: string[] = [];
const origInfo = console.info.bind(console);
console.info = (...args: unknown[]) => {
  logs.push(args.map((a) => String(a)).join(' '));
  origInfo(...args);
};
const logsSince = (mark: number): string[] => logs.slice(mark);
const workerCountFrom = (lines: string[], tag: string): number => {
  const line = lines.find((l) => l.includes(tag));
  expect(line).toBeDefined();
  const m = /workers=(\d+)/.exec(line as string);
  expect(m).not.toBeNull();
  return Number(m![1]);
};

const SRC = `(function () {
  let W = 0, H = 0, K = 1;
  let __ocPrngBuf = null, __ocPrngCur = 0;
  function __ocNext() {
    if (!__ocPrngBuf || __ocPrngCur >= __ocPrngBuf.length) throw new Error('prng overrun');
    return __ocPrngBuf[__ocPrngCur++];
  }
  function __ocSetCaps(w, h, k) { W = w; H = h; K = k; }
  function __ocHeader() { const ys = []; for (let y = 0; y < H; y++) ys.push(y); return ys; }
  function __ocRow(y) {
    const a = __ocNext(), b = __ocNext();
    if (K === 9 && y === 5) throw new Error('boom row');
    const out = new Float64Array(2 + 4 + 7 * K);
    out[0] = 1; out[1] = K;
    out[2] = 0; out[3] = y; out[4] = 0; out[5] = a * 2 + b * 3 + y;
    for (let i = 0; i < 7 * K; i++) out[6 + i] = (y + i) * (a + b + 1);
    return out;
  }
  return { __ocHeader, __ocRow, __ocSetCaps, __ocNext, __ocSetPrng(buf) { __ocPrngBuf = buf; __ocPrngCur = 0; } };
})()`;

const ROWS = 64;
const STRIDE = 2;

function makePrng(): Float64Array {
  const prng = new Float64Array(ROWS * STRIDE);
  for (let i = 0; i < prng.length; i++) prng[i] = ((i * 37) % 101) / 101;
  return prng;
}

function serialRef(k: number): Float64Array {
  const inst = new Function(`return ${SRC}`)();
  inst.__ocSetCaps(192, ROWS, k);
  const ys: number[] = inst.__ocHeader();
  expect(ys.length).toBe(ROWS);
  const prng = makePrng();
  const segs: Float64Array[] = [];
  let total = 0;
  for (let i = 0; i < ROWS; i++) {
    inst.__ocSetPrng(prng.subarray(i * STRIDE, (i + 1) * STRIDE));
    const seg = inst.__ocRow(ys[i]).slice();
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

function expectEq(actual: Float64Array, expected: Float64Array, tag: string): void {
  if (actual.length !== expected.length) {
    throw new Error(`${tag}: length ${actual.length} != ${expected.length}`);
  }
  for (let i = 0; i < expected.length; i++) {
    if (actual[i] !== expected[i]) {
      throw new Error(`${tag}: mismatch at [${i}]: ${actual[i]} != ${expected[i]}`);
    }
  }
}

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

type Sched = { staticFlag: boolean; chunk: number; numThreads: number | null };

async function driveToPool(key: string, k: number, sched: Sched, maxTries = 80): Promise<{ outs: Float64Array[]; lines: string[] }> {
  const mark = logs.length;
  const prng = makePrng();
  const args = () => [SRC, key, JSON.stringify([192, ROWS, k]), [], [], prng, sched.staticFlag, sched.chunk, sched.numThreads] as const;
  const outs: Float64Array[] = [];
  outs.push(ompExecute(...args())); // 量测帧（串行）
  for (let i = 0; i < maxTries; i++) {
    const before = logs.length;
    const out = ompExecute(...args());
    if (logs.slice(before).some((l) => l.includes('[ompw] first dispatch'))) {
      outs.push(out);
      return { outs, lines: logsSince(mark) };
    }
    outs.push(out);
    await sleep(25);
  }
  throw new Error(`${key}: pool dispatch never happened\n${logsSince(mark).join('\n')}`);
}

describe('omp-runner 调度合同（批次 D 定点）', () => {
  beforeAll(() => {
    (globalThis as unknown as { __ocOmpThreads?: number }).__ocOmpThreads = 4;
  });
  afterAll(() => {
    delete (globalThis as unknown as { __ocOmpThreads?: number }).__ocOmpThreads;
  });

  it('无子句（缺省 work-stealing）：输出与串行逐位一致，worker=缺省 4', async () => {
    const ref = serialRef(3);
    const { outs, lines } = await driveToPool('sched/default', 3, { staticFlag: false, chunk: 1, numThreads: null });
    for (const o of outs) expectEq(o, ref, 'default');
    expect(lines.find((l) => l.includes('sched=dynamic,1'))).toBeDefined();
    expect(workerCountFrom(lines, 'first dispatch')).toBe(4);
  });

  it('schedule(static)：连续行段，输出与串行逐位一致', async () => {
    const ref = serialRef(3);
    const { outs, lines } = await driveToPool('sched/static', 3, { staticFlag: true, chunk: 1, numThreads: null });
    for (const o of outs) expectEq(o, ref, 'static');
    expect(lines.find((l) => l.includes('sched=static'))).toBeDefined();
    expect(workerCountFrom(lines, 'first dispatch')).toBe(4);
  });

  it('schedule(dynamic,4)：chunk 原子取块，输出与串行逐位一致', async () => {
    const ref = serialRef(3);
    const { outs, lines } = await driveToPool('sched/dyn4', 3, { staticFlag: false, chunk: 4, numThreads: null });
    for (const o of outs) expectEq(o, ref, 'dynamic,4');
    expect(lines.find((l) => l.includes('sched=dynamic,4'))).toBeDefined();
    expect(workerCountFrom(lines, 'first dispatch')).toBe(4);
  });

  it('num_threads(2)：池 worker 数受上限约束，输出不变', async () => {
    const ref = serialRef(3);
    const { outs, lines } = await driveToPool('sched/nt2', 3, { staticFlag: false, chunk: 1, numThreads: 2 });
    for (const o of outs) expectEq(o, ref, 'nt2');
    expect(workerCountFrom(lines, 'pool spawned')).toBe(2);
    expect(workerCountFrom(lines, 'first dispatch')).toBe(2);
  });

  it('num_threads(1) + static：单 worker 跑满全段，输出不变', async () => {
    const ref = serialRef(3);
    const { outs, lines } = await driveToPool('sched/nt1-static', 3, { staticFlag: true, chunk: 1, numThreads: 1 });
    for (const o of outs) expectEq(o, ref, 'nt1-static');
    expect(lines.find((l) => l.includes('sched=static'))).toBeDefined();
    expect(workerCountFrom(lines, 'first dispatch')).toBe(1);
  });

  it('num_threads 超额请求（999）：worker 数只给缺省面 4（≤ 请求）', async () => {
    const ref = serialRef(3);
    const { outs, lines } = await driveToPool('sched/nt-big', 3, { staticFlag: false, chunk: 1, numThreads: 999 });
    for (const o of outs) expectEq(o, ref, 'nt-big');
    expect(workerCountFrom(lines, 'first dispatch')).toBe(4);
  });

  it('团队大小变化（覆盖 4→2）：杀池重建，新池 worker=2，输出不变', async () => {
    const ref = serialRef(3);
    const g = globalThis as unknown as { __ocOmpThreads?: number };
    const { outs, lines } = await driveToPool('sched/team', 3, { staticFlag: false, chunk: 1, numThreads: null });
    expect(workerCountFrom(lines, 'first dispatch')).toBe(4);
    g.__ocOmpThreads = 2; // 下一帧起 wantThreads=2 → respawn
    try {
      const mark = logs.length;
      const prng = makePrng();
      const args = () => [SRC, 'sched/team', JSON.stringify([192, ROWS, 3]), [], [], prng, false, 1, null] as const;
      outs.push(ompExecute(...args())); // respawn 帧（串行，输出不变）
      expectEq(outs[outs.length - 1], ref, 'team respawn frame');
      let dispatched = -1;
      for (let i = 0; i < 80; i++) {
        const before = logs.length;
        const out = ompExecute(...args());
        if (logs.slice(before).some((l) => l.includes('[ompw] first dispatch'))) {
          dispatched = outs.length;
          outs.push(out);
          break;
        }
        outs.push(out);
        await sleep(25);
      }
      expect(dispatched).toBeGreaterThanOrEqual(0);
      for (const o of outs) expectEq(o, ref, 'team-change');
      expect(logsSince(mark).some((l) => l.includes('threads 4->2'))).toBe(true);
      expect(workerCountFrom(logsSince(mark), 'pool respawned')).toBe(2);
    } finally {
      g.__ocOmpThreads = 4;
    }
  });

  it('overflow fallback：行段超槽 → 当帧串行 + 扩表重建，输出不变', async () => {
    const ref1 = serialRef(1);
    const ref3 = serialRef(3);
    const mark = logs.length;
    const prng = makePrng();
    const call = (k: number) =>
      ompExecute(SRC, 'sched/overflow', JSON.stringify([192, ROWS, k]), [], [], prng, false, 1, null);
    expectEq(call(1), ref1, 'overflow measure frame');
    for (let i = 0; i < 80; i++) {
      const before = logs.length;
      const out = call(1);
      if (logs.slice(before).some((l) => l.includes('[ompw] first dispatch'))) {
        expectEq(out, ref1, 'overflow pre-fallback dispatch');
        break;
      }
      await sleep(25);
    }
    const out2 = call(3); // 越顶帧 → overflow fallback 串行
    expectEq(out2, ref3, 'overflow fallback frame');
    expect(logsSince(mark).some((l) => l.includes('[ompw] fallback overflow=1'))).toBe(true);
    const afterFallback = logs.length;
    let recovered = false;
    for (let i = 0; i < 80; i++) {
      const before = logs.length;
      const out = call(3);
      const newLines = logs.slice(before);
      if (newLines.some((l) => l.includes('[ompw] first dispatch')) && !newLines.some((l) => l.includes('[ompw] fallback'))) {
        expectEq(out, ref3, 'overflow recovered dispatch');
        recovered = true;
        break;
      }
      await sleep(25);
    }
    expect(recovered).toBe(true);
    expect(logs.slice(afterFallback).filter((l) => l.includes('[ompw] first dispatch')).length).toBeGreaterThanOrEqual(1);
  });

  it('rowerr fallback（毒化路径前端）：行体抛错帧抛出，健康帧恢复且输出不变', async () => {
    const ref3 = serialRef(3);
    const prng = makePrng();
    const call = (k: number) =>
      ompExecute(SRC, 'sched/rowerr', JSON.stringify([192, ROWS, k]), [], [], prng, false, 1, null);
    expectEq(call(3), ref3, 'rowerr measure frame');
    for (let i = 0; i < 80; i++) {
      const before = logs.length;
      const out = call(3);
      if (logs.slice(before).some((l) => l.includes('[ompw] first dispatch'))) {
        expectEq(out, ref3, 'rowerr pre-dispatch');
        break;
      }
      await sleep(25);
    }
    expect(() => call(9)).toThrow('boom row');
    expect(logs.some((l) => l.includes('errRow=5'))).toBe(true);
    let recovered = false;
    for (let i = 0; i < 80; i++) {
      const before = logs.length;
      const out = call(3);
      if (logs.slice(before).some((l) => l.includes('[ompw] first dispatch'))) {
        expectEq(out, ref3, 'rowerr recovered dispatch');
        recovered = true;
        break;
      }
      expectEq(out, ref3, 'rowerr recovery serial frame');
      await sleep(25);
    }
    expect(recovered).toBe(true);
  });
});
