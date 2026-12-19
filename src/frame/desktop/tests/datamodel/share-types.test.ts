import { CHROMIUM_SHARE_MAX_BYTES, chromiumShareType, isChromium, isPhoneSystem } from '../../src/components/shareTypes.ts'

function equal(actual: unknown, expected: unknown, what: string) {
  if (actual !== expected) throw new Error(`${what}: expected ${JSON.stringify(expected)}, received ${JSON.stringify(actual)}`)
}

// Refused by Chromium's share() although its canShare() says yes.
for (const name of ['墨西哥圣诞之旅.md', 'notes.markdown', 'a.zip', 'review.docx', 'sheet.xlsx', 'data.json', 'app.js', 'photo.heic', 'clip.mov', 'README', 'report.pdf.exe', '']) {
  equal(chromiumShareType(name), null, `refused: ${name}`)
}

// Taken, with the media type Chromium's list has for the extension.
const taken: Record<string, string> = {
  'a.txt': 'text/plain', 'PHOTO.JPG': 'image/jpeg', 'a.b.pdf': 'application/pdf', 'table.csv': 'text/csv', 'page.html': 'text/html',
  'voice.m4a': 'audio/x-m4a', 'song.mp3': 'audio/mpeg', 'talk.opus': 'audio/ogg', 'clip.mp4': 'video/mp4', 'clip.webm': 'video/webm', 'logo.svg': 'image/svg+xml',
}
for (const [name, type] of Object.entries(taken)) equal(chromiumShareType(name), type, `taken: ${name}`)
equal(CHROMIUM_SHARE_MAX_BYTES, 52_428_800, 'limit')

const chrome = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/159.0.0.0 Safari/537.36'
equal(isChromium({ userAgent: chrome }), true, 'Chrome by its user agent')
equal(isChromium({ userAgent: `${chrome} Edg/159.0.0.0` }), true, 'Edge, WebView2')
equal(isChromium({ userAgent: '', userAgentData: { brands: [{ brand: 'Not/A)Brand' }, { brand: 'Chromium' }] } }), true, 'by its brands')
equal(isChromium({ userAgent: 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15' }), false, 'Safari')
equal(isChromium({ userAgent: 'Mozilla/5.0 (iPhone; CPU iPhone OS 26_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/159.0.0.0 Mobile/15E148 Safari/604.1' }), false, 'Chrome on iOS')
equal(isChromium({ userAgent: 'Mozilla/5.0 (Android 16; Mobile; rv:145.0) Gecko/145.0 Firefox/145.0' }), false, 'Firefox')

// Download to this device gives way to Send a copy… only on the system of a phone or a tablet.
const mac = 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15'
const phones: Array<[string, { userAgent: string; maxTouchPoints?: number }]> = [
  ['Chrome on Android', { userAgent: 'Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/159.0.0.0 Mobile Safari/537.36', maxTouchPoints: 5 }],
  ['Safari on iPhone', { userAgent: 'Mozilla/5.0 (iPhone; CPU iPhone OS 18_7 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Mobile/15E148 Safari/604.1', maxTouchPoints: 5 }],
  ['Safari on iPad', { userAgent: mac, maxTouchPoints: 5 }],
  ['HarmonyOS phone', { userAgent: 'Mozilla/5.0 (Phone; OpenHarmony 5.0) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/132.0.0.0 Safari/537.36 ArkWeb/4.1.6.1 Mobile', maxTouchPoints: 10 }],
]
for (const [what, browser] of phones) equal(isPhoneSystem(browser), true, what)
const computers: Array<[string, { userAgent: string; maxTouchPoints?: number }]> = [
  ['Windows with a touch screen', { userAgent: chrome, maxTouchPoints: 10 }],
  ['Safari on a Mac', { userAgent: mac, maxTouchPoints: 0 }],
  ['Linux with a touch screen', { userAgent: 'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/159.0.0.0 Safari/537.36', maxTouchPoints: 10 }],
  ['HarmonyOS computer', { userAgent: 'Mozilla/5.0 (PC; OpenHarmony 5.0) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/132.0.0.0 Safari/537.36 ArkWeb/4.1.6.1', maxTouchPoints: 10 }],
]
for (const [what, browser] of computers) equal(isPhoneSystem(browser), false, what)

console.log('share-types: ok')
