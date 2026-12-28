import { AppIcon, TierBadge } from '../../components/DesktopVisuals'
import { appIconSurfaceStyle } from '../../components/DesktopVisualTokens'
import { PanelIntro } from '../../components/AppPanelPrimitives'
import { useI18n } from '../../i18n/provider'
import { useFormFactor } from '../../models/DesktopUIDataModel'

export function MarketAppPanel() {
  const { t } = useI18n()
  // A phone's title row already shows the App's name: only the description stays.
  const phone = useFormFactor() === 'mobile'
  const cards = [
    {
      id: 'settings',
      labelKey: 'apps.settings',
      bodyKey: 'market.card.settings.body',
      iconKey: 'settings',
      accent: 'var(--cp-app-blue)',
      tier: 'system' as const,
    },
    {
      id: 'files',
      labelKey: 'apps.files',
      bodyKey: 'market.card.files.body',
      iconKey: 'files',
      accent: 'var(--cp-app-green)',
      tier: 'sdk' as const,
    },
    {
      id: 'studio',
      labelKey: 'apps.studio',
      bodyKey: 'market.card.studio.body',
      iconKey: 'studio',
      accent: 'var(--cp-app-amber)',
      tier: 'sdk' as const,
    },
    {
      id: 'docs',
      labelKey: 'apps.docs',
      bodyKey: 'market.card.docs.body',
      iconKey: 'docs',
      accent: 'var(--cp-app-violet)',
      tier: 'external' as const,
    },
    {
      id: 'demos',
      labelKey: 'apps.demos',
      bodyKey: 'market.card.demos.body',
      iconKey: 'demos',
      accent: 'var(--cp-app-violet)',
      tier: 'sdk' as const,
    },
  ]

  return (
    <div className="space-y-4">
      {phone ? (
        <p className="text-sm leading-6 text-[color:var(--cp-muted)]" data-testid="market-intro">{t('market.body')}</p>
      ) : (
        <PanelIntro
          kicker={t('market.launcher')}
          title={t('market.title')}
          body={t('market.body')}
        />
      )}
      <div className="grid gap-3 sm:grid-cols-2">
        {cards.map((app) => (
          <div key={app.id} className="shell-subtle-panel p-4">
            <div className="flex items-start justify-between gap-3">
              <div className="flex items-start gap-3">
                <span
                  className="flex h-12 w-12 items-center justify-center rounded-[12px]"
                  style={appIconSurfaceStyle(app.accent)}
                >
                  <AppIcon iconKey={app.iconKey} className="text-white" />
                </span>
                <div>
                  <p className="font-display text-lg font-semibold">{t(app.labelKey)}</p>
                  <p className="mt-1 text-sm leading-6 text-[color:var(--cp-muted)]">
                    {t(app.bodyKey)}
                  </p>
                </div>
              </div>
              <TierBadge tier={app.tier} />
            </div>
          </div>
        ))}
      </div>
    </div>
  )
}
