import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Link } from 'react-router'
import { CaretRight } from '@phosphor-icons/react'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Skeleton } from '@/components/ui/skeleton'
import { Switch } from '@/components/ui/switch'
import { CashflowSankey } from '@/components/shared/CashflowSankey'
import { CurrencyDisplay } from '@/components/shared/CurrencyDisplay'
import { ErrorState } from '@/components/shared/ErrorState'
import { flowWithoutTransfers, hasTransferMovements } from '@/components/shared/flow-utils'
import { useCashflowFlow, useSpendingByCategory } from '@/features/budget/hooks'
import type { CategorySpend } from '@/types/api'
import { FALLBACK_COLOR } from './budget-meta'
import { useBudgetPeriod } from './BudgetPeriodContext'
import { buildSpendingDisplay, type ParentGroup } from './spending-breakdown'

/**
 * `/budget/spending` — where the money goes. A flow diagram (Sankey where the card is
 * wide enough, proportion bars otherwise) sits above a ranked, tappable breakdown. Each real
 * category drills into `/budget/spending/:categoryId`; the uncategorized bucket has no drill
 * target.
 */

/** A compact income · expense · net line — the diagram already shows the shape visually. */
function FlowSummary({ income, expense, net }: { income: number; expense: number; net: number }) {
  const { t } = useTranslation()
  return (
    <div className="flex flex-wrap items-baseline gap-x-4 gap-y-1 text-sm">
      <span className="text-muted-foreground">
        {t('common.labelColon', { label: t('budget.cashflow.income') })}{' '}
        <CurrencyDisplay value={income} colorBySign="inflow" className="font-medium text-foreground" />
      </span>
      <span className="text-muted-foreground">
        {t('common.labelColon', { label: t('budget.cashflow.expense') })}{' '}
        <CurrencyDisplay value={expense} className="font-medium text-foreground" />
      </span>
      <span className="text-muted-foreground">
        {t('common.labelColon', { label: t('budget.cashflow.net') })}{' '}
        <CurrencyDisplay
          value={net}
          showSign
          colorBySign
          className="font-medium text-foreground"
        />
      </span>
    </div>
  )
}

function BreakdownRow({
  row,
  total,
  labelOverride,
  toOverride,
}: {
  row: CategorySpend
  total: number
  labelOverride?: string
  toOverride?: string
}) {
  const { t } = useTranslation()
  const color = row.color || FALLBACK_COLOR
  const name = labelOverride ?? row.name ?? t('budget.flow.node.uncategorized')
  const share = total > 0 ? row.amount / total : 0

  const content = (
    <div className="min-w-0 flex-1">
      <div className="flex items-start justify-between gap-3">
        <span className="flex min-w-0 items-start gap-2">
          {/* 5px centres the 10px dot on the name's first 20px line, also when the name wraps. */}
          <span
            className="mt-[5px] inline-block size-2.5 shrink-0 rounded-full"
            style={{ backgroundColor: color }}
          />
          {/* The transaction count drops under the name when both do not fit (phones), so the
              name is never the part that gets cut. */}
          <span className="flex min-w-0 flex-wrap items-baseline gap-x-2">
            <span className="line-clamp-2 min-w-0 break-words text-sm font-medium">{name}</span>
            <span className="text-xs text-muted-foreground">
              {t('budget.flow.transactionsCount', { count: row.count })}
            </span>
          </span>
        </span>
        <CurrencyDisplay value={row.amount} className="shrink-0 text-sm font-semibold tabular-nums" />
      </div>
      <div className="mt-1.5 h-2 w-full overflow-hidden rounded-full bg-muted">
        <div
          className="h-full rounded-full"
          style={{ width: `${Math.max(share * 100, 2)}%`, backgroundColor: color }}
        />
      </div>
    </div>
  )

  // The uncategorized bucket has no id, so it isn't drillable — render it static, keeping the
  // chevron's slot so its amount and bar line up with the rows above.
  if (row.categoryId == null) {
    return (
      <div className="flex items-center gap-3 rounded-xl px-3 py-2.5">
        {content}
        <span aria-hidden="true" className="size-4 shrink-0" />
      </div>
    )
  }

  return (
    <Link
      to={toOverride ?? `/budget/spending/${row.categoryId}`}
      className="flex items-center gap-3 rounded-xl px-3 py-2.5 transition-colors hover:bg-muted/60"
    >
      {content}
      <CaretRight className="size-4 shrink-0 text-muted-foreground" />
    </Link>
  )
}

