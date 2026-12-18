
import type { CanvasKit, Surface } from 'canvaskit-wasm';
import type { FrameMediaPlanWire } from './generated/media-plan.schema.generated';
import { getRendererOrThrow, clearBlobs } from './wasm';
import { clearVideoCache } from './media/video-decoder';
import { injectVideoFramesForRender, prepareCatalogVideoSources } from './media/video-frame-injector';
import { renderEncodedDrawFrame } from './draw-ir';
import { warmStaticSvgImage } from './draw-ir/ck-adapter';
import { generatedImageCanvas, generatedImageRgba } from './draw-ir/decode';
import { executeGpuStreamsForFrame, disposeGpuExecutors } from './gpu/executors';
import { getReusableSurface, releaseReusableSurface } from './media/surface';
import type { CompositionInfo } from './types';

type CanvasKitGlobal = typeof globalThis & { __canvasKit?: CanvasKit };

export interface RenderSessionOptions {
  frameOutput?: 'source';
}

const FRAME_BUDGET_MS_DEFAULT = 30_000;
const HEAP_CAP_MB_DEFAULT = 2048;
const WASM_CAP_MB_DEFAULT = 4096;

let gateLimits: { budgetMs: number; heapCapBytes: number; wasmCapBytes: number } | null = null;

function getGateLimits(): { budgetMs: number; heapCapBytes: number; wasmCapBytes: number } {
  gateLimits ??= (() => {
    const q = new URLSearchParams(location.search);
    const num = (name: string, dfltMb: number, dfltMs?: number) => {
      const raw = q.get(name);
      const v = raw ? Number(raw) : NaN;
      return Number.isFinite(v) && v > 0 ? v : (dfltMs ?? dfltMb);
    };
    return {
      budgetMs: num('frameBudgetMs', FRAME_BUDGET_MS_DEFAULT, FRAME_BUDGET_MS_DEFAULT),
      heapCapBytes: num('heapCapMB', HEAP_CAP_MB_DEFAULT) * 1024 * 1024,
      wasmCapBytes: num('wasmCapMB', WASM_CAP_MB_DEFAULT) * 1024 * 1024,
    };
  })();
  return gateLimits;
}

function assertFrameGates(frame: number, elapsedMs: number): void {
  const { budgetMs, heapCapBytes, wasmCapBytes } = getGateLimits();
  if (elapsedMs > budgetMs) {
    throw new Error(`[gate] frame ${frame} exceeded budget: ${Math.round(elapsedMs)}ms > ${budgetMs}ms (tune ?frameBudgetMs=)`);
  }
  const mem = (performance as unknown as { memory?: { usedJSHeapSize: number } }).memory;
  const heap = mem?.usedJSHeapSize;
  if (heap !== undefined && heap > heapCapBytes) {
    throw new Error(`[gate] frame ${frame} JS heap ${Math.round(heap / 1048576)}MB > cap ${Math.round(heapCapBytes / 1048576)}MB (tune ?heapCapMB=)`);
  }
  const wasmBytes = (globalThis as { __opencatWasmMemory?: WebAssembly.Memory }).__opencatWasmMemory?.buffer.byteLength;
  if (wasmBytes !== undefined && wasmBytes > wasmCapBytes) {
    throw new Error(`[gate] frame ${frame} core wasm memory ${Math.round(wasmBytes / 1048576)}MB > cap ${Math.round(wasmCapBytes / 1048576)}MB (tune ?wasmCapMB=)`);
  }
}

export class RenderSession {
  readonly canvas: HTMLCanvasElement | OffscreenCanvas;
  readonly envelope: string;
  readonly comp: CompositionInfo;
  readonly frames: number;
  private readonly frameOutput?: 'source';
  private surfaceSize: { w: number; h: number } = { w: 0, h: 0 };
  private gpuInjectedKeys: string[] = [];

