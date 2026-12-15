import { useTranslation } from 'react-i18next'
import { CurrencyDisplay } from '@/components/shared/CurrencyDisplay'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { useMoney } from '@/hooks/use-money'
import { formatBankLabel } from '@/lib/bank-label'
import { formatDate, getLocale } from '@/lib/utils'
import { RenewalBadge } from './RenewalBadge'
import type { SmoothedCharges } from './recurring-summary'

/** What the quarterly and yearly charges cost per month, and the ones about to fall due. */
export function SmoothedChargesCard({ charges }: { charges: SmoothedCharges }) {
  const { t, i18n } = useTranslation()
  const money = useMoney()
  const locale = i18n?.resolvedLanguage ?? i18n?.language ?? getLocale()
  return (
    <Card>
      <CardHeader>
        <CardTitle className="text-base">{t('budget.recurring.smoothed.title')}</CardTitle>
      </CardHeader>
      <CardContent className="space-y-3">
        <div>
          <p className="flex items-baseline gap-1.5 tabular-nums">
            <CurrencyDisplay value={charges.total} className="text-2xl font-bold" />
            <span className="text-sm text-muted-foreground">{t('budget.recurring.kpi.perMonth')}</span>
          </p>
          <p className="mt-1 text-sm text-muted-foreground">
            {t('budget.recurring.smoothed.detail', {
              yearly: money.amount(charges.yearly),
              quarterly: money.amount(charges.quarterly),
            })}
          </p>
        </div>
        {charges.renewals.length > 0 && (
          <ul className="divide-y divide-border/60 border-t border-border/60">
            {charges.renewals.map(({ series, days }) => (
              <li key={series.id} className="flex items-center gap-3 py-2.5 text-sm last:pb-0">
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="truncate font-medium" title={series.label}>
                      {formatBankLabel(series.label, locale, (key, opts) => t(key, opts)).title}
                    </span>
                    <RenewalBadge days={days} />
                  </div>
                  <p className="mt-0.5 text-muted-foreground">{formatDate(series.nextDueDate!, getLocale())}</p>
                </div>
                <CurrencyDisplay value={series.expectedAmount} className="shrink-0 font-semibold tabular-nums" />
              </li>
            ))}
          </ul>
        )}
      </CardContent>
    </Card>
  )
}
