/**
 * Which files the share sheet of Chromium takes (Chrome, Edge, WebView2 and Chrome on Android). A page cannot ask:
 * `navigator.canShare({ files })` is true there for any file, and `navigator.share()` then refuses the ones outside a fixed
 * list with `NotAllowedError: Permission denied` (a Markdown file, a ZIP, an Office document).
 *
 * The list is Chromium's `ShareServiceImpl` (chrome/browser/webshare/share_service_impl.cc, the same in the Android one;
 * read 2026-12-18, checked with Chrome and Edge 159). It wants both a name ending in one of these extensions and one of its
 * media types, so a copy goes with the type Chromium has for its extension: `.m4a` is `audio/x-m4a` there, not `audio/mp4`.
 */
const CHROMIUM_SHARE_TYPES = new Map<string, string>(Object.entries({
  'application/pdf': 'pdf',
  'audio/flac': 'flac',
  'audio/mpeg': 'mp3',
  'audio/ogg': 'oga ogg opus',
  'audio/wav': 'wav',
  'audio/webm': 'weba',
  'audio/x-m4a': 'm4a',
  'image/avif': 'avif',
  'image/bmp': 'bmp',
  'image/gif': 'gif',
  'image/jpeg': 'jfif jpeg jpg pjp pjpeg',
  'image/png': 'png',
  'image/svg+xml': 'svg svgz',
  'image/tiff': 'tif tiff',
  'image/webp': 'webp',
  'image/x-icon': 'ico',
  'image/x-xbitmap': 'xbm',
  'text/css': 'css',
  'text/csv': 'csv',
  'text/html': 'ehtml htm html shtm shtml',
  'text/plain': 'text txt',
  'video/mp4': 'm4v mp4',
  'video/mpeg': 'mpeg mpg',
  'video/ogg': 'ogm ogv',
  'video/webm': 'webm',
}).flatMap(([type, extensions]) => extensions.split(' ').map((extension): [string, string] => [extension, type])))

/** The most Chromium shares at once. */
export const CHROMIUM_SHARE_MAX_BYTES = 50 * 1024 * 1024

/** The media type Chromium shares a file of this name with; null when it refuses the file. */
export function chromiumShareType(name: string): string | null {
  const dot = name.lastIndexOf('.')
  return dot < 0 ? null : CHROMIUM_SHARE_TYPES.get(name.slice(dot + 1).toLowerCase()) ?? null
}

/** Whether the browser is built on Chromium. Chrome on iOS is not (`CriOS`): it is Safari's engine, which takes any file. */
export function isChromium(browser: { userAgent: string; userAgentData?: { brands?: ReadonlyArray<{ brand: string }> } }): boolean {
  return browser.userAgentData?.brands?.some(({ brand }) => brand === 'Chromium') || /Chrom(e|ium)\//.test(browser.userAgent)
}

/** Whether the browser runs on the system of a phone or a tablet: Android, iOS, iPadOS (whose Safari calls itself a Mac,
 * but no Mac has a touch screen) or HarmonyOS. Not Windows, macOS or Linux, whatever the screen takes. */
export function isPhoneSystem(browser: { userAgent: string; maxTouchPoints?: number }): boolean {
  return /Android|iPhone|iPad|iPod|HarmonyOS|\((?:Phone|Tablet); ?OpenHarmony/.test(browser.userAgent)
    || (/Macintosh/.test(browser.userAgent) && (browser.maxTouchPoints ?? 0) > 1)
}
