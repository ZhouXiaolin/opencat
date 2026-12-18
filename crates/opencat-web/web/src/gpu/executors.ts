
import { splitSections } from '../draw-ir/decode';
import { decodeGpuSection } from '../draw-ir/gpu-stream';
import { GlStreamExecutor } from './gl-executor';
import { WgpuStreamExecutor } from './wgpu-executor';

let glExecutor: GlStreamExecutor | null = null;
let wgpuExecutor: WgpuStreamExecutor | null = null;
let wgpuInitError: string | null = null;

export async function executeGpuStreamsForFrame(irBytes: Uint8Array): Promise<string[]> {
  const gpu = decodeGpuSection(splitSections(irBytes));
  if ((globalThis as { __ocOracleLog?: boolean }).__ocOracleLog) {
    console.log('[gpu-streams]', JSON.stringify({
      irBytes: irBytes.byteLength,
      streams: gpu?.streams.map((s) => ({ target: s.targetId, backend: s.backend, opBytes: s.ops.ops.byteLength })) ?? [],
    }));
  }
  if (!gpu || gpu.streams.length === 0) return [];
  const injected: string[] = [];
  for (const stream of gpu.streams) {
    if (stream.backend === 'webgl2') {
      glExecutor ??= new GlStreamExecutor();
      glExecutor.execute(stream);
    } else {
      if (wgpuInitError) throw new Error(`WebGPU stream executor unavailable: ${wgpuInitError}`);
      wgpuExecutor ??= new WgpuStreamExecutor();
      if (!(await wgpuExecutor.ensureDevice())) {
        wgpuInitError = 'navigator.gpu unavailable (adapter/device request failed)';
        throw new Error(`WebGPU stream executor unavailable: ${wgpuInitError}`);
      }
      wgpuExecutor.execute(stream);
    }
    injected.push(stream.imageId);
  }
  await wgpuExecutor?.settle();
  return injected;
}

export function disposeGpuExecutors(): void {
  glExecutor?.dispose();
  glExecutor = null;
  wgpuExecutor?.dispose();
  wgpuExecutor = null;
  wgpuInitError = null;
}
