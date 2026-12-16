import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { MerchantAvatar } from '@/components/shared/MerchantAvatar'
import { TransactionDetailSheet } from '@/components/shared/TransactionDetailSheet'
import { CurrencyDisplay } from '@/components/shared/CurrencyDisplay'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card, CardContent } from '@/components/ui/card'
import {
  useBudgetAnomalies,
  useCategories,
  useCategorize,
  useDismissAnomaly,
  useMerchantLogoUrl,
  usePatchTransaction,
} from '@/features/budget/hooks'
import { useMoney } from '@/hooks/use-money'
import { extractErrorMessage } from '@/lib/errors'
import { transactionDescription } from '@/lib/transactions'
import { formatDate } from '@/lib/utils'
import type { BudgetAnomaly } from '@/types/api'

/** Beyond this many, the inbox below would leave the screen. */
const COLLAPSED = 5

function useReason() {
  const { t } = useTranslation()
  const money = useMoney()
  return ({ kind, duplicateOf, categoryMedian, transaction }: BudgetAnomaly) =>
    kind === 'DUPLICATE'
      ? t('budget.anomalies.duplicateReason', {
          date: formatDate(duplicateOf?.date ?? transaction.date),
        })
      : t('budget.anomalies.outlierReason', {
          category: transaction.categoryName,
          amount: money.amount(categoryMedian ?? 0),
        })
}

/**
 * The charges taken twice and the unusual purchases, to open or to mark as legitimate. Silent
 * when there is nothing to check: it is an extra above the categorization inbox.
 */
export function AnomaliesCard() {
  const { t } = useTranslation()
  const { data: anomalies = [] } = useBudgetAnomalies()
  const { data: categories } = useCategories()
  const dismiss = useDismissAnomaly()
  const categorize = useCategorize()
  const patchTransaction = usePatchTransaction()
  const logoUrlFor = useMerchantLogoUrl()
  const reason = useReason()
  const [expanded, setExpanded] = useState(false)
  const [openId, setOpenId] = useState<number | null>(null)

  if (anomalies.length === 0) return null
  // Read from the list, so the sheet follows what an edit changed.
  const opened = anomalies.find((a) => a.transaction.id === openId)?.transaction ?? null
  const shown = expanded ? anomalies : anomalies.slice(0, COLLAPSED)

  return (
    <Card role="region" aria-labelledby="anomalies-heading" className="@container">
      <CardContent className="space-y-3">
        <div>
          <h2 id="anomalies-heading" className="flex items-center gap-2 text-base font-medium">
            {t('budget.anomalies.title')}
            <Badge variant="outline" className="tabular-nums">{anomalies.length}</Badge>
          </h2>
          <p className="text-sm text-muted-foreground">{t('budget.anomalies.hint')}</p>
        </div>
        <ul className="divide-y divide-border/60">
          {shown.map((anomaly) => {
            const { kind, fingerprint, transaction: tx } = anomaly
            const label = tx.merchantLabel || transactionDescription(tx, t)
            return (
              <li
                key={`${kind}-${fingerprint}`}
                className="flex flex-col gap-3 py-3 last:pb-0 @2xl:flex-row @2xl:items-center"
              >
                <div className="flex min-w-0 flex-1 items-center gap-3">
                  <MerchantAvatar label={label} logoUrl={logoUrlFor(tx.merchantBrandId)} size="sm" shape="rounded" />
                  <div className="min-w-0 flex-1">
                    <p className="flex items-center gap-2 text-sm font-medium">
                      <span className="truncate">{label}</span>
                      <Badge variant="secondary" className="shrink-0">
                        {t(`budget.anomalies.${kind === 'DUPLICATE' ? 'duplicate' : 'outlier'}`)}
                      </Badge>
                    </p>
                    <p className="text-sm text-muted-foreground">
                      {formatDate(tx.date)} · {tx.accountName}
                    </p>
                    <p className="text-sm text-muted-foreground">{reason(anomaly)}</p>
                  </div>
                  <span className="shrink-0 text-sm font-medium tabular-nums">
                    <CurrencyDisplay value={tx.amount} currency={tx.nativeCurrency} />
                  </span>
                </div>
                <div className="flex shrink-0 flex-wrap gap-2">
                  <Button
                    size="sm"
                    variant="outline"
                    disabled={dismiss.isPending}
                    onClick={() =>
                      dismiss.mutate({ kind, fingerprint }, {
                        onError: (err) => toast.error(extractErrorMessage(err, t('common.error'))),
                      })
                    }
                  >
                    {t('budget.anomalies.dismiss')}
                  </Button>
                  <Button size="sm" variant="ghost" onClick={() => setOpenId(tx.id)}>
                    {t('budget.anomalies.view')}
                  </Button>
                </div>
              </li>
            )
          })}
        </ul>
        {anomalies.length > COLLAPSED && (
          <Button size="sm" variant="ghost" onClick={() => setExpanded(!expanded)} aria-expanded={expanded}>
            {expanded
              ? t('budget.anomalies.showLess')
              : t('budget.anomalies.showAll', { count: anomalies.length })}
          </Button>
        )}
      </CardContent>
      <TransactionDetailSheet
        transaction={opened}
        open={opened != null}
        onClose={() => setOpenId(null)}
        logoUrlFor={logoUrlFor}
        categories={categories}
        onCategorize={(id, categoryId) => categorize.mutate({ id, data: { categoryId, createRule: false } })}
        onUpdatePersonalShare={(id, personalSharePercent) =>
          patchTransaction.mutateAsync({ id, personalSharePercent })}
        onSetExceptional={(id, isExceptional) => patchTransaction.mutateAsync({ id, isExceptional })}
      />
    </Card>
  )
}
