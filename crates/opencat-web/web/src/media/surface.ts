import type { CanvasKit, ColorSpace, Surface, WebGLOptions } from 'canvaskit-wasm';

export function createSurfaceWithFallback(
  CK: CanvasKit,
  canvas: HTMLCanvasElement | OffscreenCanvas,
  colorSpace?: ColorSpace,
  opts?: WebGLOptions,
): Surface | null {
  const forceSw = (globalThis as Record<string, unknown>).__ocCkSw === true;
  if (!forceSw && typeof CK.MakeWebGLCanvasSurface === 'function') {
    try {
      const surface = CK.MakeWebGLCanvasSurface(canvas, colorSpace, opts);
      if (surface) return surface;
    } catch (err) {
      console.warn(
        'CanvasKit: WebGL surface creation failed, falling back to software surface.',
        err,
      );
    }
  }

  if (typeof CK.MakeSWCanvasSurface === 'function') {
    try {
      return CK.MakeSWCanvasSurface(canvas) ?? null;
    } catch (err) {
      console.warn('CanvasKit: software surface creation failed.', err);
      return null;
    }
  }

  return null;
}

const reusableSurfaces = new WeakMap<HTMLCanvasElement | OffscreenCanvas, Surface>();

export function getReusableSurface(
  CK: CanvasKit,
  canvas: HTMLCanvasElement | OffscreenCanvas,
  colorSpace?: ColorSpace,
  opts?: WebGLOptions,
): Surface | null {
  const existing = reusableSurfaces.get(canvas);
  if (existing) return existing;
  const surface = createSurfaceWithFallback(CK, canvas, colorSpace, opts);
  if (surface) reusableSurfaces.set(canvas, surface);
  return surface;
}

export function releaseReusableSurface(canvas: HTMLCanvasElement | OffscreenCanvas): void {
  const surface = reusableSurfaces.get(canvas);
  if (!surface) return;
  reusableSurfaces.delete(canvas);
  try {
    surface.delete();
  } catch {
  }
}
