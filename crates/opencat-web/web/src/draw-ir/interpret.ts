
import type { Canvas, CanvasKit, Image, ImageFilter, Paint, Path, PathBuilder, Rect, Surface } from 'canvaskit-wasm';
import { OP } from '../generated/ocir-schema.generated';
import {
  type DecodedFrame,
  type DecodedImageRef,
  type EncodedDrawFrame,
  type ExecuteSubtreeOnCanvas,
  type OpEntry,
  Payload,
  type Rect4,
  decodeFrame,
  parseOps,
  validateFrameMedia,
  MediaValidationError,
  NO_PAINT,
  readImageRef,
  type ExecuteRangeOnCanvas,
} from './decode';
import {
  type RenderState,
  type StyleGradientSpec,
  type Dispose,
  initialRenderState,
  buildPaint,
  buildPaintById,
  buildScriptPaint,
  parseStyleGradientStops,
  buildStyleGradientShader,
  buildPathById,
  applyPathPayload,
  ckRect,
  ckRRect,
  imageBounds,
  resolveLottieAnimation,
  resolveImage,
  drawRuntimeEffect,
  mapFillType,
  mapPointMode,
  buildImageFilter,
  readRect4,
  readDRRect,
  colorU32ToF32,
} from './ck-adapter';

type RenderEncodedDrawFrameOptions = {
  surface?: Surface;
};

function requireFrameImage(
  image: DecodedImageRef,
  resolve: (image: DecodedImageRef) => Image | null,
): Image {
  const ckImage = resolve(image);
  if (!ckImage) {
    const assetDesc = image.type === 'static' ? image.assetId
      : image.type === 'video' ? `${image.assetId}@${image.timeMicros}`
      : image.type === 'generated' ? `generated:${image.id}`
      : `encoded:${image.byteId}`;
    throw new MediaValidationError(
      'image',
      assetDesc,
      `resolveFrameImage returned null for ${assetDesc}`,
    );
  }
  return ckImage;
}

