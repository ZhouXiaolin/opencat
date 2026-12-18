
import type {
  BlendMode,
  BlurStyle,
  Canvas,
  CanvasKit,
  ClipOp,
  ColorChannel,
  ColorFilter,
  ColorSpace,
  EmbindEnumEntity,
  FillType,
  FilterMode,
  Image,
  ImageFilter,
  MaskFilter,
  MipmapMode,
  Paint,
  PaintStyle,
  Path,
  PathBuilder,
  PathEffect,
  PointMode,
  Rect,
  ManagedSkottieAnimation,
  RuntimeEffect,
  Shader,
  StrokeCap,
  StrokeJoin,
  TextureSource,
  TileMode,
  Surface,
} from 'canvaskit-wasm';
import { getBlobBytes, getSkottieBundleAssets } from '../wasm';
import { BLEND_MODE, PATH_OP_SUB, PATH_OP_F32_WIDTHS } from '../generated/ocir-schema.generated';
import {
  type Rect4,
  type Range,
  type DecodedFrame,
  type DecodedImageRef,
  type FillSpec,
  type GradientFillSpec,
  type PaintSpec,
  type ImageFilterSpec,
  type FilterChainSpec,
  type FilterInputSpec,
  type ColorFilterSpec,
  type MaskFilterSpec,
  type PathEffectSpec,
  type PathSpec,
  type PathCommand,
  type ChildRef,
  type ShaderSpec,
  type RuntimeEffectSpec,
  type ExecuteRangeOnCanvas,
  type ExecuteSubtreeOnCanvas,
  type Payload,
  MediaValidationError,
  generatedImageRgba,
  generatedImageCanvas,
  NO_PAINT,
} from './decode';
import { getCachedVideoFrameRgba, getCachedVideoFrameSource } from '../media/video-frame-injector';

export type CanvasKitEnum =
  | BlendMode
  | BlurStyle
  | ClipOp
  | FillType
  | FilterMode
  | PaintStyle
  | PointMode
  | StrokeCap
  | StrokeJoin
  | TileMode;

const BLEND_MODE_NAMES: readonly string[] = (() => {
  const pascal = (s: string): string =>
    s.split('_').map((p) => p.charAt(0).toUpperCase() + p.slice(1).toLowerCase()).join('');
  return Object.entries(BLEND_MODE)
    .sort(([, a], [, b]) => a - b)
    .map(([key]) => pascal(key));
})();

const lottieCache = new Map<string, ManagedSkottieAnimation>();

export type RenderState = {
  fillColor: [number, number, number, number];
  strokeColor: [number, number, number, number];
  fillGradient: StyleGradientSpec | null;
  strokeGradient: StyleGradientSpec | null;
  lineWidth: number;
  lineCap: number;
  lineJoin: number;
  lineDash: { intervals: number[] | Float32Array; phase: number } | null;
  globalAlpha: number;
  blendMode: number;
  antiAlias: boolean;
};

export type StyleGradientSpec =
  | { type: 'linear'; start: [number, number]; end: [number, number]; stops: number[]; colors: number[][] }
  | { type: 'radial'; start: [number, number, number]; end: [number, number, number]; stops: number[]; colors: number[][] };

const staticImageCache = new Map<string, Image>();
const svgImageCache = new Map<string, HTMLImageElement>();

export async function warmStaticSvgImage(assetId: string): Promise<void> {
  if (svgImageCache.has(assetId) || staticImageCache.has(assetId)) return;
  const bytes = getBlobBytes(assetId);
  if (!bytes || bytes[0] !== 0x3c /* '<' */) return;
  const url = URL.createObjectURL(new Blob([bytes as BlobPart], { type: 'image/svg+xml' }));
  try {
    const img = new Image();
    img.src = url;
    await img.decode();
    svgImageCache.set(assetId, img);
  } catch {
  } finally {
    URL.revokeObjectURL(url);
  }
}
const effectCache = new Map<bigint, RuntimeEffect>();
export function initialRenderState(): RenderState {
  return {
    fillColor: [0, 0, 0, 1],
    strokeColor: [0, 0, 0, 1],
    fillGradient: null,
    strokeGradient: null,
    lineWidth: 1,
    lineCap: 0,
    lineJoin: 0,
    lineDash: null,
    globalAlpha: 1,
    blendMode: 3,
    antiAlias: true,
  };
}

export type Dispose = <T extends { delete?: () => void } | null | undefined>(obj: T) => T;

export function buildPaintById(CK: CanvasKit, frame: DecodedFrame, paintId: number, dispose: Dispose): Paint {
  return buildPaint(CK, frame.paints[paintId], 1, dispose);
}