  private constructor(
    canvas: HTMLCanvasElement | OffscreenCanvas,
    envelope: string,
    comp: CompositionInfo,
    frames: number,
    opts: RenderSessionOptions,
  ) {
    this.canvas = canvas;
    this.envelope = envelope;
    this.comp = comp;
    this.frames = frames;
    this.frameOutput = opts.frameOutput;
  }

  static async create(
    canvas: HTMLCanvasElement | OffscreenCanvas,
    envelope: string,
    comp: CompositionInfo,
    frames: number,
    opts: RenderSessionOptions = {},
  ): Promise<RenderSession> {
    const session = new RenderSession(canvas, envelope, comp, frames, opts);
    await session.open();
    return session;
  }

  private async open(): Promise<void> {
    clearBlobs();
    await clearVideoCache();
    const renderer = getRendererOrThrow();
    const catalogJson = await renderer.open_design(this.envelope);
    await prepareCatalogVideoSources(catalogJson);
    for (let i = 0; i < 30; i++) await new Promise((r) => setTimeout(r, 0));
  }

  async drawFrame(frame: number): Promise<{ comp: CompositionInfo; surface: Surface; CK: CanvasKit; canvas: HTMLCanvasElement | OffscreenCanvas }> {
    const comp = this.comp;
    if (frame < 0 || frame >= this.frames) {
      throw new Error(`frame ${frame} out of range 0..${this.frames - 1}`);
    }
    const gateStart = performance.now();

    this.canvas.width = comp.width;
    this.canvas.height = comp.height;
    if (this.surfaceSize.w !== comp.width || this.surfaceSize.h !== comp.height) {
      releaseReusableSurface(this.canvas);
      this.surfaceSize = { w: comp.width, h: comp.height };
    }

    const renderer = getRendererOrThrow();
    const ocLog = (m: string) => {
      if ((globalThis as unknown as Record<string, unknown>).__ocOracleLog !== true) return;
      try {
        fetch('/oracle-log', { method: 'POST', body: m }).catch(() => {});
      } catch { /* ignore */ }
    };
    ocLog(`rs f${frame} ir-start`);
    const result = renderer.build_frame_ir(frame);
    ocLog(`rs f${frame} ir-done`);
    if ((globalThis as unknown as Record<string, unknown>).__ocOracleLog === true) {
      ocLog(`rs f${frame} ir-shape envelopeBytes=${result.ir.byteLength}`);
    }

    for (const key of this.gpuInjectedKeys) {
      generatedImageRgba.delete(key);
      generatedImageCanvas.delete(key);
    }
    ocLog(`rs f${frame} gl-start`);
    this.gpuInjectedKeys = await executeGpuStreamsForFrame(result.ir);
    ocLog(`rs f${frame} gl-done`);

    try {
      const plan = JSON.parse(result.mediaPlan) as FrameMediaPlanWire;
      for (const entry of plan.images ?? []) {
        await warmStaticSvgImage(entry.assetId);
      }
    } catch {
    }

    await injectVideoFramesForRender({
      mediaPlan: result.mediaPlan,
      quality: 'exact',
      ...(this.frameOutput ? { frameOutput: this.frameOutput } : {}),
    });

    const CK = (globalThis as CanvasKitGlobal).__canvasKit;
    if (!CK) throw new Error('CanvasKit is not initialized');
    const surfaceOpts = (globalThis as unknown as Record<string, unknown>).__ocSurfaceNoPreserve
      ? undefined
      : { preserveDrawingBuffer: 1 };
    const surface = getReusableSurface(CK, this.canvas, undefined, surfaceOpts);
    if (!surface) throw new Error('surface creation failed');

    ocLog(`rs f${frame} ck-start`);
    renderEncodedDrawFrame(result.ir, surface.getCanvas(), CK, { surface });
    ocLog(`rs f${frame} ck-draw-done`);
    surface.flush();
    ocLog(`rs f${frame} ck-done`);
    assertFrameGates(frame, performance.now() - gateStart);
    return { comp, surface, CK, canvas: this.canvas };
  }

  destroy(): void {
    releaseReusableSurface(this.canvas);
    disposeGpuExecutors();
  }
}