/** Render the parent as a (drillable) header row, then its children (and direct spend) indented. */
function ParentGroupRows({ group, total }: { group: ParentGroup; total: number }) {
  const { t } = useTranslation()
  const header: CategorySpend = {
    categoryId: group.parentId,
    slug: null,
    name: group.parentName,
    color: group.parentColor,
    icon: null,
    amount: group.amount,
    count: group.count,
    share: total > 0 ? group.amount / total : 0,
    parentId: null,
    parentName: null,
    parentColor: null,
  }
  return (
    <div>
      <BreakdownRow row={header} total={total} />
      <div className="ml-4 border-l border-border/60 pl-1 sm:ml-6">
        {group.rows.map(({ row, direct }) => (
          <BreakdownRow
            key={direct ? `direct-${row.categoryId}` : row.categoryId}
            row={row}
            total={total}
            labelOverride={direct ? t('budget.flow.directCategory') : undefined}
            toOverride={direct && row.categoryId != null ? `/budget/spending/${row.categoryId}?direct=true` : undefined}
          />
        ))}
      </div>
    </div>
  )
}

export function SpendingPage() {
  const { t } = useTranslation()
  const { period, anchor, customRange } = useBudgetPeriod()
  const [includeTransfers, setIncludeTransfers] = useState(true)
  const flow = useCashflowFlow(period, anchor, customRange)
  const breakdown = useSpendingByCategory(period, anchor, customRange)

  const showTransferToggle = flow.data ? hasTransferMovements(flow.data) : false
  const displayedFlow = flow.data
    ? includeTransfers
      ? flow.data
      : flowWithoutTransfers(flow.data)
    : undefined
  const hasFlow = (displayedFlow?.nodes.length ?? 0) > 0
  const isError = flow.isError || breakdown.isError
  const isLoading = flow.isLoading || breakdown.isLoading

  return (
    <div className="space-y-4">
      {isError && (
        <ErrorState
          message={t('budget.flow.error')}
          onRetry={() => {
            flow.refetch()
            breakdown.refetch()
          }}
        />
      )}

      {isLoading && !isError && (
        <>
          <Skeleton className="h-[360px] w-full rounded-xl" />
          <Skeleton className="h-48 w-full rounded-xl" />
        </>
      )}

      {!isLoading && !isError && flow.data && (
        <Card>
          <CardHeader className="gap-1.5">
            <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
              <CardTitle className="text-base">{t('budget.flow.diagram')}</CardTitle>
              {showTransferToggle && (
                <div className="flex items-center gap-2">
                  <label
                    htmlFor="flow-include-transfers"
                    className="cursor-pointer select-none text-sm text-muted-foreground"
                  >
                    {t('budget.flow.includeTransfers')}
                  </label>
                  <Switch
                    id="flow-include-transfers"
                    size="sm"
                    checked={includeTransfers}
                    onCheckedChange={setIncludeTransfers}
                  />
                </div>
              )}
            </div>
            <FlowSummary income={flow.data.income} expense={flow.data.expense} net={flow.data.net} />
          </CardHeader>
          <CardContent>
            {!hasFlow || !displayedFlow ? (
              <p className="py-8 text-center text-sm text-muted-foreground">{t('budget.flow.empty')}</p>
            ) : (
              <CashflowSankey flow={displayedFlow} />
            )}
          </CardContent>
        </Card>
      )}

      {!isLoading && !isError && breakdown.data && breakdown.data.categories.length > 0 && (
        <Card>
          <CardHeader>
            <CardTitle className="text-base">{t('budget.flow.breakdown')}</CardTitle>
          </CardHeader>
          <CardContent className="space-y-0.5">
            {buildSpendingDisplay(breakdown.data.categories).map((item) =>
              item.kind === 'leaf' ? (
                <BreakdownRow
                  key={item.row.categoryId ?? 'uncategorized'}
                  row={item.row}
                  total={breakdown.data.totalExpense}
                />
              ) : (
                <ParentGroupRows
                  key={`group-${item.group.parentId}`}
                  group={item.group}
                  total={breakdown.data.totalExpense}
                />
              ),
            )}
          </CardContent>
        </Card>
      )}
    </div>
  )
}
