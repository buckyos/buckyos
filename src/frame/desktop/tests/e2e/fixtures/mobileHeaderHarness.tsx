/* eslint-disable react-refresh/only-export-components */
/* The phone's title row on its own, for specs that drive it in the dev server's page (`await import('/tests/…')`): two
 * registrations of one window, as two parts of an App would make them with `useMobileHeader`, and the row the shell
 * draws from them, which hands each event to the part that set what was used. */

import { useEffect, useState } from 'react'
import { createRoot } from 'react-dom/client'
import type { HeaderEvent, HeaderState } from 'buckyos/app-frame'
import { MobileAppHeader } from '../../../src/desktop/MobileAppHeader'
import { MobileNavProvider, MobileWindowScope, useMobileHeader, useWindowChrome, useWindowChromeStore } from '../../../src/desktop/windows/MobileNavContext'
import { I18nProvider } from '../../../src/i18n/provider'
import { headerModel } from '@buckyos/desktop-shared/appframe/header'

const WINDOW = 'harness'

export interface HeaderHarness {
  /** Sets what the part registered first (`base`) or after it (`top`) puts into the row. */
  set(part: 'base' | 'top', header: HeaderState): void
  /** What each part heard, in order. */
  events: Array<{ part: 'base' | 'top'; event: HeaderEvent }>
}

function Part({ part, harness }: { part: 'base' | 'top'; harness: HeaderHarness & { setters: Map<string, (header: HeaderState) => void> } }) {
  const [header, setHeader] = useState<HeaderState>({})
  useEffect(() => { harness.setters.set(part, setHeader) }, [harness, part])
  useMobileHeader(header, (event) => harness.events.push({ part, event }))
  return null
}

function Row() {
  const store = useWindowChromeStore()
  const chrome = useWindowChrome(WINDOW)
  const model = headerModel({ ...chrome.header, menu: chrome.menu }, { kind: 'immersive', fallbackTitle: 'Harness', mainWindow: true, canGoBack: false })
  return (
    <MobileAppHeader
      connectionState="online"
      model={model}
      onAvatar={() => undefined}
      onBack={() => undefined}
      onEvent={(event) => store?.dispatch(WINDOW, event)}
      onMenu={(id) => store?.selectMenu(WINDOW, id)}
      safeTop={0}
      scrolled={false}
      secondRowHidden={false}
      systemItems={[]}
      user={null}
    />
  )
}

/** Hides the page and draws the row alone over it. */
export function mountHeaderHarness(): HeaderHarness {
  const setters = new Map<string, (header: HeaderState) => void>()
  const harness = { events: [], setters, set: (part: 'base' | 'top', header: HeaderState) => setters.get(part)?.(header) } as HeaderHarness & { setters: typeof setters }
  document.getElementById('root')?.setAttribute('hidden', '')
  const host = document.createElement('div')
  host.dataset.testid = 'header-harness'
  document.body.append(host)
  createRoot(host).render(
    <I18nProvider locale="en">
      <MobileNavProvider>
        <MobileWindowScope windowId={WINDOW}>
          <Part part="base" harness={harness} />
          <Part part="top" harness={harness} />
          <Row />
        </MobileWindowScope>
      </MobileNavProvider>
    </I18nProvider>,
  )
  return harness
}
