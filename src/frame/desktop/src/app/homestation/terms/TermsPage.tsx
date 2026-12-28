import { Check } from 'lucide-react'
import { useState } from 'react'
import { LoadingOrb } from '../../../components/LoadingOrb'
import { useI18n } from '../../../i18n/provider'
import { useHsNav } from '../navContext'
import { ColumnBody, PageHeader } from '../ui/primitives'
import { useToast } from '../ui/toastContext'
import { isTermsCurrent, TERMS_VERSION, useTermsGate } from './useTerms'

function Section({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <section className="hs-terms-section">
      <h3>{title}</h3>
      {children}
    </section>
  )
}

/** The BuckyOS HomeStation publishing agreement, version {@link TERMS_VERSION} (L1). */
export function AgreementText() {
  const { t } = useI18n()
  return (
    <div className="hs-terms-text" data-testid="hs-terms-text">
      <p className="hs-terms-meta">{t('homestation.terms.version', 'Version {{n}}', { n: TERMS_VERSION })}</p>
      <p>{t('homestation.terms.intro', 'Everything published through HomeStation — posts, articles, comments, likes, reposts and public bookmarks — is published under this agreement. It says what you keep as an author, what readers may do, and what you agree to as a reader.')}</p>
      <Section title={t('homestation.terms.yoursTitle', 'Your content is yours')}>
        <p>{t('homestation.terms.yours1', 'You keep the copyright to what you publish, and it can’t be taken from you. BuckyOS, HomeStation and the operator of your Zone gain no copyright because you published something.')}</p>
        <p>{t('homestation.terms.yours2', 'No one can talk you into signing away 100% of it either. The licence this agreement grants can’t be revoked and you are one of its licensees, so even if you later transfer your copyright, you keep the right to use your own work.')}</p>
      </Section>
      <Section title={t('homestation.terms.commentsTitle', 'Comments belong to the people who write them')}>
        <p>{t('homestation.terms.comments1', 'Comments, reposts and quotes that others publish on your posts are their own publications, and their copyright stays with them. You may leave them out of your own list, but you can’t delete or withdraw them for their authors.')}</p>
      </Section>
      <Section title={t('homestation.terms.readersTitle', 'What readers may do')}>
        <p>{t('homestation.terms.readers1', 'Think of sending a novel you wrote to a friend. Readers in the audience you chose, and their HomeStations, may permanently and for non-commercial purposes:')}</p>
        <ul>
          <li>{t('homestation.terms.readersRead', 'read, copy, cache, transcode and index it;')}</li>
          <li>{t('homestation.terms.readersLocal', 'process it locally, including with AI in their own Zone — summaries, translations, sorting;')}</li>
          <li>{t('homestation.terms.readersShare', 'share it with a reference: repost it, quote it (by its object ID, keeping your name and signature), or, as a collector, list public posts by reference.')}</li>
        </ul>
        <p>{t('homestation.terms.readers2', '“Permanently” means the permission doesn’t expire. When you withdraw a post, “Delete when notified” below applies.')}</p>
      </Section>
      <Section title={t('homestation.terms.permissionTitle', 'What needs the author’s permission')}>
        <p>{t('homestation.terms.permission1', 'Commercial use, and sharing without a reference — for example copying a post out and republishing it as one’s own — need the author’s own permission. Training an AI model that others will use counts as commercial use or redistribution. Such permission is arranged between the author and whoever asks for it; this agreement doesn’t set licences post by post.')}</p>
      </Section>
      <Section title={t('homestation.terms.downloadTitle', 'Publishing means allowing download')}>
        <p>{t('homestation.terms.download1', 'What you publish is an object signed by you, and your readers’ HomeStations download it and keep it. “View but don’t download” isn’t possible here. Withdrawing a post is a notice: copies already downloaded can’t be recalled.')}</p>
      </Section>
      <Section title={t('homestation.terms.deleteTitle', 'Delete when notified')}>
        <p>{t('homestation.terms.delete1', 'As a reader, you agree that when an author withdraws a post, your HomeStation stops showing it and deletes its copies, including those in your private bookmarks and Read later. Only a “withdrawn” placeholder and your bookmark record remain.')}</p>
        <p>{t('homestation.terms.delete2', 'This is an agreement between readers and authors. If someone else thinks a post infringes their rights, they should contact its author; once the author withdraws it, readers are notified to delete it.')}</p>
      </Section>
      <Section title={t('homestation.terms.changesTitle', 'Changes to this agreement')}>
        <p>{t('homestation.terms.changes1', 'This agreement may be updated. A post stays under the version in force when it was published, and HomeStation asks you again when a new version comes out.')}</p>
      </Section>
    </div>
  )
}

export function AgreeButton({ onAgree, className }: { onAgree: () => Promise<void>; className?: string }) {
  const { t } = useI18n()
  const toast = useToast()
  const [busy, setBusy] = useState(false)
  return (
    <button
      type="button"
      className={className ?? 'hs-btn is-primary is-block'}
      disabled={busy}
      data-testid="hs-terms-agree"
      onClick={() => {
        setBusy(true)
        onAgree().catch(() => toast({ text: t('homestation.terms.agreeFailed', 'Couldn’t save your agreement. Nothing was published; try again.'), tone: 'warning' })).finally(() => setBusy(false))
      }}
    >
      {busy ? <LoadingOrb size={16} decorative monochrome /> : null}
      {t('homestation.terms.agree', 'Agree and continue')}
    </button>
  )
}

export function TermsPage() {
  const { t, locale } = useI18n()
  const nav = useHsNav()
  const gate = useTermsGate()
  const accepted = isTermsCurrent(gate.acceptance) ? gate.acceptance : null
  return (
    <div className="flex h-full min-h-0 flex-col" data-testid="hs-terms">
      <PageHeader title={t('homestation.terms.shortTitle', 'Publishing agreement')} onBack={nav.back} backLabel={t('common.back', 'Back')} />
      <ColumnBody className={nav.isDesktop ? 'px-6 pb-8 pt-5' : 'px-4 pb-8 pt-4'}>
        <h1 className="text-[24px] font-semibold leading-8">{t('homestation.terms.title', 'BuckyOS HomeStation Publishing Agreement')}</h1>
        <AgreementText />
        <div className="hs-terms-status" data-testid="hs-terms-status" data-accepted={accepted ? 'true' : 'false'}>
          {accepted ? (
            <p className="flex items-start gap-2"><Check size={16} className="mt-[2px] flex-shrink-0" />{t('homestation.terms.agreedOn', 'You agreed to version {{n}} on {{date}}.', { n: accepted.version, date: new Date(accepted.acceptedAt).toLocaleDateString(locale, { year: 'numeric', month: 'long', day: 'numeric' }) })}</p>
          ) : gate.accept ? (
            <>
              <p>{t('homestation.terms.notYet', 'You can browse without agreeing. Posting, commenting, liking, reposting and public bookmarks need your agreement.')}</p>
              <AgreeButton onAgree={gate.accept} className="hs-btn is-primary mt-4" />
            </>
          ) : null}
        </div>
      </ColumnBody>
    </div>
  )
}
