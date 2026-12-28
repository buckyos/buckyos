import {
  CONTROL_PANEL_SERVICE_ID,
  buildAuthLoginTargetParams,
  isSysDesktopPage,
  resourceShareLoginId,
  sysDesktopOrigin,
} from '../../src/auth/loginTarget.ts'

function assertEquals(actual: unknown, expected: unknown) {
  const actualJson = JSON.stringify(actual)
  const expectedJson = JSON.stringify(expected)
  if (actualJson !== expectedJson) {
    throw new Error(`expected ${expectedJson}, got ${actualJson}`)
  }
}

Deno.test('SSO login target contains only redirect_url', () => {
  assertEquals(
    buildAuthLoginTargetParams('https://files.test.buckyos.io/'),
    { redirect_url: 'https://files.test.buckyos.io/' },
  )
})

Deno.test('direct login targets the Control Panel system service', () => {
  assertEquals(buildAuthLoginTargetParams(''), {
    target: {
      kind: 'system',
      service_id: CONTROL_PANEL_SERVICE_ID,
    },
  })
})

Deno.test('a resource invitation login requires a valid invite ID on this origin', () => {
  const origin = 'https://zone.example'
  const id = 'inv-MockDirectedShareForBob000000000'
  const path = '/sso/share/' + id
  assertEquals(resourceShareLoginId(origin + path + '?flag&mode=edit#comments', origin), id)
  for (const target of [
    'https://other.example' + path,
    'https://zone.example:8443' + path,
    'https://other.example@zone.example' + path,
    'http://zone.example' + path,
    origin + path + '/next',
    origin + path.slice(0, -1),
    origin + '/login?redirect_url=' + origin + path,
    'not a url',
  ]) {
    assertEquals(resourceShareLoginId(target, origin), null)
  }
})

Deno.test('the Desktop on sys.<zone> is told apart from other Zone pages', () => {
  assertEquals(sysDesktopOrigin('https://buckyos.ai'), 'https://sys.buckyos.ai')
  assertEquals(sysDesktopOrigin('http://test.buckyos.io:3180'), 'http://sys.test.buckyos.io:3180')
  assertEquals(isSysDesktopPage('https://sys.buckyos.ai/app/ai-center?x=1#y', 'https://buckyos.ai'), true)
  assertEquals(isSysDesktopPage('http://sys.test.buckyos.io:3180/', 'http://test.buckyos.io:3180'), true)
  for (const page of [
    'https://buckyos.ai/app/ai-center',
    'https://www.buckyos.ai/',
    'https://files.buckyos.ai/',
    'https://sys.other.zone/',
    'http://sys.buckyos.ai/',
    'https://sys.buckyos.ai:8443/',
    '',
    'not a url',
  ]) {
    assertEquals(isSysDesktopPage(page, 'https://buckyos.ai'), false)
  }
  // on sys.<zone> itself nothing is "the sys Desktop of" this origin
  assertEquals(isSysDesktopPage('https://sys.buckyos.ai/', 'https://sys.buckyos.ai'), false)
})