export function buildPaint(CK: CanvasKit, spec: PaintSpec | undefined, alpha: number, dispose: Dispose): Paint {
  const paint = new CK.Paint();
  dispose(paint);
  if (!spec) return paint;
  paint.setAntiAlias(spec.antiAlias);
  paint.setStyle(mapPaintStyle(CK, spec.style));
  paint.setBlendMode(mapBlendMode(CK, spec.blendMode));
  applyFill(CK, paint, spec.fill, alpha, dispose);
  if (spec.stroke) {
    paint.setStrokeWidth(spec.stroke.width);
    paint.setStrokeCap(mapStrokeCap(CK, spec.stroke.cap));
    paint.setStrokeJoin(mapStrokeJoin(CK, spec.stroke.join));
    paint.setStrokeMiter(spec.stroke.miterLimit);
  }
  if (spec.imageFilter) paint.setImageFilter(buildImageFilter(CK, spec.imageFilter, dispose));
  if (spec.colorFilter) paint.setColorFilter(buildColorFilter(CK, spec.colorFilter, dispose));
  if (spec.maskFilter) paint.setMaskFilter(buildMaskFilter(CK, spec.maskFilter, dispose));
  if (spec.pathEffect) paint.setPathEffect(buildPathEffect(CK, spec.pathEffect, dispose));
  return paint;
}

export function buildScriptPaint(CK: CanvasKit, state: RenderState, style: 'fill' | 'stroke', dispose: Dispose): Paint {
  const paint = new CK.Paint();
  dispose(paint);
  const gradient = style === 'fill' ? state.fillGradient : state.strokeGradient;
  if (gradient) {
    paint.setShader(buildStyleGradientShader(CK, gradient, dispose));
    paint.setAlphaf(state.globalAlpha);
  } else {
    const color = [...(style === 'fill' ? state.fillColor : state.strokeColor)] as [number, number, number, number];
    color[3] *= state.globalAlpha;
    paint.setColor(CK.Color4f(color[0], color[1], color[2], color[3]));
  }
  paint.setAntiAlias(state.antiAlias);
  paint.setStyle(style === 'fill' ? CK.PaintStyle.Fill : CK.PaintStyle.Stroke);
  paint.setBlendMode(mapBlendMode(CK, state.blendMode));
  if (style === 'stroke') {
    paint.setStrokeWidth(state.lineWidth);
    paint.setStrokeCap(mapLineCap(CK, state.lineCap));
    paint.setStrokeJoin(mapLineJoin(CK, state.lineJoin));
    if (state.lineDash) {
      paint.setPathEffect(dispose(CK.PathEffect.MakeDash(state.lineDash.intervals as number[], state.lineDash.phase)));
    }
  }
  return paint;
}

export function parseStyleGradientStops(p: Payload, frame: DecodedFrame): { stops: number[]; colors: number[][] } {
  const poolStart = p.u32();
  const len = p.u32();
  const count = Math.floor(len / 5);
  if (poolStart + len > frame.f32Pool.length) {
    throw new Error(`SetStyleGradient f32_pool out of bounds (${poolStart}+${len} > ${frame.f32Pool.length})`);
  }
  const stops: number[] = [];
  const colors: number[][] = [];
  for (let i = 0; i < count; i++) {
    const o = poolStart + i * 5;
    stops.push(frame.f32Pool[o]);
    colors.push([
      frame.f32Pool[o + 1] / 255,
      frame.f32Pool[o + 2] / 255,
      frame.f32Pool[o + 3] / 255,
      frame.f32Pool[o + 4] / 255,
    ]);
  }
  return { stops, colors };
}

export function buildStyleGradientShader(CK: CanvasKit, grad: StyleGradientSpec, dispose: Dispose): Shader {
  const colors = grad.colors.map((c) => CK.Color4f(c[0], c[1], c[2], c[3]));
  if (grad.type === 'linear') {
    return dispose(CK.Shader.MakeLinearGradient(grad.start, grad.end, colors, grad.stops, CK.TileMode.Clamp, undefined, 1));
  }
  return dispose(CK.Shader.MakeTwoPointConicalGradient(
    [grad.start[0], grad.start[1]], grad.start[2],
    [grad.end[0], grad.end[1]], grad.end[2],
    colors, grad.stops, CK.TileMode.Clamp, undefined, 1,
  ));
}

export function applyFill(CK: CanvasKit, paint: Paint, fill: FillSpec, alpha: number, dispose: Dispose): void {
  if (fill.type === 'solid') {
    paint.setColor(CK.Color4f(fill.color[0], fill.color[1], fill.color[2], fill.color[3] * alpha));
    paint.setShader(null);
    return;
  }
  const shader = buildShader(CK, fill, dispose);
  if (!shader) {
    paint.setShader(null);
    return;
  }
  dispose(shader);
  paint.setShader(shader);
}

