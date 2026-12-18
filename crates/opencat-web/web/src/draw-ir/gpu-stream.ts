
import {
  SECTION,
  WGPU_BACKEND_WEBGL2,
  WGPU_BACKEND_WEBGPU,
} from '../generated/ocir-schema.generated';
import { BinaryReader } from './decode';

export type GpuBackendKind = 'webgl2' | 'webgpu';

export type GpuContextAttrs = {
  alpha: boolean;
  antialias: boolean;
  premultipliedAlpha: boolean;
  preserveDrawingBuffer: boolean;
  depth: boolean;
  stencil: boolean;
};

export type GpuByteRange = { start: number; len: number };

export type GpuOpFrame = {
  ops: Uint8Array;
  bytes: Uint8Array;
  byteRanges: GpuByteRange[];
};

export type GpuStream = {
  imageId: string;
  targetId: string;
  width: number;
  height: number;
  backend: GpuBackendKind;
  attrs: GpuContextAttrs;
  ops: GpuOpFrame;
};

export type GpuSection = { streams: GpuStream[] };

export class GpuStreamDecodeError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'GpuStreamDecodeError';
  }
}

function unpackAttrs(packed: number): GpuContextAttrs {
  return {
    alpha: (packed & 1 << 0) !== 0,
    antialias: (packed & 1 << 1) !== 0,
    premultipliedAlpha: (packed & 1 << 2) !== 0,
    preserveDrawingBuffer: (packed & 1 << 3) !== 0,
    depth: (packed & 1 << 4) !== 0,
    stencil: (packed & 1 << 5) !== 0,
  };
}

function parseBackend(backend: number): GpuBackendKind {
  if (backend === WGPU_BACKEND_WEBGL2) return 'webgl2';
  if (backend !== WGPU_BACKEND_WEBGPU) {
    throw new GpuStreamDecodeError(`Unknown GPU stream backend ${backend}`);
  }
  return 'webgpu';
}

export function parseGpuStreams(section: Uint8Array): GpuSection {
  const reader = new BinaryReader(section);
  const count = reader.u32();
  const streams: GpuStream[] = [];
  for (let i = 0; i < count; i++) {
    const imageId = reader.u64().toString();
    const targetId = reader.stringWithLen();
    const width = reader.u32();
    const height = reader.u32();
    const backend = parseBackend(reader.u8());
    const attrs = unpackAttrs(reader.u8());

    const opsLen = reader.u32();
    const ops = reader.take(opsLen);
    const bytesLen = reader.u32();
    const bytes = reader.take(bytesLen);

    const rangeCount = reader.u32();
    const byteRanges: GpuByteRange[] = [];
    for (let r = 0; r < rangeCount; r++) {
      byteRanges.push({ start: reader.u32(), len: reader.u32() });
    }
    for (const range of byteRanges) {
      if (range.start > bytes.byteLength || range.len > bytes.byteLength - range.start) {
        throw new GpuStreamDecodeError(
          `GPU stream ${imageId}: byte range start=${range.start} len=${range.len} exceeds pool ${bytes.byteLength}`,
        );
      }
    }

    streams.push({ imageId, targetId, width, height, backend, attrs, ops: { ops, bytes, byteRanges } });
  }
  return { streams };
}

export function decodeGpuSection(sections: Map<number, Uint8Array>): GpuSection | null {
  const section = sections.get(SECTION.GPU_STREAMS);
  if (!section) return null;
  return parseGpuStreams(section);
}
