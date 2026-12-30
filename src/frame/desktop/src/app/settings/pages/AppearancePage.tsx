import { Button, Dialog, DialogActions, DialogContent, DialogTitle, Slider, TextField } from '@mui/material'
import { useEffect, useId, useState } from 'react'
import { useI18n } from '../../../i18n/provider'
import { localeLabels } from '../../../i18n/language'
import { useThemeMode } from '../../../theme/provider'
import { fontSizeOptions } from '../../../theme/typography'
import { useSettingsSnapshot, useSettingsStore } from '../hooks/use-settings-store'
import { Section } from '../components/shared/Section'
import { WallpaperSection } from '../components/WallpaperSection'
import { ZoneColorSection } from '../components/ZoneColorSection'
import { mobileFeeds, type MobileFeed } from '@buckyos/desktop-shared/appearance/model'
import type { AppContentLoaderProps } from '../../types'
import type { GridDensity } from '../../../models/layout'
import type { SupportedLocale, SystemPreferencesInput, ThemeMode } from '../../../models/ui'
import { useDesktopUIStore, useDesktopUISnapshot } from '../../../models/DesktopUIDataModel'
import { SessionConflict } from '../../../desktop/session/DesktopNotices'
import { deviceTypes, useDeviceType, type DeviceTypeChoice } from '../../../desktop/session/deviceType'
import { deviceTypeStore, useDesktopSession } from '../../../desktop/session/store'
import type { HeldReason } from '../../../desktop/session/sync'
import { OwnLook } from '../components/OwnLook'
import { deviceTypeNames, useDeviceTypeName } from '../../../desktop/session/typeName'

const mobileFeedLabels: Record<MobileFeed, string> = { homestation: 'HomeStation', activity: 'All activity' }

const iconSizeOptions: { value: GridDensity; label: string }[] = [
  { value: 'small', label: 'Small' },
  { value: 'medium', label: 'Medium' },
  { value: 'large', label: 'Large' },
]

function FontSizeSection() {
  const { t } = useI18n()
  const { fontSize, fontSizeRemembered, setFontSize } = useThemeMode()
  const name = useId()
  const title = t('settings.appearance.fontSize', 'Font size')
  return (
    <Section title={title} description={t('settings.appearance.fontSize.hint', 'Applies to this device only.')} testId="settings-font-size">
      <div className="grid grid-cols-3 gap-1.5" role="radiogroup" aria-label={title}>
        {fontSizeOptions.map(size => (
          <label
            key={size.value}
            className="flex min-h-11 cursor-pointer flex-col items-center gap-1 rounded-lg border px-0.5 py-2 text-center has-[:focus-visible]:ring-2 has-[:focus-visible]:ring-[var(--cp-focus-ring)]"
            style={{
              borderColor: fontSize === size ? 'var(--cp-accent)' : 'var(--cp-border)',
              background: fontSize === size ? 'color-mix(in srgb, var(--cp-accent) 8%, var(--cp-surface))' : 'var(--cp-surface)',
            }}
          >
            <span className="flex flex-1 items-center text-balance font-medium leading-snug [overflow-wrap:anywhere]" style={{ fontSize: `${0.875 * size.scale}rem` }}>
              {t(`settings.appearance.fontSize.${size.value}`, size.label)}
            </span>
            <span className="flex items-center gap-1.5 text-xs text-[color:var(--cp-muted)]">
              <input
                type="radio"
                name={name}
                value={size.value}
                checked={fontSize === size}
                onChange={() => setFontSize(size)}
                className="accent-[var(--cp-accent)]"
              />
              {Math.round(size.scale * 100)}%
            </span>
          </label>
        ))}
      </div>
      {!fontSizeRemembered && (
        <p className="mt-2 text-sm text-[color:var(--cp-warning)]" role="alert">
          {t('settings.desktop.device.notKept', 'This browser could not remember your choice; it lasts until the page is closed.')}
        </p>
      )}
    </Section>
  )
}

interface AppearancePageProps {
  appProps: AppContentLoaderProps
}

/** The desktop's current preferences, so one changed field is saved with all the others intact. */
function currentPreferences(appProps: AppContentLoaderProps, locale: SupportedLocale): SystemPreferencesInput {
  return {
    locale,
    theme: appProps.themeMode === 'dark' ? 'dark' : 'light',
    deadZoneTop: appProps.layoutState.deadZone.top,
    deadZoneBottom: appProps.layoutState.deadZone.bottom,
    deadZoneLeft: appProps.layoutState.deadZone.left,
    deadZoneRight: appProps.layoutState.deadZone.right,
    titleBarOpacity: appProps.windowAppearance.titleBarOpacity,
    backgroundOpacity: appProps.windowAppearance.backgroundOpacity,
  }
}

