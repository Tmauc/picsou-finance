import { useTranslation } from 'react-i18next'
import { ArrowSquareOut } from '@phosphor-icons/react'
import { Badge } from '@/components/ui/badge'
import { FORK_DOCUMENT_URL, FORK_THEMES, upstreamIssueUrl } from '@/lib/fork-features'
import { resolveWhatsNewLocale } from '@/lib/whats-new-latest'

/** Whether upstream has an issue for the same thing, which its own fix may one day replace. */
function UpstreamBadge({ issue }: { issue: number | null }) {
  const { t } = useTranslation()
  if (issue == null) {
    return <Badge variant="outline" className="font-normal text-muted-foreground">{t('whatsNew.forkOnly')}</Badge>
  }
  return (
    <Badge asChild variant="secondary" className="tabular-nums">
      <a href={upstreamIssueUrl(issue)} target="_blank" rel="noreferrer">
        {t('whatsNew.forkUpstream', { issue })}
      </a>
    </Badge>
  )
}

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
              {theme.items[locale].map((item, index) => (
                <li key={item} className="flex flex-wrap items-start gap-x-2.5 gap-y-1 sm:flex-nowrap">
                  <span className="mt-2 size-1.5 shrink-0 rounded-full bg-primary/70" aria-hidden="true" />
                  <span className="min-w-0 flex-1">{item}</span>
                  <span className="w-full pl-4 sm:w-auto sm:pl-0">
                    <UpstreamBadge issue={theme.upstream[index]} />
                  </span>
                </li>
              ))}
            </ul>
          </section>
        ))}
      </div>
    </div>
  )
}