export function buildShader(CK: CanvasKit, fill: GradientFillSpec | ShaderSpec, dispose: Dispose): Shader | null {
  const localMatrix = 'localMatrix' in fill && fill.localMatrix ? fill.localMatrix : undefined;
  if (fill.type === 'turbulence') {
    return buildTurbulenceShader(CK, fill, dispose);
  }
  const gradFlags = 'interpolatePremul' in fill ? fill.interpolatePremul : 1;
  if (fill.type === 'sweepGradient') {
    return CK.Shader.MakeSweepGradient(
      fill.center[0],
      fill.center[1],
      fill.colors.map((c) => CK.Color4f(c[0], c[1], c[2], c[3])),
      fill.stops,
      mapTileMode(CK, fill.tileMode),
      localMatrix as any,
      gradFlags,
      fill.startAngle,
      fill.endAngle,
    );
  }
  if (fill.type === 'linearGradient') {    return CK.Shader.MakeLinearGradient(
      'from' in fill ? fill.from : fill.start,
      'to' in fill ? fill.to : fill.end,
      fill.colors.map((c) => CK.Color4f(c[0], c[1], c[2], c[3])),
      fill.stops,
      mapTileMode(CK, 'tileMode' in fill ? fill.tileMode : 0),
      localMatrix as any,
      gradFlags,
    );
  }
  if ('focal' in fill && fill.focal) {
    const [fx, fy, fr] = fill.focal;
    return CK.Shader.MakeTwoPointConicalGradient(
      [fx, fy],
      fr,
      fill.center,
      fill.radius,
      fill.colors.map((c) => CK.Color4f(c[0], c[1], c[2], c[3])),
      fill.stops,
      mapTileMode(CK, 'tileMode' in fill ? fill.tileMode : 0),
      localMatrix as any,
      gradFlags,
    );
  }
  return CK.Shader.MakeRadialGradient(
    fill.center,
    fill.radius,
    fill.colors.map((c) => CK.Color4f(c[0], c[1], c[2], c[3])),
    fill.stops,
    mapTileMode(CK, 'tileMode' in fill ? fill.tileMode : 0),
    localMatrix as any,
    gradFlags,
  );
}

export function buildTurbulenceShader(CK: CanvasKit, fill: Extract<FillSpec, { type: 'turbulence' }>, dispose: Dispose): Shader | null {
  if (!fill.tile) return null;
  const tw = Math.round(fill.tile[0]);
  const th = Math.round(fill.tile[1]);
  if (tw <= 0 || th <= 0) return null;
  const surface = CK.MakeSurface(tw, th);
  if (!surface) return null;
  let shader: Shader | null = null;
  try {
    const noise = dispose(CK.Shader.MakeTurbulence(
      fill.baseFrequency[0],
      fill.baseFrequency[1],
      fill.numOctaves,
      fill.seed,
      tw,
      th,
    ));
    const tilePaint = dispose(new CK.Paint());
    tilePaint.setShader(noise);
    surface.getCanvas().drawPaint(tilePaint);
    const tile = surface.makeImageSnapshot();
    if (tile) {
      dispose(tile);
      shader = tile.makeShaderOptions(
        CK.TileMode.Repeat,
        CK.TileMode.Repeat,
        CK.FilterMode.Nearest,
        CK.MipmapMode.None,
        CK.Matrix.translated(fill.origin[0], fill.origin[1]) as any,
      );
    }
  } finally {
    surface.delete();
  }
  return shader;
}

export function buildImageFilter(CK: CanvasKit, spec: ImageFilterSpec, dispose: Dispose): ImageFilter | null {
  if (spec.type === 'blur') {
    return dispose(CK.ImageFilter.MakeBlur(
      spec.sigmaX,
      spec.sigmaY,
      spec.decal ? CK.TileMode.Decal : CK.TileMode.Clamp,
      null,
    ));
  }
  if (spec.type === 'dropShadow') {
    const make = spec.keepContent
      ? CK.ImageFilter.MakeDropShadow
      : CK.ImageFilter.MakeDropShadowOnly;
    return dispose(make(
      spec.dx,
      spec.dy,
      spec.sigmaX,
      spec.sigmaY,
      CK.Color4f(spec.color[0], spec.color[1], spec.color[2], spec.color[3]),
      null,
    ));
  }
  if (spec.type === 'colorFilter') return dispose(CK.ImageFilter.MakeColorFilter(buildColorFilter(CK, spec.filter, dispose), null));
  if (spec.type === 'chain') return buildFilterChains(CK, spec.chains, dispose);
  return dispose(CK.ImageFilter.MakeCompose(buildImageFilter(CK, spec.outer, dispose), buildImageFilter(CK, spec.inner, dispose)));
}