function OpacitySlider({
  label,
  value,
  onCommit,
  testId,
}: {
  label: string
  value: number
  onCommit: (value: number) => void
  testId: string
}) {
  const [draft, setDraft] = useState<number | null>(null)
  const shown = draft ?? value
  return (
    <div>
      <div className="flex items-center justify-between text-sm">
        <span style={{ color: 'var(--cp-text)' }}>{label}</span>
        <span style={{ color: 'var(--cp-muted)' }}>{shown}%</span>
      </div>
      <Slider
        size="small"
        min={0}
        max={100}
        value={shown}
        onChange={(_, next) => setDraft(next as number)}
        onChangeCommitted={(_, next) => {
          setDraft(null)
          onCommit(next as number)
        }}
        slotProps={{ input: { 'aria-label': label, 'data-testid': testId } as never }}
      />
    </div>
  )
}

const heldText: Record<HeldReason, [string, string]> = {
  server: ['settings.desktop.sync.server', 'This Zone runs an older system that cannot sync the desktop yet.'],
  format: ['settings.desktop.sync.format', 'Another device saved this with a newer version. Update this device to sync again.'],
  size: ['settings.desktop.sync.size', 'There are too many items on the desktop to sync their arrangement.'],
}

function DeviceDesktop() {
  const { t } = useI18n()
  const { choice, source, remembered } = useDeviceType(deviceTypeStore)
  const type = useDeviceTypeName()
  const { scope, status } = useDesktopSession()
  const sourceText = !remembered
    ? t('settings.desktop.device.notKept', 'This browser could not remember your choice; it lasts until the page is closed.')
    : source === 'manual'
      ? t('settings.desktop.device.manual', 'You chose {{type}}. Only this device remembers it.', { type })
      : source === 'host'
        ? t('settings.desktop.device.host', 'The BuckyOS app says this is a {{type}}.', { type })
        : t('settings.desktop.device.detected', 'Detected as a {{type}}.', { type })
  return (
    <div className="mb-4 space-y-2" data-testid="settings-device-desktop" data-device-type={deviceTypeStore.getSnapshot().type}>
      <TextField
        select
        size="small"
        className="w-full sm:w-1/2"
        label={t('settings.desktop.device', 'This device uses the desktop of')}
        helperText={`${sourceText} ${t('settings.desktop.device.shared', 'Devices of one kind share how the desktop is arranged.')}`}
        value={choice}
        onChange={(event) => deviceTypeStore.choose(event.target.value as DeviceTypeChoice)}
        SelectProps={{ native: true }}
        inputProps={{ 'data-testid': 'settings-device-type' }}
      >
        <option value="auto">{t('settings.desktop.device.auto', 'Automatic')}</option>
        {deviceTypes.map((value) => (
          <option key={value} value={value}>{t(`settings.desktop.device.${value}`, deviceTypeNames[value])}</option>
        ))}
      </TextField>
      {scope ? (
        <div className="space-y-1 text-sm leading-6" data-testid="settings-desktop-sync" data-state={status.state}>
          <p style={{ color: status.state === 'synced' ? 'var(--cp-muted)' : 'var(--cp-text)' }} role="status">
            {status.state === 'synced'
              ? t('settings.desktop.sync.synced', 'Synced')
              : status.state === 'conflict'
                ? t('settings.desktop.sync.conflict', 'Needs your choice')
                : t('settings.desktop.sync.local', 'Saved on this device only')}
            {status.state === 'local' ? ` · ${status.held ? t(...heldText[status.held]) : t('settings.desktop.sync.later', 'It is sent as soon as the Zone can be reached.')}` : ''}
          </p>
          {status.stored ? null : (
            <p style={{ color: 'var(--cp-warning)' }} role="alert">
              {t('settings.desktop.sync.storage', 'This browser could not keep the change. Leave this page open until it is synced.')}
            </p>
          )}
          {status.conflicts.map((key) => <SessionConflict key={key} stateKey={key} />)}
        </div>
      ) : null}
    </div>
  )
}

