import { Button, Dialog, DialogActions, DialogContent, DialogTitle, Slider, TextField } from '@mui/material'
import { useState } from 'react'
import { useI18n } from '../../../i18n/provider'
import { useSettingsSnapshot, useSettingsStore } from '../hooks/use-settings-store'
import { Section } from '../components/shared/Section'
import { WallpaperSection } from '../components/WallpaperSection'
import { ZoneColorSection } from '../components/ZoneColorSection'
import { mobileFeeds, type MobileFeed } from '../../../shared/appearance/model.ts'
import { localeLabels } from '../../../mock/data'
import type { AppContentLoaderProps } from '../../types'
import type { GridDensity } from '../../../models/layout'
import type { SupportedLocale, SystemPreferencesInput, ThemeMode } from '../../../models/ui'
import { useDesktopUIStore, useDesktopUISnapshot } from '../../../models/DesktopUIDataModel'

const mobileFeedLabels: Record<MobileFeed, string> = { homestation: 'HomeStation', activity: 'All activity' }

const iconSizeOptions: { value: GridDensity; label: string }[] = [
  { value: 'small', label: 'Small' },
  { value: 'medium', label: 'Medium' },
  { value: 'large', label: 'Large' },
]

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

/** Puts this device's desktop items back in the default arrangement, after a confirmation (it replaces the arrangement). */
function RestoreDesktop() {
  const { t } = useI18n()
  const desktop = useDesktopUIStore()
  const [confirming, setConfirming] = useState(false)
  const [busy, setBusy] = useState(false)
  const [restored, setRestored] = useState(false)
  const restore = async () => {
    setBusy(true)
    const restored = await desktop.restoreDefaults()
    setBusy(false)
    setConfirming(false)
    setRestored(restored)
  }
  return (
    <div className="mt-4 space-y-2">
      <Button size="small" variant="outlined" disabled={busy} onClick={() => setConfirming(true)} data-testid="settings-restore-desktop">
        {t('settings.appearance.restoreDesktop', 'Restore default desktop')}
      </Button>
      <p className="text-xs leading-5" style={{ color: 'var(--cp-muted)' }} role={restored ? 'status' : undefined} data-testid="settings-restore-desktop-note">
        {restored
          ? t('settings.appearance.restoreDesktopDone', 'The desktop is back in the default arrangement.')
          : t('settings.appearance.restoreDesktopHint', 'Puts the icons and widgets on this device back in the default arrangement and adds back the default ones you removed. Nothing you added is removed.')}
      </p>
      <Dialog open={confirming} onClose={busy ? undefined : () => setConfirming(false)} fullWidth maxWidth="xs" data-testid="settings-restore-desktop-dialog">
        <DialogTitle>{t('settings.appearance.restoreDesktopConfirm', 'Restore the default desktop?')}</DialogTitle>
        <DialogContent>
          <p className="text-sm leading-6" style={{ color: 'var(--cp-muted)' }}>
            {t('settings.appearance.restoreDesktopDetail', 'The way you arranged the desktop on this device will be replaced. Other devices keep their arrangement.')}
          </p>
        </DialogContent>
        <DialogActions>
          <Button variant="text" disabled={busy} onClick={() => setConfirming(false)}>{t('common.cancel', 'Cancel')}</Button>
          <Button variant="contained" disabled={busy} onClick={() => void restore()} data-testid="settings-restore-desktop-confirm">
            {t('settings.appearance.restoreDesktopAction', 'Restore')}
          </Button>
        </DialogActions>
      </Dialog>
    </div>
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

      <ZoneColorSection />

      <WallpaperSection pageCount={appProps.layoutState.pages.length} />

      <Section title={t('settings.appearance.desktop', 'Desktop')}>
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
