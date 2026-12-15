import { useTranslation } from 'react-i18next'
import { ArrowSquareOut } from '@phosphor-icons/react'
import { Badge } from '@/components/ui/badge'
import { FORK_DOCUMENT_URL, FORK_THEMES } from '@/lib/fork-features'
import { resolveWhatsNewLocale } from '@/lib/whats-new-latest'

/** What this fork adds to Picsou, by theme: the "Fork (mauc)" tab of Settings and What's new. */
export function ForkFeatures() {
  const { t, i18n } = useTranslation()
  const locale = resolveWhatsNewLocale(i18n.resolvedLanguage ?? i18n.language)

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <p className="text-sm text-muted-foreground">{t('whatsNew.forkSubtitle')}</p>
        <a
          href={FORK_DOCUMENT_URL}
          target="_blank"
          rel="noreferrer"
          className="inline-flex shrink-0 items-center gap-1 text-xs font-medium text-primary hover:underline"
        >
          <span>{t('whatsNew.seeMore')}</span>
          <ArrowSquareOut className="size-3" aria-hidden="true" />
        </a>
      </div>
      <div className="divide-y divide-border/60">
        {FORK_THEMES.map((theme) => (
          <section key={theme.id} aria-labelledby={`fork-${theme.id}`} className="py-5 first:pt-0 last:pb-0">
            <div className="mb-3 flex items-center gap-2">
              <h3 id={`fork-${theme.id}`} className="text-sm font-semibold text-foreground">
                {theme.title[locale]}
              </h3>
              <Badge variant="secondary" className="tabular-nums">{theme.items[locale].length}</Badge>
            </div>
            <ul className="space-y-2 text-sm text-foreground/90">
              {theme.items[locale].map((item) => (
                <li key={item} className="flex items-start gap-2.5">
                  <span className="mt-2 size-1.5 shrink-0 rounded-full bg-primary/70" aria-hidden="true" />
                  <span>{item}</span>
                </li>
              ))}
            </ul>
          </section>
        ))}
      </div>
    </div>
  )
}