const SOURCE_ALPHA_MATRIX = [
  0.0, 0.0, 0.0, 0.0, 0.0,
  0.0, 0.0, 0.0, 0.0, 0.0,
  0.0, 0.0, 0.0, 0.0, 0.0,
  0.0, 0.0, 0.0, 1.0, 0.0,
];

function buildFilterChains(CK: CanvasKit, chains: FilterChainSpec[], dispose: Dispose): ImageFilter {
  let acc = buildFilterChain(CK, chains[chains.length - 1], dispose);
  for (let i = chains.length - 2; i >= 0; i--) {
    acc = dispose(CK.ImageFilter.MakeCompose(acc, buildFilterChain(CK, chains[i], dispose)));
  }
  return acc;
}

function buildFilterChain(CK: CanvasKit, chain: FilterChainSpec, dispose: Dispose): ImageFilter {
  if (chain.primitives.length === 0) throw new Error('svg filter chain has no primitives');
  return buildFilterPrim(CK, chain, chain.output, true, dispose);
}

function buildFilterInput(
  CK: CanvasKit,
  chain: FilterChainSpec,
  input: FilterInputSpec,
  wantSrgb: boolean,
  dispose: Dispose,
): ImageFilter | null {
  if (input.type === 'sourceGraphic') {
    if (wantSrgb) return null;
    return dispose(CK.ImageFilter.MakeColorFilter(dispose(CK.ColorFilter.MakeSRGBToLinearGamma()), null));
  }
  if (input.type === 'sourceAlpha') {
    let f: ImageFilter = dispose(
      CK.ImageFilter.MakeColorFilter(
        dispose(CK.ColorFilter.MakeMatrix(SOURCE_ALPHA_MATRIX)),
        null,
      ),
    );
    if (!wantSrgb) {
      f = dispose(CK.ImageFilter.MakeColorFilter(dispose(CK.ColorFilter.MakeSRGBToLinearGamma()), f));
    }
    return f;
  }
  return buildFilterPrim(CK, chain, input.index, wantSrgb, dispose);
}

