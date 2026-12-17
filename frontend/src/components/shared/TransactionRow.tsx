import { memo } from 'react'
import { useTranslation } from 'react-i18next'
import type { BudgetScope, Transaction } from '@/types/api'
import { CurrencyDisplay } from '@/components/shared/CurrencyDisplay'
import { MerchantAvatar } from '@/components/shared/MerchantAvatar'
import { Badge } from '@/components/ui/badge'
import { useMoney } from '@/hooks/use-money'
import { cn, formatPercent } from '@/lib/utils'
import {
  isCorumLifeOperation,
  resolveDisplayedSharePercent,
  transactionDescription,
  weighTransactionAmount,
} from '@/lib/transactions'

interface TransactionRowProps {
  transaction: Transaction
  logoUrlFor?: (brandId: number | null | undefined) => string | null
  onClick?: (tx: Transaction) => void
  /** Alternating background index — pass the row index from the parent list. */
  index?: number
  /** The provider of the account every row belongs to, when the list shows one account only. */
  accountProvider?: string | null
  /**
   * Active budget scope: `'me'` (or omitted) weights rows below 100% by `effectiveSharePercent`
   * (or `personalSharePercent`); `'joint'` and `'household'` always show the full 100% amount.
   */
  scope?: BudgetScope
}

/**
 * One ledger row. A CORUM Life operation shows its own label even when a merchant label exists;
 * a budget-neutral row carries a badge to say it stays out of the budget: "in contract" for a
 * CORUM Life operation, "not in budget" for any other.
 */
export const TransactionRow = memo(function TransactionRow({
  transaction: tx,
  logoUrlFor,
  onClick,
  index = 0,
  accountProvider,
  scope,
}: TransactionRowProps) {
  const { t } = useTranslation()
  const money = useMoney()
  const corum = isCorumLifeOperation(tx, accountProvider)
  const label = corum
    ? transactionDescription(tx, t, accountProvider)
    : tx.merchantLabel || transactionDescription(tx, t, accountProvider)
  const badge = corum ? 'inContract' : 'notInBudget'
  const effectiveShare = resolveDisplayedSharePercent(tx, scope)
  const isWeighted = effectiveShare != null
  const displayAmount = isWeighted
    ? weighTransactionAmount(tx.amount, effectiveShare)
    : tx.amount
  const shareLabel = isWeighted
    ? (() => {
        const rounded = Math.round(effectiveShare * 10) / 10
        return formatPercent(rounded, {
          fractionDigits: Number.isInteger(rounded) ? 0 : 1,
        })
      })()
    : null
  return (
    <div
      role={onClick ? 'button' : undefined}
      tabIndex={onClick ? 0 : undefined}
      onClick={() => onClick?.(tx)}
      onKeyDown={(e) => {
        if (onClick && (e.key === 'Enter' || e.key === ' ')) {
          e.preventDefault()
          onClick(tx)
        }
      }}
      className={cn(
        'flex items-center justify-between rounded-xl px-4 py-3 transition-colors',
        onClick ? 'cursor-pointer hover:bg-muted/60' : 'hover:bg-muted/60',
        index % 2 === 0 ? 'bg-muted/20' : 'bg-transparent',
      )}
    >
      <div className="min-w-0 flex-1 flex items-center gap-3">
        <MerchantAvatar
          label={label}
          logoUrl={logoUrlFor?.(tx.merchantBrandId)}
          size="sm"
          shape="rounded"
        />
        <div className="min-w-0">
          <div className="flex items-center gap-2">
            <p className="truncate text-sm font-medium">
              {label}
            </p>
            {tx.budgetNeutral && (
              <span
                title={t(`accounts.${badge}Hint`)}
                className="rounded-md bg-muted px-2 py-0.5 text-xs text-muted-foreground shrink-0"
              >
                {t(`accounts.${badge}`)}
              </span>
            )}
            {tx.isManual && (
              <span className="rounded-md bg-muted px-2 py-0.5 text-xs text-muted-foreground shrink-0">
                {t('accounts.manual')}
              </span>
            )}
            {tx.isExceptional && (
              <Badge variant="outline" className="shrink-0">
                {t('transactions.exceptional.badge')}
              </Badge>
            )}
            {shareLabel != null && (
              <Badge variant="secondary" className="shrink-0 tabular-nums">
                {shareLabel}
              </Badge>
            )}
          </div>
          {(tx.accountName || tx.category) && (
            <p className="text-xs text-muted-foreground py-0.5">
              {[tx.accountName, tx.category].filter(Boolean).join(', ')}
            </p>
          )}
        </div>
      </div>
      <div className="ml-4 shrink-0 text-right">
        <CurrencyDisplay
          value={displayAmount}
          currency={tx.nativeCurrency}
          showSign
          colorBySign="inflow"
          className="block text-base font-semibold tabular-nums text-foreground"
        />
        {isWeighted && (
          <span className="block text-xs text-muted-foreground tabular-nums">
            {t('budget.recurring.ofRawAmount', {
              amount: money.amount(Math.abs(tx.amount), tx.nativeCurrency),
            })}
          </span>
        )}
      </div>
    </div>
  )
})
