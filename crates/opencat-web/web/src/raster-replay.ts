
import type { CanvasKit, Surface } from 'canvaskit-wasm';
import { renderEncodedDrawFrame } from './draw-ir';

type CanvasKitGlobal = typeof globalThis & { __canvasKit?: CanvasKit };

export interface RasterReplay {
  (id: string, w: number, h: number, encoded: Uint8Array): Uint8Array | null;
}

export function installRasterCanvasReplay(): void {
  const g = globalThis as CanvasKitGlobal & { __ocRasterCanvasReplay?: RasterReplay };
  if (g.__ocRasterCanvasReplay) return;
  g.__ocRasterCanvasReplay = (id, w, h, encoded): Uint8Array | null => {
    void id;
    const CK = g.__canvasKit;
    if (!CK) return null;
    const surface: Surface | null = CK.MakeSurface(w, h);
    if (!surface) return null;
    try {
      renderEncodedDrawFrame(encoded, surface.getCanvas(), CK, { surface });
      surface.flush();
      const image = surface.makeImageSnapshot();
      if (!image) return null;
      const pixels = image.readPixels(0, 0, {
        width: w,
        height: h,
        colorType: CK.ColorType.RGBA_8888,
        alphaType: CK.AlphaType.Premul,
        colorSpace: CK.ColorSpace.SRGB,
      });
      image.delete();
      if (!pixels || !(pixels instanceof Uint8Array)) return null;
      return pixels;
    } finally {
      surface.delete();
    }
  };
}