function buildFilterPrim(
  CK: CanvasKit,
  chain: FilterChainSpec,
  idx: number,
  outSrgb: boolean,
  dispose: Dispose,
): ImageFilter {
  const p = chain.primitives[idx];
  if (!p) throw new Error(`svg filter prim ${idx} out of range`);
  const region = chain.sourceCrop;
  if (p.crop && region && !rectClose(p.crop, region)) {
    throw new Error(`svg filter prim subregion not supported on web (${p.crop.join(',')})`);
  }
  const inputOf = (i: FilterInputSpec) => buildFilterInput(CK, chain, i, p.srgb, dispose);
  let nativeSrgb = p.srgb;
  let inner: ImageFilter | null;
  switch (p.kind.type) {
    case 'blend':
      inner = dispose(CK.ImageFilter.MakeBlend(mapBlendMode(CK, p.kind.mode), inputOf(p.kind.in2), inputOf(p.kind.in1)));
      break;
    case 'colorMatrix':
      inner = dispose(CK.ImageFilter.MakeColorFilter(dispose(CK.ColorFilter.MakeMatrix(p.kind.rowMajor)), inputOf(p.kind.input)));
      break;
    case 'componentTransfer':
      throw new Error('svg feComponentTransfer is not replayed on web yet');
    case 'composite': {
      const op = p.kind.op;
      if (op > 5) throw new Error(`svg feComposite arithmetic (op ${op}) is not replayed on web yet`);
      const modes = ['SrcOver', 'SrcIn', 'SrcOut', 'SrcATop', 'Xor', 'Plus'] as const;
      inner = dispose(
        CK.ImageFilter.MakeBlend(
          CK.BlendMode[modes[op] as keyof typeof CK.BlendMode] as EmbindEnumEntity,
          inputOf(p.kind.in2),
          inputOf(p.kind.in1),
        ),
      );
      break;
    }
    case 'convolveMatrix':
      throw new Error('svg feConvolveMatrix is not replayed on web yet');
    case 'diffuseLighting':
    case 'specularLighting':
      throw new Error(`svg ${p.kind.type} is not replayed on web yet`);
    case 'displacementMap':
      inner = dispose(
        CK.ImageFilter.MakeDisplacementMap(
          filterChannel(CK, p.kind.xChannel),
          filterChannel(CK, p.kind.yChannel),
          p.kind.scale,
          inputOf(p.kind.in2),
          inputOf(p.kind.input),
        ),
      );
      break;
    case 'dropShadow':
      inner = dispose(
        CK.ImageFilter.MakeDropShadow(
          p.kind.dx,
          p.kind.dy,
          p.kind.sigmaX,
          p.kind.sigmaY,
          CK.Color4f(p.kind.color[0], p.kind.color[1], p.kind.color[2], p.kind.color[3]),
          inputOf(p.kind.input),
        ),
      );
      break;
    case 'flood':
      nativeSrgb = true;
      inner = dispose(CK.ImageFilter.MakeShader(dispose(CK.Shader.MakeColor(CK.Color4f(p.kind.color[0], p.kind.color[1], p.kind.color[2], p.kind.color[3]), null as unknown as ColorSpace))));
      break;
    case 'gaussianBlur':
      inner = dispose(CK.ImageFilter.MakeBlur(p.kind.sigmaX, p.kind.sigmaY, CK.TileMode.Decal, inputOf(p.kind.input)));
      break;
    case 'merge': {
      if (p.kind.inputs.length === 0) throw new Error('svg feMerge has no inputs');
      let acc: ImageFilter | null = inputOf(p.kind.inputs[0]);
      for (let i = 1; i < p.kind.inputs.length; i++) {
        acc = dispose(CK.ImageFilter.MakeBlend(CK.BlendMode.SrcOver, acc, inputOf(p.kind.inputs[i])));
      }
      inner = acc;
      break;
    }
    case 'morphology':
      inner = p.kind.erode
        ? dispose(CK.ImageFilter.MakeErode(p.kind.radiusX, p.kind.radiusY, inputOf(p.kind.input)))
        : dispose(CK.ImageFilter.MakeDilate(p.kind.radiusX, p.kind.radiusY, inputOf(p.kind.input)));
      break;
    case 'offset':
      inner = dispose(CK.ImageFilter.MakeOffset(p.kind.dx, p.kind.dy, inputOf(p.kind.input)));
      break;
    case 'tile':
    case 'image':
      throw new Error(`svg fe${p.kind.type} is not replayed on web yet`);
    case 'turbulence':
      throw new Error('svg feTurbulence inside a filter chain is not replayed on web yet');
  }
  inner = inner as ImageFilter;
  if (nativeSrgb === outSrgb) return inner;
  const gamma = nativeSrgb
    ? dispose(CK.ColorFilter.MakeSRGBToLinearGamma())
    : dispose(CK.ColorFilter.MakeLinearToSRGBGamma());
  return dispose(CK.ImageFilter.MakeColorFilter(gamma, inner));
}

function filterChannel(CK: CanvasKit, c: number): ColorChannel {
  const names = ['Red', 'Green', 'Blue', 'Alpha'] as const;
  const name = names[c] ?? 'Alpha';
  return CK.ColorChannel[name as keyof typeof CK.ColorChannel] as ColorChannel;
}

function rectClose(a: [number, number, number, number], b: [number, number, number, number]): boolean {
  const eps = 1e-3;
  return Math.abs(a[0] - b[0]) < eps && Math.abs(a[1] - b[1]) < eps
    && Math.abs(a[2] - b[2]) < eps && Math.abs(a[3] - b[3]) < eps;
}

export function buildColorFilter(CK: CanvasKit, spec: ColorFilterSpec, dispose: Dispose): ColorFilter {
  if (spec.type === 'matrix') return dispose(CK.ColorFilter.MakeMatrix(spec.matrix));
  if (spec.type === 'blendColor') return dispose(CK.ColorFilter.MakeBlend(CK.Color4f(spec.color[0], spec.color[1], spec.color[2], spec.color[3]), mapBlendMode(CK, spec.mode)));
  if (spec.type === 'linearToSrgbGamma') return dispose(CK.ColorFilter.MakeLinearToSRGBGamma());
  return dispose(CK.ColorFilter.MakeSRGBToLinearGamma());
}

export function buildMaskFilter(CK: CanvasKit, spec: MaskFilterSpec, dispose: Dispose): MaskFilter {
  return dispose(CK.MaskFilter.MakeBlur(mapBlurStyle(CK, spec.style), spec.sigma, spec.respectCtm));
}

export function buildPathEffect(CK: CanvasKit, spec: PathEffectSpec, dispose: Dispose): PathEffect {
  return dispose(CK.PathEffect.MakeDash(spec.intervals as number[], spec.phase));
}

