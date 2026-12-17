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
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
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
import type { BudgetAnomaly, Transaction } from '@/types/api'

/** Beyond this many, the inbox below would leave the screen. */
const COLLAPSED = 5

function duplicateTwin(anomaly: BudgetAnomaly): Transaction | null {
  return anomaly.duplicateTransaction ?? anomaly.duplicateOf ?? null
}

function anomalyKey(anomaly: Pick<BudgetAnomaly, 'kind' | 'fingerprint'>): string {
  return `${anomaly.kind}-${anomaly.fingerprint}`
}

function useReason() {
  const { t } = useTranslation()
  const money = useMoney()
  return (anomaly: BudgetAnomaly) => {
    const { kind, categoryMedian, transaction } = anomaly
    if (kind === 'DUPLICATE') {
      const twin = duplicateTwin(anomaly)
      if (twin) {
        const twinLabel = twin.merchantLabel || transactionDescription(twin, t)
        return t('budget.anomalies.duplicateReasonWithTwin', {
          label: twinLabel,
          amount: money.amount(twin.amount, twin.nativeCurrency),
          date: formatDate(twin.date),
        })
      }
      return t('budget.anomalies.duplicateReason', {
        date: formatDate(transaction.date),
      })
    }
    return t('budget.anomalies.outlierReason', {
      category: transaction.categoryName,
      amount: money.amount(categoryMedian ?? 0),
    })
  }
}

function PairTransactionColumn({
  tx,
  roleLabel,
  logoUrl,
  onOpen,
}: {
  tx: Transaction
  roleLabel: string
  logoUrl: string | null
  onOpen: (id: number) => void
}) {
  const { t } = useTranslation()
  const label = tx.merchantLabel || transactionDescription(tx, t)
  const categoryLabel = tx.categoryName || tx.category || t('budget.flow.node.uncategorized')

  return (
    <div className="flex flex-col justify-between gap-3 rounded-lg border border-border/70 bg-muted/20 p-3.5">
      <div className="space-y-3">
        <div className="flex items-center justify-between gap-2">
          <Badge variant="outline">{roleLabel}</Badge>
          <span className="text-xs text-muted-foreground tabular-nums">{formatDate(tx.date)}</span>
        </div>

        <div className="flex items-start gap-2.5">
          <MerchantAvatar label={label} logoUrl={logoUrl} size="sm" shape="rounded" />
          <div className="min-w-0 flex-1">
            <p className="break-words text-sm font-medium text-foreground">{label}</p>
            <CurrencyDisplay
              value={tx.amount}
              currency={tx.nativeCurrency}
              showSign
              className="mt-0.5 block text-base font-semibold tabular-nums text-foreground"
            />
          </div>
        </div>

        <dl className="space-y-1.5 text-xs">
          {tx.description && (
            <div>
              <dt className="text-muted-foreground">{t('budget.anomalies.rawDescription')}</dt>
              <dd className="break-words font-medium text-foreground">{tx.description}</dd>
            </div>
          )}
          {tx.accountName && (
            <div className="flex items-baseline justify-between gap-2">
              <dt className="text-muted-foreground">{t('transactions.account')}</dt>
              <dd className="truncate font-medium text-foreground">{tx.accountName}</dd>
            </div>
          )}
          <div className="flex items-baseline justify-between gap-2">
            <dt className="text-muted-foreground">{t('common.category')}</dt>
            <dd className="truncate font-medium text-foreground">{categoryLabel}</dd>
          </div>
        </dl>
      </div>

      <Button
        type="button"
        size="sm"
        variant="outline"
        className="w-full"
        onClick={() => onOpen(tx.id)}
      >
        {t('budget.anomalies.openTransaction')}
      </Button>
    </div>
  )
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
  const [compareKey, setCompareKey] = useState<string | null>(null)
  const [openId, setOpenId] = useState<number | null>(null)

  if (anomalies.length === 0) return null
  // Read from the live list, checking both sides of duplicate pairs so edits stay in sync.
  let opened: Transaction | null = null
  if (openId != null) {
    for (const anomaly of anomalies) {
      if (anomaly.transaction.id === openId) {
        opened = anomaly.transaction
        break
      }
      const twin = duplicateTwin(anomaly)
      if (twin?.id === openId) {
        opened = twin
        break
      }
    }
  }
  const compared = compareKey != null
    ? anomalies.find((a) => anomalyKey(a) === compareKey) ?? null
    : null
  const comparedTwin = compared ? duplicateTwin(compared) : null
  const shown = expanded ? anomalies : anomalies.slice(0, COLLAPSED)

  function handleView(anomaly: BudgetAnomaly) {
    if (anomaly.kind === 'DUPLICATE' && duplicateTwin(anomaly)) {
      setCompareKey(anomalyKey(anomaly))
      return
    }
    setOpenId(anomaly.transaction.id)
  }

  function handleDismiss(anomaly: BudgetAnomaly, closeCompare = false) {
    dismiss.mutate(
      { kind: anomaly.kind, fingerprint: anomaly.fingerprint },
      {
        onSuccess: () => {
          if (closeCompare) setCompareKey(null)
        },
        onError: (err) => toast.error(extractErrorMessage(err, t('common.error'))),
      },
    )
  }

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
            const { kind, transaction: tx } = anomaly
            const label = tx.merchantLabel || transactionDescription(tx, t)
            return (
              <li
                key={anomalyKey(anomaly)}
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
                    onClick={() => handleDismiss(anomaly)}
                  >
                    {t('budget.anomalies.dismiss')}
                  </Button>
                  <Button size="sm" variant="ghost" onClick={() => handleView(anomaly)}>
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

      <Dialog
        open={compared != null && comparedTwin != null && opened == null}
        onOpenChange={(isOpen) => {
          if (!isOpen) setCompareKey(null)
        }}
      >
        <DialogContent size="lg">
          <DialogHeader>
            <DialogTitle>{t('budget.anomalies.compareTitle')}</DialogTitle>
            <DialogDescription>{t('budget.anomalies.compareHint')}</DialogDescription>
          </DialogHeader>
          {compared && comparedTwin && (
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <PairTransactionColumn
                tx={comparedTwin}
                roleLabel={t('budget.anomalies.earlierTx')}
                logoUrl={logoUrlFor(comparedTwin.merchantBrandId)}
                onOpen={(id) => setOpenId(id)}
              />
              <PairTransactionColumn
                tx={compared.transaction}
                roleLabel={t('budget.anomalies.recentTx')}
                logoUrl={logoUrlFor(compared.transaction.merchantBrandId)}
                onOpen={(id) => setOpenId(id)}
              />
            </div>
          )}
          {compared && (
            <DialogFooter>
              <Button
                type="button"
                variant="outline"
                disabled={dismiss.isPending}
                onClick={() => handleDismiss(compared, true)}
              >
                {t('budget.anomalies.dismiss')}
              </Button>
              <Button type="button" variant="ghost" onClick={() => setCompareKey(null)}>
                {t('common.close')}
              </Button>
            </DialogFooter>
          )}
        </DialogContent>
      </Dialog>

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
