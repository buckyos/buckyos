// page-render with a real Chromium.
//   node --test "publish/exttool/ext-core/browser/test/*.test.mjs"
// playwright-core has to be resolvable (NODE_PATH in development) and its Chromium installed (PLAYWRIGHT_BROWSERS_PATH).
// The PDF checks use poppler's pdfinfo and pdftotext.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';
import { after, before, test } from 'node:test';

import { loadPlaywright, readVersions } from '../runtime.mjs';
import { BROWSER_DIR, close, fakeBuckyos, listen, node, PAGE_RENDER, png, pngSize, tempDir } from './helpers.mjs';

let dir;
let buckyos;
let server;
let origin;
const hits = [];

function pageRender(args, env) {
  return node(PAGE_RENDER, args, { cwd: dir, env });
}

function write(name, text) {
  const file = path.join(dir, name);
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, text);
  return file;
}

function poppler(command, args) {
  const result = spawnSync(command, args, { encoding: 'utf8' });
  assert.equal(result.status, 0, `${command}: ${result.error?.message ?? result.stderr}`);
  return result.stdout;
}

function lastLine(text) {
  return text.trimEnd().split('\n').at(-1);
}

before(async () => {
  dir = tempDir('page-render-test');
  buckyos = fakeBuckyos();
  server = http.createServer((request, response) => {
    hits.push(`${request.headers.host}${request.url}`);
    if (request.url.endsWith('.png')) {
      response.setHeader('content-type', 'image/png');
      return response.end(png(40, 20, [0, 120, 200]));
    }
    if (request.url === '/missing') {
      response.statusCode = 404;
      return response.end('not here');
    }
    response.setHeader('content-type', 'text/html; charset=utf-8');
    return response.end(`<!doctype html><meta charset="utf-8"><title>\u5728\u7ebf\u9875\u9762</title><h1>\u5728\u7ebf\u9875\u9762</h1>
<img src="/own.png"><img src="http://localhost:${server.address().port}/other-host.png">`);
  });
  server.on('upgrade', (request, socket) => {
    hits.push(`${request.headers.host}${request.url} (websocket)`);
    socket.destroy();
  });
  origin = `http://127.0.0.1:${await listen(server)}`;

  write(
    'book/index.html',
    `<!doctype html><html lang="zh"><head><meta charset="utf-8"><title>\u7cfb\u7edf\u6e32\u67d3</title>
<style>section { break-after: page; } .cover { background: #cde; height: 100mm; }</style></head><body>
<section class="cover"><h1>\u7b2c\u4e00\u7ae0 \u4e2d\u6587\u6807\u9898</h1><p>\u4e2d\u82f1\u6df7\u6392 mixed text\uff0c\u7b2c\u4e00\u9875\u3002</p><img src="dot.png"></section>
<section><h1>\u7b2c\u4e8c\u7ae0</h1><p>\u7b2c\u4e8c\u9875\u7684\u5185\u5bb9\u3002</p></section>
<section><h1>\u7b2c\u4e09\u7ae0</h1><p id="late">\u8fd8\u6ca1\u6392\u597d</p></section>
<script>setTimeout(() => { late.textContent = '\u6392\u597d\u4e4b\u540e\u7684\u5185\u5bb9'; window.ready = true; }, 300);</script>
</body></html>`,
  );
  fs.writeFileSync(path.join(dir, 'book', 'dot.png'), png(8, 8, [200, 0, 0]));
  write('header.html', '<div style="font-size: 9px; width: 100%; text-align: center">\u9875\u7709\uff1a<span class="title"></span></div>');
  write('footer.html', '<div style="font-size: 9px; width: 100%; text-align: center">\u7b2c <span class="pageNumber"></span> \u9875\uff0c\u5171 <span class="totalPages"></span> \u9875</div>');
});

after(async () => {
  await close(server);
  buckyos?.remove();
  fs.rmSync(dir, { recursive: true, force: true });
});