export function buildPathById(CK: CanvasKit, frame: DecodedFrame, id: number, pathCache: Map<number, Path>, dispose: Dispose): Path {
  const cached = pathCache.get(id);
  if (cached) return cached;
  const spec = frame.paths[id];
  if (!spec) throw new Error(`Missing path ${id}`);
  const builder = dispose(new CK.PathBuilder());
  for (const op of spec.ops) applyPathCommand(CK, builder, op);
  const path = dispose(builder.snapshot());
  path.setFillType?.(mapFillType(CK, spec.fillType));
  pathCache.set(id, path);
  return path;
}

export function applyPathPayload(CK: CanvasKit, builder: PathBuilder, payload: Payload, kind: number): void {
  const width = PATH_OP_F32_WIDTHS[kind] ?? 0;
  applyPathCommand(CK, builder, { kind, values: payload.f32Array(width) });
}

export function applyPathCommand(CK: CanvasKit, builder: PathBuilder, op: PathCommand): void {
  const v = op.values;
  switch (op.kind) {
    case PATH_OP_SUB.MOVE_TO:
      builder.moveTo(v[0], v[1]);
      break;
    case PATH_OP_SUB.LINE_TO:
      builder.lineTo(v[0], v[1]);
      break;
    case PATH_OP_SUB.QUAD_TO:
      builder.quadTo(v[0], v[1], v[2], v[3]);
      break;
    case PATH_OP_SUB.CUBIC_TO:
      builder.cubicTo(v[0], v[1], v[2], v[3], v[4], v[5]);
      break;
    case PATH_OP_SUB.CLOSE:
      builder.close();
      break;
    case PATH_OP_SUB.ADD_RECT:
      builder.addRect(CK.XYWHRect(v[0], v[1], v[2], v[3]));
      break;
    case PATH_OP_SUB.ADD_RRECT:
      builder.addRRect(CK.RRectXY(CK.XYWHRect(v[0], v[1], v[2], v[3]), v[4], v[4]));
      break;
    case PATH_OP_SUB.ADD_OVAL:
      builder.addOval(CK.XYWHRect(v[0], v[1], v[2], v[3]));
      break;
    case PATH_OP_SUB.ADD_ARC: {
      const deg = 180 / Math.PI;
      builder.arcToOval(CK.XYWHRect(v[0], v[1], v[2], v[3]), v[4] * deg, v[5] * deg, false);
      break;
    }
    default:
      throw new Error(`Unsupported PathOp ${op.kind}`);
  }
}

export function resolveLottieAnimation(CK: CanvasKit, bundleId: string): ManagedSkottieAnimation | null {
  const cached = lottieCache.get(bundleId);
  if (cached) return cached;
  const bytes = getBlobBytes(bundleId);
  if (!bytes) return null;
  const json = new TextDecoder().decode(bytes);
  const rawAssets = getSkottieBundleAssets(bundleId);
  const assets: Record<string, ArrayBuffer> = {};
  for (const [key, val] of Object.entries(rawAssets)) {
    const copy = new ArrayBuffer(val.byteLength);
    new Uint8Array(copy).set(val);
    assets[key] = copy;
  }
  const anim = CK.MakeManagedAnimation(json, assets);
  if (!anim) return null;
  lottieCache.set(bundleId, anim);
  return anim;
}

