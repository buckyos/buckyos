// The Desktop side of the SN AICC DV on the ssotest Zones (see sn_aicc_provider_dv.mjs): alice's
// AI Center shows the Provider the SN gave her as "SN Router", what the SN says about it, and the
// SN's top-up and account pages.
//   BUCKYOS_TEST_DNS=<sn ip> [BUCKYOS_TEST_CHROMIUM=<chrome>] node test/aicc_test/sn_aicc_provider_ui_dv.mjs
// It shows whatever state the SN reports now; set one with `sn_aicc_env.mjs state <state>` and
// refresh the Provider first. When alice has deleted the Provider, it first adds it back with the
// one click Add Provider offers. Screenshots go to $BUCKYOS_TEST_UI_OUT (default: the temp directory).
import { createHash } from 'node:crypto';
import { mkdtemp, mkdir } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { promisify } from 'node:util';
import { check, finish, log, lookup, rpc, zones } from '../nfs_server_test/attachment_dv_common.mjs';

const { chromium } = createRequire(new URL('../../src/frame/desktop/package.json', import.meta.url))('@playwright/test');
const USER = 'alice';
const PROVIDER = 'sn-aicc-provider';
const directory = process.env.BUCKYOS_TEST_UI_OUT || tmpdir();
await mkdir(directory, { recursive: true });
const out = await mkdtemp(join(directory, 'sn-aicc-ui-'));
log('screenshots', { out });

const domain = zones[USER].host;
const address = await promisify(lookup)(domain, {});
const browser = await chromium.launch({
  executablePath: process.env.BUCKYOS_TEST_CHROMIUM?.trim() || undefined,
  args: ['--no-proxy-server', '--ignore-certificate-errors', `--host-resolver-rules=MAP ${domain} ${address},MAP *.${domain} ${address}`],
});
const context = await browser.newContext({ ignoreHTTPSErrors: true, serviceWorkers: 'allow', viewport: { width: 1440, height: 900 }, locale: 'en-US' });
const origin = `https://${domain}`;
const nonce = Date.now();
const sha = value => createHash('sha256').update(value).digest('base64');
const password = process.env.BUCKYOS_TEST_PASSWORD ?? 'bucky2025';
const auth = await rpc(USER, 'control-panel', 'auth.login', {
  username: USER, password: sha(sha(`${password}${USER}.buckyos`) + nonce), login_nonce: nonce, remember_me: true,
  target: { kind: 'system', service_id: 'control-panel' }, appid: 'control-panel',
});
const listed = async () => (await rpc(USER, 'aicc', 'provider.list', { view: 'manage' }, auth.session_token)).providers
  .find(view => view.provider_instance_name === PROVIDER);
const deleted = !(await listed());

await context.addCookies([{ name: 'buckyos_refresh_token', value: auth.refresh_token, url: origin, httpOnly: true, secure: true, sameSite: 'Lax' }]);
await context.addInitScript(({ origin, userInfo }) => {
  if (location.origin === origin) localStorage.setItem('user_info', JSON.stringify(userInfo));
}, { origin, userInfo: auth.user_info });
const page = await context.newPage();
const errors = [];
page.on('pageerror', error => errors.push(String(error)));
await page.goto(origin, { waitUntil: 'domcontentloaded' });
await page.getByTestId('desktop-app-ai-center').click({ timeout: 90_000 });
const nav = name => page.getByRole('navigation').getByRole('button', { name, exact: true }).click();

if (deleted) {
  await nav('Providers');
  await page.getByRole('button', { name: 'Add Provider' }).click();
  const add = page.getByTestId('provider-add-sn');
  await add.waitFor({ timeout: 60_000 });
  await page.screenshot({ path: join(out, '0-add-sn-router.png'), fullPage: true });
  await add.click();
  let added;
  for (let i = 0; i < 60 && !(added = await listed())?.upstream; i++) await new Promise(resolve => setTimeout(resolve, 2000));
  check(added?.enabled && added.provider_profile_id === 'zone-aicc', 'one click in Add Provider brings the deleted Provider back', added && { enabled: added.enabled, profile: added.provider_profile_id, base_url: added.base_url, auth: added.auth });
  check(await page.getByTestId('provider-add-sn-error').count() === 0, 'without an error');
  await page.screenshot({ path: join(out, '0-added.png'), fullPage: true });
  await page.goto(origin, { waitUntil: 'domcontentloaded' });
  await page.getByTestId('desktop-app-ai-center').click({ timeout: 90_000 });
}
const upstream = (await listed())?.upstream;
check(upstream, `${USER}'s AICC reports what the SN said`, upstream);
log('upstream', upstream);

await nav('Providers');
const card = page.getByRole('button', { name: /SN Router/ }).first();
await card.waitFor({ timeout: 60_000 });
check((await card.innerText()).includes('System managed'), 'the Provider is listed as SN Router, system managed', await card.innerText());
await card.click();
const notice = page.getByTestId('provider-notice');
await notice.waitFor({ timeout: 60_000 });
await page.screenshot({ path: join(out, `1-provider-${upstream.state}.png`), fullPage: true });
check(await notice.getAttribute('data-upstream-state') === upstream.state, `its page explains the state ${upstream.state}`, await notice.innerText());
log('notice', { text: await notice.innerText() });
if (upstream.message) {
  check((await page.getByTestId('provider-upstream-message').innerText()).includes(upstream.message), "with the SN's own words");
}
for (const [id, url] of [['provider-top-up', upstream.recharge_url], ['provider-manage', upstream.manage_url]]) {
  const link = page.getByTestId(id);
  if (url) check(await link.isVisible() && await link.getAttribute('href') === null, `${id} offers the action without a pre-generated login link`);
  else check(await link.count() === 0, `${id} is not offered without an address`);
}
if (upstream.base_url) check(await page.getByText(new URL(upstream.base_url).host).first().isVisible(), 'and names the AI server that serves the Zone');

await nav('Home');
const topUp = page.getByRole('button', { name: /SN Credit/ }).first();
if (upstream.recharge_url) {
  await topUp.waitFor({ timeout: 60_000 });
  check((await topUp.innerText()).includes('Top up'), 'Home has a card that opens the top-up page', await topUp.innerText());
} else {
  check(await page.getByText('SN Credit').count() === 0, 'Home has no SN Credit card without a top-up page');
}
await page.screenshot({ path: join(out, `2-home-${upstream.state}.png`), fullPage: true });

await nav('Providers');
await page.getByRole('button', { name: 'Add Provider' }).click();
await page.getByText(/BuckyOS AICC/).first().waitFor({ timeout: 60_000 });
check(await page.getByTestId('provider-add-sn').count() === 0, 'Add Provider does not offer SN Router again while she has it');
await page.screenshot({ path: join(out, '3-add-provider.png'), fullPage: true });

check(errors.length === 0, 'no page errors', errors);
await browser.close();
finish(`SN AICC UI (${upstream.state})`);
