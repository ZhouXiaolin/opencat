
export const ORACLE_METHODS = [
  'renderFrame',
  'renderFramesToMp4',
  'openDesign',
  'buildFrameIr',
  'dumpFrameOps',
  'drawFrame',
  'captureCanvasPng',
  'probeVideoTimes',
  'getRendererOrThrow',
  'getReusableSurface',
  'releaseReusableSurface',
  'renderEncodedDrawFrame',
] as const;

export type OracleMethod = (typeof ORACLE_METHODS)[number];

export interface OracleRenderFrameResult {
  width: number;
  height: number;
  rgbaHex: string;
}

export interface OracleRenderMp4Result {
  width: number;
  height: number;
  fps: number;
  firstFrame: number;
  framesEncoded: number;
  bytes: number;
  frameTimings?: number[];
}