function ConfirmedAction({ testId, label, hint, title, detail, action, run }: {
  testId: string
  label: string
  hint: string
  title: string
  detail: string
  action: string
  run: () => Promise<string | null>
}) {
  const { t } = useI18n()
  const [confirming, setConfirming] = useState(false)
  const [busy, setBusy] = useState(false)
  const [done, setDone] = useState<string | null>(null)
  const confirm = async () => {
    setBusy(true)
    const result = await run()
    setBusy(false)
    setConfirming(false)
    setDone(result)
  }
  return (
    <div className="mt-4 space-y-2">
      <Button size="small" variant="outlined" disabled={busy} onClick={() => setConfirming(true)} data-testid={testId}>
        {label}
      </Button>
      <p className="text-xs leading-5" style={{ color: 'var(--cp-muted)' }} role={done ? 'status' : undefined} data-testid={`${testId}-note`}>
        {done ?? hint}
      </p>
      <Dialog open={confirming} onClose={busy ? undefined : () => setConfirming(false)} fullWidth maxWidth="xs" data-testid={`${testId}-dialog`}>
        <DialogTitle>{title}</DialogTitle>
        <DialogContent>
          <p className="text-sm leading-6" style={{ color: 'var(--cp-muted)' }}>{detail}</p>
        </DialogContent>
        <DialogActions>
          <Button variant="text" disabled={busy} onClick={() => setConfirming(false)}>{t('common.cancel', 'Cancel')}</Button>
          <Button variant="contained" disabled={busy} onClick={() => void confirm()} data-testid={`${testId}-confirm`}>
            {action}
          </Button>
        </DialogActions>
      </Dialog>
    </div>
  )
}

function RestoreDesktop() {
  const { t } = useI18n()
  const desktop = useDesktopUIStore()
  const type = useDeviceTypeName()
  const { scope } = useDesktopSession()
  return (
    <>
      {scope ? (
        <ConfirmedAction
          testId="settings-restore-desktop"
          label={t('settings.desktop.restoreLayout', 'Restore the default {{type}} layout', { type })}
          hint={t('settings.desktop.restoreLayoutHint', 'Puts the icons and widgets of your {{type}} desktop back in the default arrangement, on every {{type}} you use. Other kinds of devices, the items on the desktop and open windows stay as they are.', { type })}
          title={t('settings.desktop.restoreLayoutConfirm', 'Restore the default {{type}} layout?', { type })}
          detail={t('settings.desktop.restoreLayoutHint', 'Puts the icons and widgets of your {{type}} desktop back in the default arrangement, on every {{type}} you use. Other kinds of devices, the items on the desktop and open windows stay as they are.', { type })}
          action={t('settings.appearance.restoreDesktopAction', 'Restore')}
          run={async () => (desktop.restoreLayout() ? t('settings.desktop.restoreLayoutDone', 'The {{type}} desktop is back in the default arrangement.', { type }) : null)}
        />
      ) : null}
      <ConfirmedAction
        testId="settings-restore-items"
        label={t('settings.desktop.restoreItems', 'Add back missing default items')}
        hint={t('settings.desktop.restoreItemsHint', 'Puts the default shortcuts and widgets you removed back into the Desktop folder. They appear on the desktop of all your devices. Nothing you added is removed.')}
        title={t('settings.desktop.restoreItemsConfirm', 'Add back the missing default items?')}
        detail={t('settings.desktop.restoreItemsHint', 'Puts the default shortcuts and widgets you removed back into the Desktop folder. They appear on the desktop of all your devices. Nothing you added is removed.')}
        action={t('settings.desktop.restoreItemsAction', 'Add back')}
        run={async () => {
          const added = await desktop.restoreMissingItems()
          if (added === null) return null
          return added
            ? t('settings.desktop.restoreItemsDone', 'Added back {{count}} default items.', { count: added })
            : t('settings.desktop.restoreItemsNone', 'All default items are on the desktop already.')
        }}
      />
    </>
  )
}

