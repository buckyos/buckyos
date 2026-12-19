/* eslint-disable react-refresh/only-export-components -- the hook and the Back it renders */
/* A workspace screen on a phone has one title row, the system's (mobile-app-frame TODO T4.2): the canvas, the data
 * mode's tree and editor, an expanded Block and a control's page draw no bar of their own. Each puts its title, its Back,
 * its list and its menu into that row. The menu's first level is the row's "more"; an entry with a
 * level below opens that level as a sheet (as Files does), one without runs, a disabled one says why. */

import { useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import type { HeaderMenuItem } from 'buckyos/app-frame'
import { useMobileBackHandler, useMobileHeader, useWindowMenu, useWindowScope } from '../../../../desktop/windows/MobileNavContext'
import { useStore } from '../../state/hooks'
import { MenuList, type MenuItem } from '../shell/popover'
import { usePhone } from '../shell/shellContext'

export function usePhoneTitleRow(): boolean {
  const phone = usePhone()
  const scope = useWindowScope()
  return phone && scope !== ''
}

/** The keyboard can shrink or pan the visible part of the window without resizing the app. */
export function usePhoneViewport(phone: boolean) {
  const ref = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    const viewport = window.visualViewport
    const layer = ref.current
    if (!phone || !viewport || !layer) return
    const fit = () => {
      const bounds = layer.getBoundingClientRect()
      layer.style.setProperty('--aiws-view-top', `${Math.max(0, viewport.offsetTop - bounds.top)}px`)
      layer.style.setProperty('--aiws-view-bottom', `${Math.max(0, bounds.bottom - viewport.offsetTop - viewport.height)}px`)
    }
    fit()
    viewport.addEventListener('resize', fit)
    viewport.addEventListener('scroll', fit)
    return () => {
      viewport.removeEventListener('resize', fit)
      viewport.removeEventListener('scroll', fit)
      layer.style.removeProperty('--aiws-view-top')
      layer.style.removeProperty('--aiws-view-bottom')
    }
  }, [phone])
  return ref
}

export interface PhoneRow {
  title: string
  subtitle?: string | null
  titlePanel?: { open: boolean; toggle: () => void }
  /** The row's list button: the screen's own list, pressed while it is open. */
  list?: { open: boolean; toggle: () => void } | null
  /** Back inside the workspace; absent, Back is the shell's (leave the workspace). */
  back?: (() => void) | null
  /** The screen's menu, built when the row shows it and again when an entry is chosen. */
  menu?: (() => MenuItem[]) | null
  /** A page over the whole window (an expanded Block): the row shows only it. */
  cover?: boolean
}

/** Back of a page shown later: mounted when it applies, it is the latest one registered (the shell's comes first). */
function PhoneBack({ run }: { run: () => void }) {
  useMobileBackHandler(run)
  return null
}

/** Puts `row` into the system's title row (null: nothing). Returns what it draws itself: the Back it registers and the
 * sheet of a second level; the caller renders it. */
export function usePhoneRow(row: PhoneRow | null, sheet: { label: string; testId: string }): ReactNode {
  const store = useStore()
  const latest = useRef(row)
  useLayoutEffect(() => { latest.current = row })
  const [opened, setLevel] = useState<MenuItem | null>(null)
  const level = row ? opened : null
  useMobileHeader(row ? {
    title: row.title, subtitle: row.subtitle ?? null,
    title_panel: row.titlePanel ? { open: row.titlePanel.open } : null,
    list: row.list ? { active: row.list.open } : null,
  } : null, (event) => {
    if (event.kind === 'title' && event.id === undefined) latest.current?.titlePanel?.toggle()
    if (event.kind === 'list') latest.current?.list?.toggle()
  }, row?.cover ? { cover: true } : undefined)
  const entries: HeaderMenuItem[] = (row?.menu?.() ?? []).flatMap((item) => (item.separator || !item.label ? [] : [{
    id: item.id, label: item.label, ...(item.danger ? { danger: true } : {}), ...(item.checked ? { active: true } : {}),
  }]))
  useWindowMenu(entries, (id) => {
    const item = latest.current?.menu?.().find((entry) => entry.id === id)
    if (!item) return
    if (item.disabled) { if (item.reason) store.notify('info', item.reason); return }
    if (item.items) setLevel(item)
    else item.run?.()
  })
  return (
    <>
      {row?.back && <PhoneBack run={row.back} />}
      {level?.items && (
        <>
          <PhoneBack run={() => setLevel(null)} />
          <MenuList items={level.items} label={level.label ?? sheet.label} testId={sheet.testId} sheet onDone={() => setLevel(null)} />
        </>
      )}
    </>
  )
}
