// The Desktop side of the zone-aicc DV on real Zones, after zone_aicc_provider_dv.mjs:
// alice's AI Center lists the keys it issued and the group policy that opens her AI,
// bob's lists alice's AICC as a Provider and offers "BuckyOS AICC" with bob's owner DID.
//   BUCKYOS_TEST_DNS=<sn ip> [BUCKYOS_TEST_CHROMIUM=<chrome>] node test/aicc_test/zone_aicc_provider_ui_dv.mjs
import { createHash } from 'node:crypto';
import { mkdtemp, mkdir } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { promisify } from 'node:util';
import { check, finish, log, lookup, rpc, zones } from '../nfs_server_test/attachment_dv_common.mjs';

const { chromium } = createRequire(new URL('../../src/frame/desktop/package.json', import.meta.url))('@playwright/test');
const directory = process.env.BUCKYOS_TEST_UI_OUT || tmpdir();
await mkdir(directory, { recursive: true });
const out = await mkdtemp(join(directory, 'zone-aicc-ui-'));
log('screenshots', { out });

async function desktop(user) {
  const domain = zones[user].host;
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
  const auth = await rpc(user, 'control-panel', 'auth.login', {
    username: user, password: sha(sha(`${password}${user}.buckyos`) + nonce), login_nonce: nonce, remember_me: true,
    target: { kind: 'system', service_id: 'control-panel' }, appid: 'control-panel',
  });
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
  return { browser, page, nav, errors };
}

{
  const { browser, page, nav, errors } = await desktop('alice');
  await nav('API Tokens');
  const tokens = page.getByTestId('api-tokens-page');
  await tokens.waitFor({ timeout: 60_000 });
  const group = tokens.locator('[data-testid="api-token"][data-kind="group"]').filter({ hasText: 'charlie (zone-aicc DV)' }).first();
  await group.waitFor({ timeout: 60_000 });
  await page.screenshot({ path: join(out, '1-alice-api-tokens.png'), fullPage: true });
  check(await group.getByTestId('api-token-state').getAttribute('data-status') === 'active', 'alice: the group key for charlie is listed as active');
  check((await tokens.getByTestId('api-token-url-openai-value').innerText()).endsWith(`${zones.alice.host}/kapi/aicc/openai/v1`), 'alice: the OpenAI base URL is this Zone');
  await nav('Policies');
  const peers = page.getByText('Open to outside use').first();
  await peers.waitFor({ timeout: 60_000 });
  await page.screenshot({ path: join(out, '2-alice-policies.png'), fullPage: true });
  check(await peers.isVisible(), 'alice: a policy shows "Open to outside use"');
  check(errors.length === 0, 'alice: no page errors', errors);
  await browser.close();
}
{
  const { browser, page, nav, errors } = await desktop('bob');
  await nav('Providers');
  const provider = page.getByText('zone-alice').first();
  await provider.waitFor({ timeout: 60_000 });
  await page.screenshot({ path: join(out, '3-bob-providers.png'), fullPage: true });
  check(await provider.isVisible(), "bob: alice's AICC is one of the Providers");
  await page.getByRole('button', { name: 'Add Provider' }).click();
  await page.getByRole('button', { name: /BuckyOS AICC/ }).click();
  await page.getByRole('button', { name: 'Next', exact: true }).click();
  const connection = page.getByTestId('zone-aicc-connection');
  await connection.waitFor({ timeout: 60_000 });
  await page.screenshot({ path: join(out, '4-bob-add-buckyos-aicc.png'), fullPage: true });
  check(await connection.getByTestId('zone-aicc-owner-did-value').innerText() === zones.bob.did, "bob: the card shows bob's owner DID to give to the other admin");
  check(errors.length === 0, 'bob: no page errors', errors);
  await browser.close();
}
finish('zone-aicc UI DV');