test('--version names the script, the browser and playwright-core', async () => {
  const result = await pageRender(['--version']);
  assert.equal(result.code, 0, result.stderr);
  assert.match(result.stdout, /^page-render \d+\.\d+\.\d+ chromium \d+\.\d+\.\d+\.\d+ playwright-core \d+\.\d+\.\d+\n$/);
});

test('a multi-page Chinese document becomes an A4 PDF with header, footer and page numbers', async () => {
  const out = path.join(dir, 'out', 'book.pdf');
  const result = await pageRender(['--html', 'book', '--pdf', out, '--paper', 'A4', '--margin', '15', '--header-html', 'header.html', '--footer-html', 'footer.html', '--background', '--wait-ready', 'window.ready === true']);
  assert.equal(result.code, 0, result.stderr);
  const summary = JSON.parse(result.stdout);
  assert.deepEqual(summary, { pages: 3, bytes: fs.statSync(out).size, sandbox: summary.sandbox, warnings: [] });
  assert.equal(typeof summary.sandbox, 'boolean');
  const info = poppler('pdfinfo', [out]);
  assert.match(info, /^Pages:\s+3$/m);
  assert.match(info, /^Page size:.*\(A4\)$/m);
  const text = poppler('pdftotext', [out, '-']).replace(/[ \t]+/g, '');
  assert.ok(text.includes('\u4e2d\u82f1\u6df7\u6392mixedtext\uff0c\u7b2c\u4e00\u9875\u3002'), text);
  assert.ok(text.includes('\u6392\u597d\u4e4b\u540e\u7684\u5185\u5bb9'), text);
  assert.ok(!text.includes('\u8fd8\u6ca1\u6392\u597d'), text);
  assert.ok(text.includes('\u9875\u7709\uff1a\u7cfb\u7edf\u6e32\u67d3'), text);
  for (const number of [1, 2, 3]) assert.ok(text.includes(`\u7b2c${number}\u9875\uff0c\u51713\u9875`), text);
});

test('paper size and orientation', async () => {
  const custom = path.join(dir, 'out', 'custom.pdf');
  assert.equal((await pageRender(['--html', 'book/index.html', '--pdf', custom, '--paper', '100x150mm'])).code, 0);
  // 100 x 150 mm is 283.5 x 425.2 pt, A5 across is 595.3 x 419.5 pt; the browser rounds to whole pixels.
  assert.match(poppler('pdfinfo', [custom]), /^Page size:\s+28[34](\.\d+)? x 42[56](\.\d+)? pts/m);
  const wide = path.join(dir, 'out', 'wide.pdf');
  assert.equal((await pageRender(['--html', 'book/index.html', '--pdf', wide, '--paper', 'a5', '--landscape'])).code, 0);
  assert.match(poppler('pdfinfo', [wide]), /^Page size:\s+59[56](\.\d+)? x 4[12]\d(\.\d+)? pts/m);
});

test('an HTML input reaches neither the network nor files outside its directory', async () => {
  hits.length = 0;
  write('secret.txt', 'outside the input directory');
  write(
    'offline/index.html',
    `<!doctype html><meta charset="utf-8"><h1 id="state">\u65ad\u7f51\u6e32\u67d3</h1>
<img src="${origin}/pixel.png"><img src="../secret.txt"><iframe src="../secret.txt"></iframe>
<link rel="stylesheet" href="${origin}/style.css">
<script>
  fetch('${origin}/api').catch(() => {});
  new WebSocket('${origin.replace('http', 'ws')}/socket');
  fetch('data:text/plain,inline').then((r) => r.text()).then((t) => { state.textContent += ' ' + t; window.ready = true; });
</script>`,
  );
  const out = path.join(dir, 'out', 'offline.pdf');
  const result = await pageRender(['--html', 'offline', '--pdf', out, '--wait-ready', 'window.ready', '--wait-ms', '300']);
  assert.equal(result.code, 0, result.stderr);
  const { warnings } = JSON.parse(result.stdout);
  for (const address of [`${origin}/pixel.png`, `${origin}/style.css`, `${origin}/api`, `${origin.replace('http', 'ws')}/socket`]) {
    assert.ok(warnings.includes(`blocked: ${address}`), `${address} not in ${warnings}`);
  }
  assert.ok(warnings.some((warning) => warning.startsWith('blocked: file://') && warning.endsWith('/secret.txt')), warnings.join('\n'));
  assert.deepEqual(hits, []);
  const text = poppler('pdftotext', [out, '-']);
  assert.match(text, /\u65ad\u7f51\u6e32\u67d3 inline/);
  assert.doesNotMatch(text, /outside the input directory/);
});

