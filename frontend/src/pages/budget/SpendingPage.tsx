import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Link } from 'react-router'
import { CaretDown, CaretRight } from '@phosphor-icons/react'
import { Button } from '@/components/ui/button'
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
import {
  buildSpendingDisplay,
  loadCollapsedCategories,
  saveCollapsedCategories,
  type ParentGroup,
} from './spending-breakdown'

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

/** Render the parent as a (drillable) header row with a collapse toggle, then its children indented. */
function ParentGroupRows({
  group,
  total,
  collapsed,
  onToggle,
}: {
  group: ParentGroup
  total: number
  collapsed: boolean
  onToggle: (parentId: number) => void
}) {
  const { t } = useTranslation()
  const parentName = group.parentName ?? t('budget.flow.node.uncategorized')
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
      <div className="flex items-center gap-1">
        <Button
          type="button"
          variant="ghost"
          size="icon-xs"
          aria-expanded={!collapsed}
          aria-label={
            collapsed
              ? t('budget.flow.expandCategory', { name: parentName })
              : t('budget.flow.collapseCategory', { name: parentName })
          }
          onClick={() => onToggle(group.parentId)}
          className="size-7 shrink-0 text-muted-foreground hover:text-foreground aria-expanded:bg-transparent aria-expanded:text-muted-foreground aria-expanded:hover:bg-muted aria-expanded:hover:text-foreground"
        >
          {collapsed ? (
            <CaretRight className="size-3.5" aria-hidden="true" />
          ) : (
            <CaretDown className="size-3.5" aria-hidden="true" />
          )}
        </Button>
        <div className="min-w-0 flex-1">
          <BreakdownRow row={header} total={total} />
        </div>
      </div>
      {!collapsed && (
        <div className="ml-8 border-l border-border/60 pl-1 sm:ml-10">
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
      )}
    </div>
  )
}

export function SpendingPage() {
  const { t } = useTranslation()
  const { period, anchor, customRange } = useBudgetPeriod()
  const [includeTransfers, setIncludeTransfers] = useState(true)
  const [collapsedIds, setCollapsedIds] = useState<Set<number>>(() => loadCollapsedCategories())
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

  const displayItems = breakdown.data ? buildSpendingDisplay(breakdown.data.categories) : []
  const groupParentIds = displayItems
    .filter((item) => item.kind === 'group')
    .map((item) => item.group.parentId)
  const hasGroups = groupParentIds.length > 0
  const allCollapsed = hasGroups && groupParentIds.every((id) => collapsedIds.has(id))

  function toggleCategory(parentId: number) {
    setCollapsedIds((prev) => {
      const next = new Set(prev)
      if (next.has(parentId)) next.delete(parentId)
      else next.add(parentId)
      saveCollapsedCategories(next)
      return next
    })
  }

  function toggleAllGroups() {
    setCollapsedIds((prev) => {
      const next = new Set(prev)
      if (allCollapsed) {
        for (const id of groupParentIds) next.delete(id)
      } else {
        for (const id of groupParentIds) next.add(id)
      }
      saveCollapsedCategories(next)
      return next
    })
  }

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
            <div className="flex flex-wrap items-center justify-between gap-2">
              <CardTitle className="text-base">{t('budget.flow.breakdown')}</CardTitle>
              {hasGroups && (
                <Button
                  type="button"
                  variant="ghost"
                  size="xs"
                  onClick={toggleAllGroups}
                  className="text-muted-foreground hover:text-foreground"
                >
                  {allCollapsed ? t('budget.flow.expandAll') : t('budget.flow.collapseAll')}
                </Button>
              )}
            </div>
          </CardHeader>
          <CardContent className="space-y-0.5">
            {displayItems.map((item) =>
              item.kind === 'leaf' ? (
                hasGroups ? (
                  <div key={item.row.categoryId ?? 'uncategorized'} className="flex items-center gap-1">
                    <span aria-hidden="true" className="size-7 shrink-0" />
                    <div className="min-w-0 flex-1">
                      <BreakdownRow row={item.row} total={breakdown.data.totalExpense} />
                    </div>
                  </div>
                ) : (
                  <BreakdownRow
                    key={item.row.categoryId ?? 'uncategorized'}
                    row={item.row}
                    total={breakdown.data.totalExpense}
                  />
                )
              ) : (
                <ParentGroupRows
                  key={`group-${item.group.parentId}`}
                  group={item.group}
                  total={breakdown.data.totalExpense}
                  collapsed={collapsedIds.has(item.group.parentId)}
                  onToggle={toggleCategory}
                />
              ),
            )}
          </CardContent>
        </Card>
      )}
    </div>
  )
}
