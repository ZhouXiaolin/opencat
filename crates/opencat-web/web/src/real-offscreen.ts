type RealCtor = new (width: number, height: number) => OffscreenCanvas;

export const RealOffscreenCanvas: RealCtor =
  ((globalThis as unknown as Record<string, unknown>).__ocRealOffscreenCanvas as RealCtor | undefined) ??
  OffscreenCanvas;