test('a PNG of the whole page at the asked viewport and scale', async () => {
  const out = path.join(dir, 'out', 'book.png');
  const result = await pageRender(['--html', 'book', '--png', out, '--viewport', '400x300', '--scale', '2', '--wait-ready', 'window.ready']);
  assert.equal(result.code, 0, result.stderr);
  const summary = JSON.parse(result.stdout);
  assert.equal(summary.pages, 1);
  assert.equal(summary.bytes, fs.statSync(out).size);
  const size = pngSize(fs.readFileSync(out));
  assert.equal(size.width, 800);
  assert.ok(size.height > 600, `not the whole page: ${size.height}`);
});

test('a URL input loads the allowed hosts only', async () => {
  hits.length = 0;
  const out = path.join(dir, 'out', 'online.pdf');
  const port = new URL(origin).port;
  const result = await pageRender(['--url', `${origin}/page`, '--allow-host', '127.0.0.1', '--pdf', out]);
  assert.equal(result.code, 0, result.stderr);
  assert.deepEqual(JSON.parse(result.stdout).warnings, [`blocked: http://localhost:${port}/other-host.png`]);
  assert.deepEqual(hits.toSorted(), [`127.0.0.1:${port}/own.png`, `127.0.0.1:${port}/page`]);
  assert.match(poppler('pdftotext', [out, '-']), /\u5728\u7ebf\u9875\u9762/);

  const refused = await pageRender(['--url', `${origin}/page`, '--allow-host', 'example.com', '--pdf', out]);
  assert.equal(refused.code, 2);
  assert.match(lastLine(refused.stderr), /^page-render: --url: 127\.0\.0\.1 is not among the --allow-host hosts/);
});

test('usage errors exit with 2', async () => {
  for (const args of [
    [],
    ['--html', 'book'],
    ['--html', 'book', '--pdf', 'a.pdf', '--png', 'a.png'],
    ['--html', 'book', '--url', origin, '--pdf', 'a.pdf'],
    ['--html', 'book', '--pdf', 'a.pdf', '--viewport', '400x300'],
    ['--html', 'book', '--png', 'a.png', '--paper', 'A4'],
    ['--html', 'book', '--pdf', 'a.pdf', '--allow-host', 'example.com'],
    ['--html', 'book', '--pdf', 'a.pdf', '--paper', 'B5'],
    ['--html', 'nowhere', '--pdf', 'a.pdf'],
    ['--url', 'file:///etc/passwd', '--allow-host', 'localhost', '--pdf', 'a.pdf'],
    ['--html', 'book', '--pdf', 'a.pdf', '--timeout', 'soon'],
    ['--html', 'book', '--pdf', 'a.pdf', '--frobnicate'],
  ]) {
    const result = await pageRender(args);
    assert.equal(result.code, 2, `${args.join(' ')}: ${result.stderr}`);
    assert.match(lastLine(result.stderr), /^page-render: .*\(see page-render --help\)$/);
  }
  assert.ok(!fs.existsSync(path.join(dir, 'a.pdf')));
  const help = await pageRender(['--help']);
  assert.equal(help.code, 0);
  assert.match(help.stdout, /^page-render: /);
});