export function resolveImage(
  CK: CanvasKit,
  image: DecodedImageRef,
  surface: Surface | undefined,
  transientImageCache: Map<string, Image>,
): Image | null {
  if (image.type === 'static') {
    const existing = staticImageCache.get(image.assetId);
    if (existing) return existing;
    const bytes = getBlobBytes(image.assetId);
    if (!bytes) return null;
    if (bytes[0] === 0x3c /* '<' */) {
      const img = svgImageCache.get(image.assetId);
      if (!img) return null;
      const ckImage = CK.MakeImageFromCanvasImageSource(img as unknown as HTMLCanvasElement);
      if (ckImage) staticImageCache.set(image.assetId, ckImage);
      return ckImage;
    }
    const ckImage = CK.MakeImageFromEncoded(bytes);
    if (ckImage) staticImageCache.set(image.assetId, ckImage);
    return ckImage;
  }

  if (image.type === 'generated') {
    const key = `${image.id}`;
    const gpuCanvas = generatedImageCanvas.get(key);
    if (gpuCanvas) {
      const ckImage = CK.MakeImageFromCanvasImageSource(gpuCanvas.canvas);
      generatedImageCanvas.delete(key);
      return ckImage;
    }
    const rgba = generatedImageRgba.get(key);
    if (!rgba) return null;
    const ckImage = CK.MakeImage(
      {
        width: rgba.width,
        height: rgba.height,
        colorType: CK.ColorType.RGBA_8888,
        alphaType: CK.AlphaType.Unpremul,
        colorSpace: CK.ColorSpace.SRGB,
      },
      rgba.rgba,
      rgba.width * 4,
    );
    generatedImageRgba.delete(key);
    return ckImage;
  }

  if (image.type !== 'video') return null;
  const transientKey = `${image.assetId}\0${image.timeMicros}`;
  const existing = transientImageCache.get(transientKey);
  if (existing) return existing;

  const source = getCachedVideoFrameSource(image.assetId, image.timeMicros);
  if (source) {
    const info = {
      width: source.width,
      height: source.height,
      colorType: CK.ColorType.RGBA_8888,
      alphaType: CK.AlphaType.Unpremul,
      colorSpace: CK.ColorSpace.SRGB,
    };
    const textureSource = source.source as unknown as TextureSource;
    const ckImage = typeof surface?.makeImageFromTextureSource === 'function'
      ? surface.makeImageFromTextureSource(textureSource, info)
      : CK.MakeLazyImageFromTextureSource?.(textureSource, info);
    if (ckImage) {
      transientImageCache.set(transientKey, ckImage);
      return ckImage;
    }
  }

  const cached = getCachedVideoFrameRgba(image.assetId, image.timeMicros);
  if (!cached) return null;
  const ckImage = CK.MakeImage(
    {
      width: cached.width,
      height: cached.height,
      colorType: CK.ColorType.RGBA_8888,
      alphaType: CK.AlphaType.Unpremul,
      colorSpace: CK.ColorSpace.SRGB,
    },
    cached.rgba,
    cached.width * 4,
  );
  if (ckImage) transientImageCache.set(transientKey, ckImage);
  return ckImage;
}

export function drawRuntimeEffect(
  CK: CanvasKit,
  canvas: Canvas,
  frame: DecodedFrame,
  payload: Payload,
  executeRangeOnCanvas: ExecuteRangeOnCanvas,
  executeSubtreeOnCanvas: ExecuteSubtreeOnCanvas,
  resolveFrameImage: (image: DecodedImageRef) => Image | null,
  dispose: Dispose,
): void {
  const effectId = payload.u32();
  const uniformRangeId = payload.u32();
  const childStart = payload.u32();
  const childLen = payload.u32();
  const dst = readRect4(payload);
  const spec = frame.effects[effectId];
  if (!spec) {
    throw new MediaValidationError(
      'runtimeEffect',
      `effectId:${effectId}`,
      `RuntimeEffect spec missing at index ${effectId}`,
    );
  }
  let effect: RuntimeEffect | undefined = effectCache.get(spec.hash);
  if (!effect) {
    const compiled = CK.RuntimeEffect.Make(spec.sksl);
    if (!compiled) {
      throw new MediaValidationError(
        'runtimeEffect',
        `0x${spec.hash.toString(16)}`,
        `RuntimeEffect compilation failed for hash ${spec.hash}`,
      );
    }
    effect = compiled;
    effectCache.set(spec.hash, effect);
  }
  const range = frame.byteRanges[uniformRangeId];
  const bytes = range ? frame.rawBytes.subarray(range.start, range.start + range.len) : new Uint8Array();
  const uniforms = new Float32Array(bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength));
  const children = frame.children.slice(childStart, childStart + childLen)
    .map((child) => buildRuntimeChildShader(CK, frame, child, dst, executeRangeOnCanvas, executeSubtreeOnCanvas, resolveFrameImage, dispose))
    .filter((child): child is Shader => child !== null);
  const shader = dispose(children.length > 0 ? effect.makeShaderWithChildren(uniforms, children) : effect.makeShader(uniforms));
  const paint = dispose(new CK.Paint());
  paint.setShader(shader);
  canvas.drawRect(ckRect(CK, dst), paint);
}

export function buildRuntimeChildShader(
  CK: CanvasKit,
  frame: DecodedFrame,
  child: ChildRef,
  dst: Rect4,
  executeRangeOnCanvas: ExecuteRangeOnCanvas,
  executeSubtreeOnCanvas: ExecuteSubtreeOnCanvas,
  resolveFrameImage: (image: DecodedImageRef) => Image | null,
  dispose: Dispose,
): Shader | null {
  if (child.type === 'shader') return dispose(buildShader(CK, child.shader, dispose));
  if (child.type === 'image') {
    const img = resolveFrameImage(child.image);
    if (!img?.makeShaderOptions) return null;
    const shader = img.makeShaderOptions(CK.TileMode.Clamp, CK.TileMode.Clamp, CK.FilterMode.Linear, CK.MipmapMode.None);
    if (child.image.type === 'generated') img.delete();
    return dispose(shader);
  }
  const width = Math.max(1, Math.ceil(dst.x + dst.width));
  const height = Math.max(1, Math.ceil(dst.y + dst.height));
  const recorder = new CK.PictureRecorder();
  const canvas = recorder.beginRecording(CK.XYWHRect(0, 0, width, height));
  if (child.type === 'subtreePicture') executeSubtreeOnCanvas(canvas, child.subtree);
  else executeRangeOnCanvas(canvas, child.range.start, child.range.len);
  const picture = recorder.finishRecordingAsPicture();
  recorder.delete();
  dispose(picture);
  return dispose(picture?.makeShader?.(CK.TileMode.Clamp, CK.TileMode.Clamp, CK.FilterMode?.Linear) ?? null);
}

