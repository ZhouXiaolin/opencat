import type { WasmFaacEncoder } from './media/faac-audio-encoder';
import { loadDefaultFontsIntoWasm } from './fonts';

type WasmModule = {
  default(): Promise<void>;
  WebRenderer: {
    new(): WebRendererInstance;
  };
  WebFaacEncoder: {
    new(sample_rate: number, channels: number, bit_rate: number): WasmFaacEncoderInstance;
  };
  preload_assets(compositionSource: string): Promise<string>;
  get_blob_bytes(asset_id: string): Uint8Array | undefined;
  load_resource_bytes(path: string, name: string): Uint8Array | undefined;
  get_skottie_bundle_assets(bundle_id: string): Record<string, Uint8Array>;
  clear_blobs(): void;
  blob_count(): number;
  set_asset_reader(reader: AssetReader): void;
  clear_asset_reader(): void;
};

export type AssetReaderResult = Uint8Array | ArrayBuffer | number[];
export type AssetReader = (path: string) => AssetReaderResult | Promise<AssetReaderResult>;

export interface WebRendererInstance {
  open_design(compositionSource: string): Promise<string>;
  build_frame_ir(frame: number): {
    ir: Uint8Array;
    mediaPlan: string;
    frame: number;
  };
  get_frame_plan(frame: number): string;
  load_default_fonts(sans_sc: Uint8Array, color_emoji: Uint8Array): void;
  load_font_data(bytes: Uint8Array): void;
  decode_audio_file(asset_id: string, data: Uint8Array): Promise<void>;
  get_audio_samples(asset_id: string, start_secs: number, duration_secs: number, target_rate: number): string;
  play_audio_at(asset_id: string, offset_secs: number, duration_secs: number): void;
  stop_audio(): void;
  set_audio_volume(volume: number): void;
  clear_audio_cache(): void;
  audio_context_time(): number;
  audio_plan(): string;
}

interface WasmFaacEncoderInstance {
  readonly input_samples: number;
  readonly audio_specific_config: Uint8Array;
  encode_f32_interleaved(samples: Float32Array): Uint8Array[];
  flush(): Uint8Array[];
  free(): void;
}

let wasmModule: WasmModule | null = null;
let renderer: WebRendererInstance | null = null;
let configuredWasmBaseUrl: string | undefined;

export function setWasmBaseUrl(url: string): void {
  configuredWasmBaseUrl = url.endsWith('/') ? url : url + '/';
}

export async function initWasm(wasmBaseUrl?: string): Promise<void> {
  if (wasmModule) return;
  installBrowserRealmHost();
  const base = wasmBaseUrl || configuredWasmBaseUrl || '';
  const mod = await import(/* @vite-ignore */ `${base}opencat_web.js`);
  const exports = (await mod.default()) as { memory?: WebAssembly.Memory };
  (globalThis as { __opencatWasmMemory?: WebAssembly.Memory }).__opencatWasmMemory =
    exports.memory;
  wasmModule = mod as unknown as WasmModule;
  renderer = new wasmModule.WebRenderer();
  await loadDefaultFontsIntoWasm(renderer);
}

function installBrowserRealmHost(): void {
  const host = globalThis as typeof globalThis & {
    __ocNativeWebGPU?: boolean;
    __ocModuleSources?: Record<string, string>;
    __ocStderr?: (message: string) => void;
    __ocWebRuntimeErrors?: string[];
    __ocOracleLog?: boolean;
  };
  const BrowserURL = URL;
  let moduleSources: Record<string, string> = {};
  Object.defineProperty(host, '__ocModuleSources', {
    configurable: true,
    get: () => moduleSources,
    set: (sources: Record<string, string>) => {
      for (const [key, source] of Object.entries(sources)) {
        const logicalMeta = `({ url: ${JSON.stringify(key)} })`;
        const absoluteUrl = new BrowserURL(key, document.baseURI).href;
        sources[key] = source.replaceAll(logicalMeta, `({ url: ${JSON.stringify(absoluteUrl)} })`);
        if (host.__ocOracleLog) console.log('[module-url]', key, absoluteUrl);
      }
      moduleSources = sources;
    },
  });
  host.__ocWebRuntimeErrors = [];
  host.__ocStderr = (message: string) => {
    host.__ocWebRuntimeErrors!.push(message);
    console.error('[realm-stderr]', message);
  };
  if (!host.__ocNativeWebGPU) {
    Object.defineProperty(navigator, 'gpu', { value: undefined, configurable: true });
  }
}


export async function preloadAssets(compositionSource: string): Promise<string> {
  if (!wasmModule) throw new Error('WASM not initialized');
  return await wasmModule.preload_assets(compositionSource);
}


export async function openDesign(compositionSource: string): Promise<string> {
  if (!renderer) throw new Error('WASM renderer not initialized');
  return await renderer.open_design(compositionSource);
}

export function getAudioPlan(): import('./types').AudioPlan {
  if (!renderer) throw new Error('WASM renderer not initialized');
  try {
    return JSON.parse(renderer.audio_plan()) as import('./types').AudioPlan;
  } catch {
    return { segments: [] };
  }
}

export function getBlobBytes(assetId: string): Uint8Array | undefined {
  if (!wasmModule) return undefined;
  return wasmModule.get_blob_bytes(assetId);
}

export function loadResourceBytes(path: string, name: string): Uint8Array | undefined {
  if (!wasmModule) return undefined;
  return wasmModule.load_resource_bytes(path, name);
}

export function getSkottieBundleAssets(
  bundleId: string,
): Record<string, Uint8Array> {
  if (!wasmModule) return {};
  return wasmModule.get_skottie_bundle_assets(bundleId);
}

export function clearBlobs(): void {
  if (!wasmModule) return;
  wasmModule.clear_blobs();
}

export function blobCount(): number {
  if (!wasmModule) return 0;
  return wasmModule.blob_count();
}

export function setAssetReader(reader: AssetReader): void {
  if (!wasmModule) throw new Error('WASM not initialized');
  wasmModule.set_asset_reader(reader);
}

export function clearAssetReader(): void {
  if (!wasmModule) return;
  wasmModule.clear_asset_reader();
}


export function getRenderer(): WebRendererInstance | null {
  return renderer;
}

export function getRendererOrThrow(): WebRendererInstance {
  if (!renderer) throw new Error('WASM renderer not initialized');
  return renderer;
}

export function createWasmFaacEncoder(config: AudioEncoderConfig): WasmFaacEncoder {
  if (!wasmModule) throw new Error('WASM not initialized');
  const encoder = new wasmModule.WebFaacEncoder(
    config.sampleRate,
    config.numberOfChannels,
    config.bitrate ?? 128_000,
  );
  return {
    get inputSamples() {
      return encoder.input_samples;
    },
    get audioSpecificConfig() {
      return encoder.audio_specific_config;
    },
    encodeF32Interleaved(samples) {
      return encoder.encode_f32_interleaved(samples);
    },
    flush() {
      return encoder.flush();
    },
    free() {
      encoder.free();
    },
  };
}