test('a page that never gets ready times out with 3', async () => {
  const out = path.join(dir, 'out', 'never.pdf');
  const started = Date.now();
  const result = await pageRender(['--html', 'book', '--pdf', out, '--wait-ready', 'window.neverSet', '--timeout', '2']);
  assert.equal(result.code, 3);
  assert.equal(lastLine(result.stderr), 'page-render: timed out after 2 seconds');
  assert.equal(result.stdout, '');
  assert.ok(Date.now() - started < 15_000);
});

test('a failing page is a rendering failure with 4', async () => {
  const out = path.join(dir, 'out', 'broken.pdf');
  const result = await pageRender(['--html', 'book', '--pdf', out, '--wait-ready', 'notDefinedAnywhere()']);
  assert.equal(result.code, 4);
  assert.match(lastLine(result.stderr), /^page-render: rendering failed: .*notDefinedAnywhere/);
  const gone = await pageRender(['--url', 'http://127.0.0.1:9/', '--allow-host', '127.0.0.1', '--png', path.join(dir, 'out', 'gone.png')]);
  assert.equal(gone.code, 4);
  assert.match(lastLine(gone.stderr), /^page-render: rendering failed: /);
  const missing = await pageRender(['--url', `${origin}/missing`, '--allow-host', '127.0.0.1', '--png', path.join(dir, 'out', 'missing.png')]);
  assert.equal(missing.code, 4);
  assert.equal(lastLine(missing.stderr), `page-render: rendering failed: ${origin}/missing answered HTTP 404`);
});

// Chromium keeps a socket under the temporary directory; a path past the limit of a socket address stops it.
test('a browser that does not start exits with 5 and Chromium\'s reason', { skip: process.platform === 'win32' }, async () => {
  const long = path.join(dir, 'a-temporary-directory-with-a-very-long-name'.repeat(3));
  fs.mkdirSync(long);
  const result = await pageRender(['--html', 'book', '--pdf', path.join(dir, 'out', 'unstarted.pdf')], { TMPDIR: long });
  assert.equal(result.code, 5);
  assert.match(lastLine(result.stderr), /^page-render: the browser did not start: Socket path too long/);
});

// Not the node's browser (PLAYWRIGHT_BROWSERS_PATH, or a development tree): nothing to download.
test('a browser that is not on the machine exits with 6 before anything is started', async () => {
  buckyos.clear();
  const nowhere = { PLAYWRIGHT_BROWSERS_PATH: path.join(dir, 'no-browsers'), ...buckyos.env('fail') };
  const out = path.join(dir, 'out', 'absent.pdf');
  const result = await pageRender(['--html', 'book', '--pdf', out], nowhere);
  assert.equal(result.code, 6);
  assert.match(lastLine(result.stderr), /^page-render: Chrome for Testing is not on this machine: there is no .*no-browsers/);
  assert.deepEqual(buckyos.calls(), []);
  assert.equal(result.stdout, '');
  assert.ok(!fs.existsSync(out));
  assert.equal((await pageRender(['--version'], nowhere)).code, 0);
  assert.equal((await pageRender(['--html', 'book'], nowhere)).code, 2);
});

