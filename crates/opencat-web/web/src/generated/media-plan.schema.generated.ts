
export interface FrameMediaPlanWire {
  videoFrames: { assetId: string; timeMicros: number }[];
  images: { assetId: string }[];
  lottieBundles: { bundleId: string }[];
  generatedImages: { id: number; width: number; height: number }[];
  videoColorMatrices: Record<string, 'bt601' | 'bt709'>;
}