export function readRect4(payload: Payload): Rect4 {
  return { x: payload.f32(), y: payload.f32(), width: payload.f32(), height: payload.f32() };
}

export function readDRRect(payload: Payload): { rect: Rect4; radii: number[] } {
  return { rect: readRect4(payload), radii: payload.f32Array(8) };
}

export function ckRect(CK: CanvasKit, rect: Rect4): Rect {
  return CK.XYWHRect ? CK.XYWHRect(rect.x, rect.y, rect.width, rect.height) : Float32Array.of(rect.x, rect.y, rect.x + rect.width, rect.y + rect.height);
}

export function ckRRect(rect: Rect4, radii: number[]): Float32Array {
  return Float32Array.of(
    rect.x,
    rect.y,
    rect.x + rect.width,
    rect.y + rect.height,
    radii[0] ?? 0,
    radii[1] ?? 0,
    radii[2] ?? 0,
    radii[3] ?? 0,
    radii[4] ?? 0,
    radii[5] ?? 0,
    radii[6] ?? 0,
    radii[7] ?? 0,
  );
}

export function imageBounds(CK: CanvasKit, image: Image): Rect {
  const width = typeof image.width === 'function' ? image.width() : 0;
  const height = typeof image.height === 'function' ? image.height() : 0;
  return CK.XYWHRect(0, 0, width, height);
}

export function colorU32ToF32(color: number): [number, number, number, number] {
  return [
    (color & 0xff) / 255,
    ((color >>> 8) & 0xff) / 255,
    ((color >>> 16) & 0xff) / 255,
    ((color >>> 24) & 0xff) / 255,
  ];
}

export function mapPaintStyle(CK: CanvasKit, value: number): CanvasKitEnum {
  return value === 1 ? CK.PaintStyle.Stroke : CK.PaintStyle.Fill;
}

export function mapBlendMode(CK: CanvasKit, value: number): CanvasKitEnum {
  const name = (BLEND_MODE_NAMES[value] ?? 'SrcOver') as keyof typeof CK.BlendMode;
  return CK.BlendMode[name] as CanvasKitEnum;
}

export function mapStrokeCap(CK: CanvasKit, value: number): CanvasKitEnum {
  return [CK.StrokeCap.Butt, CK.StrokeCap.Round, CK.StrokeCap.Square][value] ?? CK.StrokeCap.Butt;
}

export function mapStrokeJoin(CK: CanvasKit, value: number): CanvasKitEnum {
  return [CK.StrokeJoin.Miter, CK.StrokeJoin.Round, CK.StrokeJoin.Bevel][value] ?? CK.StrokeJoin.Miter;
}

export function mapLineCap(CK: CanvasKit, value: number): CanvasKitEnum {
  return mapStrokeCap(CK, value);
}

export function mapLineJoin(CK: CanvasKit, value: number): CanvasKitEnum {
  return mapStrokeJoin(CK, value);
}

export function mapTileMode(CK: CanvasKit, value: number): CanvasKitEnum {
  return [CK.TileMode.Clamp, CK.TileMode.Repeat, CK.TileMode.Mirror, CK.TileMode.Decal][value] ?? CK.TileMode.Clamp;
}

export function mapBlurStyle(CK: CanvasKit, value: number): CanvasKitEnum {
  return [CK.BlurStyle.Normal, CK.BlurStyle.Inner, CK.BlurStyle.Solid, CK.BlurStyle.Outer][value] ?? CK.BlurStyle.Normal;
}

export function mapFillType(CK: CanvasKit, value: number): CanvasKitEnum {
  return value === 1 ? CK.FillType.EvenOdd : CK.FillType.Winding;
}

export function mapPointMode(CK: CanvasKit, value: number): CanvasKitEnum {
  return [CK.PointMode.Points, CK.PointMode.Lines, CK.PointMode.Polygon][value] ?? CK.PointMode.Points;
}