// As a node has it: the package unpacked as the tools directory, or in a staging or version directory of it and reached
// through store/<id>, and the browser in <tools>/online/chromium, which the package's own online/chromium is not. A tools
// directory may itself be in a directory called staging or versions. A browser not there yet is asked for with
// `buckyos ext-tools ensure`, which downloads it into the tools directory: the fake one links it there.
test('the packaged command finds the node\'s browser from wherever the package is, and has it downloaded on first use', async () => {
  const executable = loadPlaywright().chromium.executablePath();
  let revision = executable;
  while (!/^chromium-\d+$/.test(path.basename(revision))) {
    assert.notEqual(revision, path.dirname(revision), `${executable} is not in a Playwright browser directory`);
    revision = path.dirname(revision);
  }
  const browsers = path.dirname(revision);
  const versions = { ...readVersions(), binary: path.relative(browsers, executable) };
  const bundled = path.join(BROWSER_DIR, '..', 'playwright');
  const link = process.platform === 'win32' ? 'junction' : 'dir';
  const layouts = [
    ['tools-0'],
    ['tools-1', 'staging', 'ext-core-0123456789ab-1'],
    ['tools-2', 'versions', 'ext-core', '1.0.0-0123456789ab'],
    ['staging/tools-3'],
    ['versions/ext-core/tools-4'],
  ];
  for (const [index, [root, ...inside]] of layouts.entries()) {
    const tools = path.join(dir, root);
    const store = path.join(tools, ...inside, 'store', 'ext-core');
    fs.mkdirSync(store, { recursive: true });
    fs.cpSync(BROWSER_DIR, path.join(store, 'browser'), { recursive: true, filter: (source) => path.basename(source) !== 'test' });
    fs.writeFileSync(path.join(store, 'browser', 'versions.json'), JSON.stringify(versions));
    if (fs.existsSync(bundled)) fs.symlinkSync(bundled, path.join(store, 'playwright'), link);
    let packaged = path.join(store, 'browser', 'page-render.mjs');
    if (inside[0] === 'versions') {
      fs.mkdirSync(path.join(tools, 'store'));
      fs.symlinkSync(store, path.join(tools, 'store', 'ext-core'), link);
      packaged = path.join(tools, 'store', 'ext-core', 'browser', 'page-render.mjs');
    }
    const render = (mode) =>
      node(packaged, ['--html', 'book', '--pdf', path.join(dir, 'out', `layout-${index}.pdf`)], {
        cwd: dir,
        env: { PLAYWRIGHT_BROWSERS_PATH: '', ...buckyos.env(mode, browsers) },
      });
    const where = `${root} ${inside.join('/')}`;
    buckyos.clear();

    // The overlay without the browser, and a download that fails.
    fs.mkdirSync(path.join(tools, ...inside, 'online', 'chromium', path.basename(revision)), { recursive: true });
    const before = await render('fail');
    assert.equal(before.code, 6, `${where}: ${before.stderr}`);
    assert.equal(
      lastLine(before.stderr),
      'page-render: Chrome for Testing is not on this node: the download on first use failed: fake buckyos: connection timed out; try again with `buckyos ext-tools ensure ext-core chromium`',
    );
    assert.match(before.stderr, /^fake buckyos: stdout\n/m, 'its stdout goes to stderr');
    assert.match(before.stderr, /^fake buckyos: downloading chromium, 50% of 209 MB$/m);
    assert.equal(before.stdout, '');
    const [asked] = buckyos.calls();
    assert.deepEqual(asked.slice(0, 5), ['ext-tools', 'ensure', 'ext-core', 'chromium', '--root']);
    // Where the node has its tools; the two directories named staging and versions hide that.
    if (!root.includes('/')) assert.equal(asked[5], tools, where);
    if (index === 0 && process.platform !== 'win32') {
      const without = await node(packaged, ['--html', 'book', '--pdf', path.join(dir, 'out', 'without.pdf')], {
        cwd: dir,
        env: { PLAYWRIGHT_BROWSERS_PATH: '', PATH: path.dirname(process.execPath) },
      });
      assert.equal(without.code, 6, without.stderr);
      assert.match(lastLine(without.stderr), /: the download on first use failed: the buckyos command, which downloads it, is not on PATH; try again with/);
    }

    const after = await render('ok');
    assert.equal(after.code, 0, `${where}: ${after.stderr}`);
    assert.equal(JSON.parse(after.stdout).pages, 3);
    assert.equal(buckyos.calls().length, 2);
    const again = await render('ok');
    assert.equal(again.code, 0, `${where}: ${again.stderr}`);
    assert.equal(buckyos.calls().length, 2, 'a browser that is there is not asked for');
    fs.rmSync(path.join(asked[5], 'online', 'chromium'), { recursive: true, force: true });
  }
});
