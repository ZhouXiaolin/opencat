
export function avcCodecString(height: number): string {
  return height <= 1088 ? 'avc1.640028' : 'avc1.640033';
}

export function probeBitrate(width: number, height: number, fps: number): number {
  return Math.max(8_000_000, Math.round(width * height * fps * 0.30));
}