export function renderEncodedDrawFrame(
  encoded: EncodedDrawFrame,
  ckCanvas: Canvas,
  CK: CanvasKit,
  options: RenderEncodedDrawFrameOptions = {},
): void {
  const frame = decodeFrame(encoded);
  validateFrameMedia(frame);
  const entries = parseOps(frame.ops);
  const subtreeEntries = new Map<number, OpEntry[]>();

  const maskStack: Image[] = [];
  const maskLayerMarks: number[] = [];
  let maskReplayDepth = 0;
  let maskIsolationDepth = 0;
  const applyMasksTo = (canvas: Canvas) => {
    const mark = maskLayerMarks.pop();
    if (mark === undefined || maskStack.length <= mark) return;
    const paint = dispose(new CK.Paint());
    paint.setBlendMode(CK.BlendMode.DstIn);
    paint.setAntiAlias(false);
    canvas.save();
    const inv = CK.M44.invert(canvas.getTotalMatrix());
    if (inv) canvas.concat(inv);
    for (const img of maskStack.splice(mark)) canvas.drawImage(img, 0, 0, paint);
    canvas.restore();
  };
  const transientImageCache = new Map<string, Image>();

  const frameDisposables: Array<{ delete: () => void }> = [];
  const framePathCache = new Map<number, Path>();
  const dispose: Dispose = (obj) => {
    if (obj && typeof obj.delete === 'function') frameDisposables.push(obj as { delete: () => void });
    return obj;
  };

  const resolveFrameImage = (image: DecodedImageRef): Image | null => (
    resolveImage(CK, image, options.surface, transientImageCache)
  );

  function recordTilePicture(
    subtree: number,
    tile: Rect4,
    sxT: number,
    syT: number,
    ptM: Float32Array,
  ) {
    const tileW = Math.max(1, Math.round(tile.width * sxT));
    const tileH = Math.max(1, Math.round(tile.height * syT));
    const recorder = new CK.PictureRecorder();
    const tileCanvas = recorder.beginRecording(CK.XYWHRect(0, 0, tileW, tileH));
    tileCanvas.scale(sxT, syT);
    maskReplayDepth++;
    try { executeSubtreeOnCanvas(tileCanvas, subtree); } finally { maskReplayDepth--; }
    const tilePicture = recorder.finishRecordingAsPicture();
    recorder.delete();
    const localMatrix = CK.Matrix.multiply(
      CK.Matrix.multiply(ptM, CK.Matrix.translated(tile.x, tile.y)),
      CK.Matrix.scaled(1 / sxT, 1 / syT),
    );
    const shader = tilePicture.makeShader?.(
      CK.TileMode.Repeat,
      CK.TileMode.Repeat,
      CK.FilterMode.Linear,
      localMatrix,
      /* tileRect */ undefined,
    );
    return { tilePicture, shader };
  }

  const executeSubtreeIsolated: ExecuteSubtreeOnCanvas = (targetCanvas, subtree) => {
    maskIsolationDepth++;
    try { executeSubtreeOnCanvas(targetCanvas, subtree); } finally { maskIsolationDepth--; }
  };
  const executeRangeIsolated = (targetCanvas: Canvas, start: number, len: number) => {
    maskIsolationDepth++;
    try { executeRangeOnCanvas(targetCanvas, start, len); } finally { maskIsolationDepth--; }
  };

  const executeOpsOnCanvas = (targetCanvas: Canvas, opBytes: Uint8Array, opEntries: OpEntry[], start: number, len: number) => {
    const state = initialRenderState();
    let currentPathBuilder: PathBuilder | undefined;

    const ensurePathBuilder = () => {
      currentPathBuilder ??= dispose(new CK.PathBuilder());
      return currentPathBuilder;
    };

    const snapshotPath = () => {
      currentPathBuilder ??= dispose(new CK.PathBuilder());
      return currentPathBuilder.snapshot();
    };


    const scriptPaintCache = new Map<string, Paint>();
    const scriptPaint = (style: 'fill' | 'stroke'): Paint => {
      const grad = style === 'fill' ? state.fillGradient : state.strokeGradient;
      if (grad) return dispose(buildScriptPaint(CK, state, style, dispose));
      const dash = state.lineDash;
      const key = `${style}|${state.fillColor}|${state.strokeColor}|${state.lineWidth}|${state.lineCap}|${state.lineJoin}|${dash ? dash.intervals.join(',') + '@' + dash.phase : '-'}|${state.globalAlpha}|${state.blendMode}|${state.antiAlias}`;
      let paint = scriptPaintCache.get(key);
      if (!paint) {
        paint = buildScriptPaint(CK, state, style, dispose);
        scriptPaintCache.set(key, paint);
      }
      return paint;
    };

    const executeRange = (rangeStart: number, rangeLen: number) => {
      const end = Math.min(opEntries.length, rangeStart + rangeLen);
      for (let i = rangeStart; i < end; i++) {
        executeOp(opEntries[i]);
      }
    };

    const executeOp = (entry: OpEntry) => {
      const p = new Payload(opBytes, entry.payloadOffset, entry.payloadLen);
      switch (entry.opcode) {
        case OP.SAVE:
          targetCanvas.save();
          break;
        case OP.SAVE_LAYER: {
          const flags = p.u8();
          const bounds = readRect4(p);
          const paintId = p.u32();
          const alpha = p.f32();
          if (maskReplayDepth === 0 && maskIsolationDepth === 0) maskLayerMarks.push(maskStack.length);
          let paint = (flags & 0b10) !== 0 ? buildPaint(CK, frame.paints[paintId], 1, dispose) : null;
          if ((flags & 0b10) === 0 && alpha < 1) paint = dispose(new CK.Paint());
          if (paint && alpha < 1) paint.setAlphaf(alpha);
          targetCanvas.saveLayer(paint ?? undefined, (flags & 0b01) !== 0 ? ckRect(CK, bounds) : null);
          break;
        }
        case OP.SAVE_BACKDROP_LAYER: {
          const flags = p.u8();
          const bounds = readRect4(p);
          const paintId = p.u32();
          p.f32(); // alpha slot, always 1.0 — kept for payload-layout parity
          const radii = [p.f32(), p.f32(), p.f32(), p.f32()];
          const paint = (flags & 0b10) !== 0 ? buildPaint(CK, frame.paints[paintId], 1, dispose) : null;
          let backdrop: ImageFilter | null = null;
          if (paint) {
            const spec = frame.paints[paintId];
            if (spec?.imageFilter) {
              backdrop = buildImageFilter(CK, spec.imageFilter, dispose);
              paint.setImageFilter(null);
            }
          }
          if (!backdrop || (flags & 0b01) === 0 || !options.surface) {
            targetCanvas.saveLayer(
              paint ?? undefined,
              (flags & 0b01) !== 0 ? ckRect(CK, bounds) : null,
              backdrop ?? undefined,
            );
            break;
          }
          targetCanvas.saveLayer(paint ?? undefined, null);
          targetCanvas.save();
          if ((flags & 0b01) !== 0) {
            const r = ckRect(CK, bounds);
            if (radii.some((rad) => rad > 0)) {
              targetCanvas.clipRRect(
                [r[0], r[1], r[2], r[3], radii[0], radii[0], radii[1], radii[1], radii[2], radii[2], radii[3], radii[3]],
                CK.ClipOp.Intersect,
                true,
              );
            } else {
              targetCanvas.clipRect(r, CK.ClipOp.Intersect, false);
            }
          }
          const inv = CK.M44.invert(targetCanvas.getTotalMatrix());
          if (inv) targetCanvas.concat(inv);
          const stamp = dispose(new CK.Paint());
          stamp.setImageFilter(backdrop);
          const snap = dispose(options.surface.makeImageSnapshot());
          targetCanvas.drawImage(snap, 0, 0, stamp);
          targetCanvas.restore();
          break;
        }
        case OP.RESTORE:
          if (maskReplayDepth === 0 && maskIsolationDepth === 0) applyMasksTo(targetCanvas);
          targetCanvas.restore();
          break;
        case OP.RESTORE_TO_COUNT:
          targetCanvas.restoreToCount?.(p.u32());
          break;
        case OP.TRANSLATE:
          targetCanvas.translate(p.f32(), p.f32());
          break;
        case OP.SCALE:
          targetCanvas.scale(p.f32(), p.f32());
          break;
        case OP.ROTATE:
          targetCanvas.rotate(p.f32(), p.f32(), p.f32());
          break;
        case OP.SKEW:
          targetCanvas.skew(p.f32(), p.f32());
          break;
        case OP.CONCAT: {
          const m = p.f32Array(9);
          targetCanvas.concat([m[0], m[3], m[6], m[1], m[4], m[7], m[2], m[5], m[8]]);
          break;
        }
        case OP.SET_FILL_STYLE:
          state.fillColor = colorU32ToF32(p.u32());
          state.fillGradient = null;
          break;
        case OP.SET_STROKE_STYLE:
          state.strokeColor = colorU32ToF32(p.u32());
          state.strokeGradient = null;
          break;
        case OP.SET_STYLE_LINEAR_GRADIENT: {
          const stroke = p.u8() !== 0;
          const start = p.f32Array(2) as [number, number];
          const end = p.f32Array(2) as [number, number];
          const grad = { type: 'linear', start, end, ...parseStyleGradientStops(p, frame) } as const;
          if (stroke) state.strokeGradient = grad;
          else state.fillGradient = grad;
          break;
        }
        case OP.SET_STYLE_RADIAL_GRADIENT: {
          const stroke = p.u8() !== 0;
          const start = p.f32Array(3) as [number, number, number];
          const end = p.f32Array(3) as [number, number, number];
          const grad = { type: 'radial', start, end, ...parseStyleGradientStops(p, frame) } as const;
          if (stroke) state.strokeGradient = grad;
          else state.fillGradient = grad;
          break;
        }
        case OP.SET_LINE_WIDTH:
          state.lineWidth = p.f32();
          break;
        case OP.SET_LINE_CAP:
          state.lineCap = p.u32();
          break;
        case OP.SET_LINE_JOIN:
          state.lineJoin = p.u32();
          break;
        case OP.SET_LINE_DASH: {
          const dashStart = p.u32();
          const dashLen = p.u32();
          state.lineDash = {
            intervals: frame.f32Pool.slice(dashStart, dashStart + dashLen),
            phase: p.f32(),
          };
          break;
        }
        case OP.CLEAR_LINE_DASH:
          state.lineDash = null;
          break;
        case OP.SET_GLOBAL_ALPHA:
          state.globalAlpha = p.f32();
          break;
        case OP.SET_ANTI_ALIAS:
          state.antiAlias = p.u8() !== 0;
          break;
        case OP.SET_BLEND_MODE:
          state.blendMode = p.u8();
          break;
        case OP.BACKDROP_ROOT_START:
        case OP.BACKDROP_ROOT_END:
          break;
        case OP.BEGIN_PATH: {
          currentPathBuilder?.delete();
          currentPathBuilder = dispose(new CK.PathBuilder());
          break;
        }
        case OP.PATH_MOVE_TO:
        case OP.PATH_LINE_TO:
        case OP.PATH_QUAD_TO:
        case OP.PATH_CUBIC_TO:
        case OP.PATH_CLOSE:
        case OP.PATH_ADD_RECT:
        case OP.PATH_ADD_RRECT:
        case OP.PATH_ADD_OVAL:
        case OP.PATH_ADD_ARC:
          applyPathPayload(CK, ensurePathBuilder(), p, entry.opcode - OP.PATH_MOVE_TO);
          break;
        case OP.FILL_PATH: {
          const path = snapshotPath();
          targetCanvas.drawPath(path, scriptPaint('fill'));
          dispose(path);
          break;
        }
        case OP.FILL_OVAL_BATCH: {
          const rectOff = p.u32();
          const rectLen = p.u32();
          const colorOff = p.u32();
          const ovals = rectLen >> 2;
          const cols = frame.rawBytes;
          const pool = frame.f32Pool;
          const groups = new Map<number, { rects: number[] }>();
          for (let i = 0; i < ovals; i++) {
            const co = colorOff + i * 4;
            const key = ((cols[co]! << 24) | (cols[co + 1]! << 16) | (cols[co + 2]! << 8) | cols[co + 3]!) >>> 0;
            let grp = groups.get(key);
            if (!grp) {
              grp = { rects: [] };
              groups.set(key, grp);
            }
            const ro = rectOff + i * 4;
            const l = pool[ro], t = pool[ro + 1], w = pool[ro + 2], h = pool[ro + 3];
            if (!Number.isFinite(l) || !Number.isFinite(t) || !Number.isFinite(w) || !Number.isFinite(h)) continue;
            grp.rects.push(l!, t!, w!, h!);
          }
          const CHUNK = 4096;
          const paint = dispose(buildScriptPaint(CK, state, 'fill', dispose));
          paint.setShader(null);
          for (const [key, grp] of groups) {
            const a8 = key & 255;
            paint.setColor(CK.Color4f(((key >>> 24) & 255) / 255, ((key >>> 16) & 255) / 255, ((key >>> 8) & 255) / 255, a8 / 255));
            paint.setAlphaf((a8 / 255) * state.globalAlpha);
            for (let start = 0; start < grp.rects.length; start += CHUNK * 4) {
              const builder = dispose(new CK.PathBuilder());
              const end = Math.min(grp.rects.length, start + CHUNK * 4);
              for (let i = start; i < end; i += 4) {
                builder.addOval(
                  CK.XYWHRect(grp.rects[i]!, grp.rects[i + 1]!, grp.rects[i + 2]!, grp.rects[i + 3]!),
                );
              }
              const path = dispose(builder.snapshot());
              targetCanvas.drawPath(path, paint);
            }
          }
          break;
        }
        case OP.STROKE_PATH: {
          const path = snapshotPath();
          targetCanvas.drawPath(path, scriptPaint('stroke'));
          dispose(path);
          break;
        }
        case OP.CLIP_PATH: {
          const antiAlias = p.u8() !== 0;
          const fillType = p.u8();
          const path = snapshotPath();
          path.setFillType?.(mapFillType(CK, fillType));
          targetCanvas.clipPath(path, CK.ClipOp.Intersect, antiAlias);
          dispose(path);
          break;
        }
        case OP.CLEAR:
          targetCanvas.clear(CK.Color4f(p.f32(), p.f32(), p.f32(), p.f32()));
          break;
        case OP.PAINT:
          targetCanvas.drawPaint(buildPaintById(CK, frame, p.u32(), dispose));
          break;
        case OP.RECT:
          targetCanvas.drawRect(ckRect(CK, readRect4(p)), buildPaintById(CK, frame, p.u32(), dispose));
          break;
        case OP.R_RECT: {
          const rect = readRect4(p);
          const radii = p.f32Array(8);
          targetCanvas.drawRRect(ckRRect(rect, radii), buildPaintById(CK, frame, p.u32(), dispose));
          break;
        }
        case OP.D_RRECT: {
          const outer = readDRRect(p);
          const inner = readDRRect(p);
          targetCanvas.drawDRRect(
            ckRRect(outer.rect, outer.radii),
            ckRRect(inner.rect, inner.radii),
            buildPaintById(CK, frame, p.u32(), dispose),
          );
          break;
        }
        case OP.OVAL:
          targetCanvas.drawOval(ckRect(CK, readRect4(p)), buildPaintById(CK, frame, p.u32(), dispose));
          break;
        case OP.CIRCLE:
          targetCanvas.drawCircle(p.f32(), p.f32(), p.f32(), buildPaintById(CK, frame, p.u32(), dispose));
          break;
        case OP.ARC: {
          const rect = readRect4(p);
          const arcStart = p.f32();
          const sweep = p.f32();
          const useCenter = p.u8() !== 0;
          targetCanvas.drawArc(ckRect(CK, rect), arcStart, sweep, useCenter, buildPaintById(CK, frame, p.u32(), dispose));
          break;
        }
        case OP.LINE:
          targetCanvas.drawLine(p.f32(), p.f32(), p.f32(), p.f32(), buildPaintById(CK, frame, p.u32(), dispose));
          break;
        case OP.POINTS: {
          const mode = p.u32();
          const pointStart = p.u32();
          const pointsLen = p.u32();
          targetCanvas.drawPoints(mapPointMode(CK, mode), frame.f32Pool.slice(pointStart, pointStart + pointsLen), buildPaintById(CK, frame, p.u32(), dispose));
          break;
        }
        case OP.DRAW_PATH: {
          const path = buildPathById(CK, frame, p.u32(), framePathCache, dispose);
          targetCanvas.drawPath(path, buildPaintById(CK, frame, p.u32(), dispose));
          break;
        }
        case OP.FILL_PATTERN: {
          const pathId = p.u32();
          const subtree = p.u32();
          const tile = readRect4(p);
          const pt = [p.f32(), p.f32(), p.f32(), p.f32(), p.f32(), p.f32()];
          const opacity = p.f32();
          const rasterizeFlag = p.u8();
          const rasterizeAt = rasterizeFlag ? [p.f32(), p.f32()] : null;
          const ctm = targetCanvas.getTotalMatrix();
          const ptM = Float32Array.of(pt[0], pt[1], 0, pt[2], pt[3], 0, pt[4], pt[5], 1);
          const m = CK.Matrix.multiply(ctm as unknown as number[], ptM);
          const sx = Math.sqrt(m[0] * m[0] + m[3] * m[3]);
          const sy = Math.sqrt(m[1] * m[1] + m[4] * m[4]);
          if (!(sx > 0) || !(sy > 0) || tile.width <= 0 || tile.height <= 0 || opacity <= 0) break;
          const [sxT, syT] = rasterizeAt
            ? [rasterizeAt[0] / tile.width, rasterizeAt[1] / tile.height]
            : [sx, sy];
          const { tilePicture, shader } = recordTilePicture(subtree, tile, sxT, syT, ptM);
          if (shader) {
            const paint = dispose(new CK.Paint());
            paint.setAlphaf(opacity);
            paint.setShader(dispose(shader));
            targetCanvas.drawPath(buildPathById(CK, frame, pathId, framePathCache, dispose), paint);
          }
          tilePicture.delete();
          break;
        }
        case OP.STROKE_PATTERN: {
          const pathId = p.u32();
          const subtree = p.u32();
          const tile = readRect4(p);
          const pt = [p.f32(), p.f32(), p.f32(), p.f32(), p.f32(), p.f32()];
          const opacity = p.f32();
          const strokeW = p.f32();
          const strokeCap = p.u8();
          const strokeJoin = p.u8();
          const strokeMiter = p.f32();
          const ctm = targetCanvas.getTotalMatrix();
          const ptM = Float32Array.of(pt[0], pt[1], 0, pt[2], pt[3], 0, pt[4], pt[5], 1);
          const m = CK.Matrix.multiply(ctm as unknown as number[], ptM);
          const sx = Math.sqrt(m[0] * m[0] + m[3] * m[3]);
          const sy = Math.sqrt(m[1] * m[1] + m[4] * m[4]);
          if (!(sx > 0) || !(sy > 0) || tile.width <= 0 || tile.height <= 0 || opacity <= 0) break;
          const { tilePicture, shader } = recordTilePicture(subtree, tile, sx, sy, ptM);
          if (shader) {
            const paint = dispose(new CK.Paint());
            paint.setAlphaf(opacity);
            paint.setShader(dispose(shader));
            paint.setStyle(CK.PaintStyle.Stroke);
            paint.setStrokeWidth(strokeW);
            paint.setStrokeCap([CK.StrokeCap.Butt, CK.StrokeCap.Round, CK.StrokeCap.Square][strokeCap] ?? CK.StrokeCap.Butt);
            paint.setStrokeJoin([CK.StrokeJoin.Miter, CK.StrokeJoin.Round, CK.StrokeJoin.Bevel][strokeJoin] ?? CK.StrokeJoin.Miter);
            paint.setStrokeMiter(strokeMiter);
            targetCanvas.drawPath(buildPathById(CK, frame, pathId, framePathCache, dispose), paint);
          }
          tilePicture.delete();
          break;
        }
        case OP.IMAGE: {
          const image = readImageRef(p, frame);
          const x = p.f32();
          const y = p.f32();
          const paintId = p.u32();
          const ckImage = requireFrameImage(image, resolveFrameImage);
          targetCanvas.drawImage(ckImage, x, y, paintId === NO_PAINT ? null : buildPaintById(CK, frame, paintId, dispose));
          if (image.type === 'generated') ckImage.delete();
          break;
        }
        case OP.IMAGE_RECT: {
          const image = readImageRef(p, frame);
          const hasSrc = p.u8() !== 0;
          const src = readRect4(p);
          const dst = readRect4(p);
          const paintId = p.u32();
          const ckImage = requireFrameImage(image, resolveFrameImage);
          const sourceRect = hasSrc ? ckRect(CK, src) : imageBounds(CK, ckImage);
          targetCanvas.drawImageRect(ckImage, sourceRect, ckRect(CK, dst), paintId === NO_PAINT ? dispose(new CK.Paint()) : buildPaintById(CK, frame, paintId, dispose));
          if (image.type === 'generated') ckImage.delete();
          break;
        }
        case OP.LOTTIE_RECT: {
          const bundleId = frame.strings[p.u32()] ?? '';
          const lottieFrame = p.f32();
          const dst = readRect4(p);
          const anim = resolveLottieAnimation(CK, bundleId);
          if (!anim) {
            throw new MediaValidationError(
              'lottie',
              bundleId,
              `resolveLottieAnimation returned null for bundleId="${bundleId}"`,
            );
          }
          anim.seekFrame(lottieFrame, undefined);
          const dstRect = ckRect(CK, dst);
          targetCanvas.save();
          targetCanvas.clipRect(dstRect, CK.ClipOp.Intersect, false);
          anim.render(targetCanvas, dstRect);
          targetCanvas.restore();
          break;
        }
        case OP.RUNTIME_EFFECT:
          drawRuntimeEffect(CK, targetCanvas, frame, p, executeRangeIsolated, executeSubtreeIsolated, resolveFrameImage, dispose);
          break;
        case OP.REPLAY_RANGE:
          executeRange(p.u32(), p.u32());
          break;
        case OP.DRAW_SUBTREE_PICTURE:
          const subtree = p.u32();
          const x = p.f32();
          const y = p.f32();
          targetCanvas.save();
          targetCanvas.translate(x, y);
          executeSubtreeIsolated(targetCanvas, subtree);
          targetCanvas.restore();
          break;
        case OP.MASK_CLIP: {
          const subtree = p.u32();
          const kind = p.u8();
          const region = readRect4(p);
          const fw = options.surface?.width() ?? 0;
          const fh = options.surface?.height() ?? 0;
          if (fw <= 0 || fh <= 0) break;
          const off = dispose(CK.MakeSurface(fw, fh));
          if (!off) break;
          const mc = off.getCanvas();
          mc.concat(targetCanvas.getTotalMatrix());
          mc.clipRect(
            [region.x, region.y, region.x + region.width, region.y + region.height],
            CK.ClipOp.Intersect,
            true,
          );
          maskReplayDepth++;
          try {
            executeSubtreeOnCanvas(mc, subtree);
          } finally {
            maskReplayDepth--;
          }
          const pix = mc.readPixels(0, 0, {
            width: fw,
            height: fh,
            colorType: CK.ColorType.RGBA_8888,
            alphaType: CK.AlphaType.Premul,
            colorSpace: CK.ColorSpace.SRGB,
          });
          if (!pix) break;
          const buf = new Uint8Array(fw * fh * 4);
          for (let i = 0; i < fw * fh; i++) {
            const r = pix[i * 4], g = pix[i * 4 + 1], b = pix[i * 4 + 2], a = pix[i * 4 + 3];
            const v = kind === 1 ? a : Math.min(255, Math.round(r * 0.2126 + g * 0.7152 + b * 0.0722));
            buf[i * 4 + 3] = v;
          }
          const img = dispose(CK.MakeImage(
            {
              width: fw,
              height: fh,
              colorType: CK.ColorType.RGBA_8888,
              alphaType: CK.AlphaType.Premul,
              colorSpace: CK.ColorSpace.SRGB,
            },
            buf,
            fw * 4,
          ));
          if (img && maskIsolationDepth === 0) maskStack.push(img);
          break;
        }
        default:
          throw new Error(`Unsupported DrawOp opcode ${entry.opcode}`);
      }
    };

    executeRange(start, len);
  };

  const executeRangeOnCanvas: ExecuteRangeOnCanvas = (targetCanvas, start, len) => {
    executeOpsOnCanvas(targetCanvas, frame.ops, entries, start, len);
  };

  const executeSubtreeOnCanvas: ExecuteSubtreeOnCanvas = (targetCanvas, subtree) => {
    const opBytes = frame.subtrees[subtree];
    if (!opBytes) return;
    let opEntries = subtreeEntries.get(subtree);
    if (!opEntries) {
      opEntries = parseOps(opBytes);
      subtreeEntries.set(subtree, opEntries);
    }
    executeOpsOnCanvas(targetCanvas, opBytes, opEntries, 0, opEntries.length);
  };

  try {
    executeRangeOnCanvas(ckCanvas, 0, entries.length);
  } finally {
    try { options.surface?.flush?.(); } catch { /* ignore CanvasKit cleanup flush failures */ }
    for (let i = frameDisposables.length - 1; i >= 0; i--) {
      try { frameDisposables[i].delete(); } catch { /* already freed by CanvasKit */ }
    }
    frameDisposables.length = 0;
    framePathCache.clear();
    for (const image of transientImageCache.values()) {
      try { image.delete?.(); } catch { /* ignore CanvasKit cleanup failures */ }
    }
    transientImageCache.clear();
  }
}

