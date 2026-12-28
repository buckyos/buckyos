import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

export const here = path.dirname(fileURLToPath(import.meta.url));
// In a payload this directory is store/ext-core/browser, next to playwright/ and conda/.
export const store = path.dirname(here);

const require = createRequire(import.meta.url);

// versions.json written by the build: { playwright, chromium, revision, binary }. Absent in development.
function packaged() {
  const file = path.join(here, 'versions.json');
  return fs.existsSync(file) ? JSON.parse(fs.readFileSync(file, 'utf8')) : null;
}

// The playwright-core shipped with the payload, else whatever module resolution finds (development).
function playwrightDir() {
  const bundled = path.join(store, 'playwright', 'node_modules', 'playwright-core');
  if (fs.existsSync(path.join(bundled, 'package.json'))) return bundled;
  try {
    return path.dirname(require.resolve('playwright-core/package.json'));
  } catch {
    throw new Error(`playwright-core is neither at ${bundled} nor resolvable as a module`);
  }
}

// The browser is an online item of the package: the node downloads it into <tools>/online/chromium, a Playwright browser
// directory. <tools> is the package itself when that is unpacked as the tools directory, else the directory its staging
// or version directory is in; the last of these is where the node downloads it.
function toolsDirs() {
  const root = path.resolve(store, '../..');
  const tools = [root];
  if (path.basename(path.dirname(root)) === 'staging') tools.push(path.resolve(root, '../..'));
  else if (path.basename(path.resolve(root, '../..')) === 'versions') tools.push(path.resolve(root, '../../..'));
  return tools;
}

// `binary` is the browser's own executable in <tools>/online/chromium: the payload's overlay does not have it.
function onlineBrowsers() {
  const binary = packaged()?.binary;
  if (!binary) return null;
  return toolsDirs().map((dir) => path.join(dir, 'online', 'chromium')).find((browsers) => fs.existsSync(path.join(browsers, binary))) ?? null;
}

export function loadPlaywright() {
  const browsers = onlineBrowsers();
  if (browsers) {
    process.env.PLAYWRIGHT_BROWSERS_PATH ||= browsers;
    // The node's browser finds its libraries through its wrapper script, not through the system's paths.
    if (process.env.PLAYWRIGHT_BROWSERS_PATH === browsers) process.env.PLAYWRIGHT_SKIP_VALIDATE_HOST_REQUIREMENTS ??= '1';
  }
  return require(playwrightDir());
}

// Whether the browser `playwright` is about to start is on this machine. A payload starts the node's own, or the one
// PLAYWRIGHT_BROWSERS_PATH names, and never one in the account's Playwright cache.
export function browserIsHere(playwright) {
  if (packaged()?.binary && !process.env.PLAYWRIGHT_BROWSERS_PATH) return false;
  return fs.existsSync(playwright.chromium.executablePath());
}

// The node's browser is downloaded on first use. A packaged command that does not find it asks the node for it and waits,
// with `buckyos ext-tools ensure`, whose progress goes to stderr. Resolves to null when the browser is there, or when the
// command does not use the node's (PLAYWRIGHT_BROWSERS_PATH, development); else to why it is not there.
export function ensureBrowser() {
  if (!packaged()?.binary || process.env.PLAYWRIGHT_BROWSERS_PATH || onlineBrowsers()) return Promise.resolve(null);
  const args = ['ext-tools', 'ensure', 'ext-core', 'chromium', '--root', toolsDirs().at(-1)];
  // Its stdout goes to stderr as well: the command's own stdout is its result.
  const options = { stdio: ['ignore', 2, 'pipe'] };
  // On Windows buckyos is a .cmd, which only a shell runs.
  const child =
    process.platform === 'win32'
      ? spawn(['buckyos', ...args].map((arg) => `"${arg}"`).join(' '), { ...options, shell: true })
      : spawn('buckyos', args, options);
  const failed = (why) =>
    `Chrome for Testing is not on this node: the download on first use failed: ${why}; try again with \`buckyos ext-tools ensure ext-core chromium\``;
  return new Promise((resolve) => {
    let tail = '';
    child.stderr.setEncoding('utf8');
    child.stderr.on('data', (text) => {
      process.stderr.write(text);
      tail = (tail + text).slice(-4096);
    });
    child.on('error', (e) => resolve(failed(e.code === 'ENOENT' ? 'the buckyos command, which downloads it, is not on PATH' : e.message)));
    child.on('close', (code) => {
      if (onlineBrowsers()) return resolve(null);
      resolve(failed(tail.split(/[\r\n]+/).map((line) => line.trim()).filter(Boolean).at(-1) ?? `buckyos ext-tools ensure exited with ${code}`));
    });
  });
}

// When the browser `playwright` is about to start is not there, and this is not about the node's.
export function browserNotHere(playwright) {
  return `Chrome for Testing is not on this machine: there is no ${playwright.chromium.executablePath()}`;
}

// { playwright, chromium, revision }: versions.json written by the build, else read from playwright-core itself.
export function readVersions() {
  const versions = packaged();
  if (versions) return versions;
  const dir = playwrightDir();
  const read = (name) => JSON.parse(fs.readFileSync(path.join(dir, name), 'utf8'));
  const chromium = read('browsers.json').browsers.find((b) => b.name === 'chromium');
  return { playwright: read('package.json').version, chromium: chromium.browserVersion, revision: chromium.revision };
}
