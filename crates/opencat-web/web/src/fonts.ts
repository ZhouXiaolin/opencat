import type { WebRendererInstance } from './wasm';

const DEFAULT_SANS_URL = '/fonts/NotoSansSC-Regular.otf';
const DEFAULT_EMOJI_URL = '/fonts/NotoColorEmoji.ttf';

const HTML_DEFAULT_FONT_URLS = [
  '/fonts/Inter-400.ttf',
  '/fonts/Inter-500.ttf',
  '/fonts/Inter-600.ttf',
  '/fonts/Inter-700.ttf',
  '/fonts/Inter-800.ttf',
  '/fonts/Inter-900.ttf',
  '/fonts/JetBrainsMono-Regular.ttf',
  '/fonts/JetBrainsMono-500.ttf',
  '/fonts/JetBrainsMono-Bold.ttf',
];

export type DefaultFontUrls = {
  sansSc?: string;
  colorEmoji?: string;
};

export async function loadDefaultFontsIntoWasm(
  renderer: WebRendererInstance,
  urls: DefaultFontUrls = {},
): Promise<void> {
  const sansUrl = urls.sansSc ?? DEFAULT_SANS_URL;
  const emojiUrl = urls.colorEmoji ?? DEFAULT_EMOJI_URL;

  const [sans, emoji] = await Promise.all([
    fetch(sansUrl).then((r) => {
      if (!r.ok) throw new Error(`Failed to fetch font ${sansUrl}: ${r.status}`);
      return r.arrayBuffer();
    }),
    fetch(emojiUrl).then((r) => {
      if (!r.ok) throw new Error(`Failed to fetch font ${emojiUrl}: ${r.status}`);
      return r.arrayBuffer();
    }),
  ]);

  renderer.load_default_fonts(new Uint8Array(sans), new Uint8Array(emoji));

  await Promise.all(
    HTML_DEFAULT_FONT_URLS.map(async (url) => {
      try {
        const buf = await fetch(url).then((r) => {
          if (!r.ok) throw new Error(`${r.status}`);
          return r.arrayBuffer();
        });
        renderer.load_font_data(new Uint8Array(buf));
      } catch (e) {
        console.warn(`[opencat] default font face unavailable, skipping: ${url} (${e})`);
      }
    }),
  );
}