export function AppearancePage({ appProps }: AppearancePageProps) {
  const { t, preferredLocale } = useI18n()
  const { desktopIconSize, mobileFeed } = useSettingsSnapshot()
  const store = useSettingsStore()
  const desktop = useDesktopUIStore()
  const { layoutState } = useDesktopUISnapshot()
  const hasSystemInfo = layoutState?.pages.some((page) => page.items.some((item) => item.type === 'widget' && item.widgetType === 'system-info'))
  const save = (patch: Partial<SystemPreferencesInput>) => appProps.onSaveSettings({ ...currentPreferences(appProps, preferredLocale), ...patch })
  useEffect(() => {
    void desktop.loadDesktopFolder()
  }, [desktop])

  return (
    <div className="space-y-4" data-testid="settings-appearance-page">
      <Section title={t('settings.appearance.themeLanguage', 'Theme & Language')}>
        <div className="grid gap-3 sm:grid-cols-2">
          <TextField
            select
            size="small"
            label={t('common.theme', 'Theme')}
            value={appProps.themeMode === 'dark' ? 'dark' : 'light'}
            onChange={(event) => save({ theme: event.target.value as ThemeMode })}
            SelectProps={{ native: true }}
            inputProps={{ 'data-testid': 'settings-theme' }}
          >
            <option value="light">{t('common.light', 'Light')}</option>
            <option value="dark">{t('common.dark', 'Dark')}</option>
          </TextField>

          <TextField
            select
            size="small"
            label={t('common.language', 'Language')}
            value={preferredLocale}
            onChange={(event) => save({ locale: event.target.value as SupportedLocale })}
            SelectProps={{ native: true }}
            inputProps={{ 'data-testid': 'settings-language' }}
          >
            {Object.entries(localeLabels).map(([value, label]) => (
              <option key={value} value={value}>
                {label}
              </option>
            ))}
          </TextField>
        </div>
      </Section>

      <FontSizeSection />

      <ZoneColorSection />

      <WallpaperSection pageCount={appProps.layoutState.pages.length} />

      <Section title={t('settings.appearance.desktop', 'Desktop')}>
        <DeviceDesktop />
        <div className="mb-4 space-y-2">
          <Button
            size="small"
            variant="outlined"
            disabled={!desktop.canEditDesktop() || hasSystemInfo}
            onClick={() => void desktop.addWidgetToDesktop('system-info')}
            data-testid="settings-add-system-info"
          >
            {hasSystemInfo ? t('systemInfo.added', 'System info is on your desktop') : t('systemInfo.add', 'Add system info to desktop')}
          </Button>
          <p className="text-xs leading-5" style={{ color: 'var(--cp-muted)' }}>
            {t('systemInfo.addHint', 'Shows the system version, signed-in account and Zone. Drag to move; use its context menu to remove.')}
          </p>
        </div>
        <TextField
          select
          size="small"
          className="w-full sm:w-1/2"
          label={t('settings.appearance.iconSize', 'Desktop icon size')}
          value={desktopIconSize}
          onChange={(event) => store.setDesktopIconSize(event.target.value as GridDensity)}
          SelectProps={{ native: true }}
          inputProps={{ 'data-testid': 'settings-icon-size' }}
        >
          {iconSizeOptions.map((option) => (
            <option key={option.value} value={option.value}>
              {t(`settings.appearance.iconSize.${option.value}`, option.label)}
            </option>
          ))}
        </TextField>
        <div className="mt-2">
          <OwnLook field="iconSize" />
        </div>
        <RestoreDesktop />
      </Section>

      <Section title={t('settings.appearance.windows', 'Windows')}>
        <div className="space-y-3 sm:w-1/2">
          <OpacitySlider
            label={t('settings.titleBarOpacity', 'Window title bar opacity')}
            value={appProps.windowAppearance.titleBarOpacity}
            onCommit={(value) => save({ titleBarOpacity: value })}
            testId="settings-titlebar-opacity"
          />
          <OpacitySlider
            label={t('settings.backgroundOpacity', 'Window background opacity')}
            value={appProps.windowAppearance.backgroundOpacity}
            onCommit={(value) => save({ backgroundOpacity: value })}
            testId="settings-background-opacity"
          />
        </div>
      </Section>

      <Section title={t('settings.mobileFeed.title', 'BuckyOS APP on your phone')}>
        <TextField
          select
          size="small"
          className="w-full sm:w-1/2"
          label={t('settings.mobileFeed.label', 'Feed tab opens on')}
          helperText={t('settings.mobileFeed.hint', 'What the feed tab shows first; you can switch between the two there.')}
          value={mobileFeed}
          onChange={(event) => store.setMobileFeed(event.target.value as MobileFeed)}
          SelectProps={{ native: true }}
          inputProps={{ 'data-testid': 'settings-mobile-feed' }}
        >
          {mobileFeeds.map((feed) => (
            <option key={feed} value={feed}>
              {t(`settings.mobileFeed.${feed}`, mobileFeedLabels[feed])}
            </option>
          ))}
        </TextField>
      </Section>
    </div>
  )
}
