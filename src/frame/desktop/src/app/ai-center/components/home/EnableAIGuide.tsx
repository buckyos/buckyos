import { useI18n } from '../../../../i18n/provider'

const providerPreviews = ['SN Router', 'OpenAI', 'Anthropic', 'Google', 'OpenRouter']

interface EnableAIGuideProps {
  onGetStarted: () => void
}

export function EnableAIGuide({ onGetStarted }: EnableAIGuideProps) {
  const { t } = useI18n()

  return (
    <div className="mx-auto flex max-w-xl flex-col items-center justify-center px-4 py-16 text-center md:py-24">
      <h1 className="aic-page-title mb-2">
        {t('aiCenter.enable.title', 'AI is not set up yet')}
      </h1>

      <p
        className="mb-8 max-w-md text-sm leading-5"
        style={{ color: 'var(--cp-muted)' }}
      >
        {t('aiCenter.enable.desc', 'Add an AI Provider so apps and Agents in this Zone can use AI.')}
      </p>

      <div className="mb-12 flex items-center gap-2">
        <button
          type="button"
          onClick={onGetStarted}
          className="aic-btn aic-btn-primary aic-q-touch px-5"
        >
          {t('aiCenter.enable.cta', 'Add a Provider')}
        </button>
        <button
          type="button"
          className="aic-btn aic-btn-ghost aic-q-touch"
        >
          {t('aiCenter.enable.learnMore', 'Learn about Providers')}
        </button>
      </div>

      <div className="flex flex-wrap justify-center gap-2">
        {providerPreviews.map((label) => (
          <span
            key={label}
            className="flex min-h-8 items-center rounded-lg px-3 text-[13px]"
            style={{
              background: 'var(--cp-surface)',
              border: '1px solid var(--aic-line)',
              color: 'var(--cp-muted)',
            }}
          >
            {label}
          </span>
        ))}
      </div>
    </div>
  )
}
