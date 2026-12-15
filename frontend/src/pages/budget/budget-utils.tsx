import { useId } from 'react'
import { useTranslation } from 'react-i18next'
import { DateInput } from '@/components/shared/DateInput'
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs'
import type { CashflowPeriod } from '@/types/api'
import { FALLBACK_COLOR } from './budget-meta'

/**
 * Shared presentational helpers for the Budget module. Static lookup tables live in
 * the component-free `budget-meta.ts` so this file exports only components (Fast Refresh).
 */

/** A small round colour swatch — used next to category names everywhere. */
export function ColorDot({ color, className }: { color?: string | null; className?: string }) {
  return (
    <span
      className={className ?? 'inline-block size-2.5 shrink-0 rounded-full'}
      style={{ backgroundColor: color || FALLBACK_COLOR }}
    />
  )
}

/** Cycle / YTD / All / Custom segmented toggle shared by budget views. */
export function PeriodToggle({
  value,
  onChange,
}: {
  value: CashflowPeriod
  onChange: (period: CashflowPeriod) => void
}) {
  const { t } = useTranslation()
  return (
    <Tabs value={value} onValueChange={(v) => onChange(v as CashflowPeriod)}>
      <TabsList className="max-w-full">
        <TabsTrigger value="CYCLE" className="min-w-0 flex-none whitespace-nowrap px-3">
          {t('budget.period.cycle')}
        </TabsTrigger>
        <TabsTrigger value="YTD" className="min-w-0 flex-none whitespace-nowrap px-3">
          {t('budget.period.ytd')}
        </TabsTrigger>
        <TabsTrigger
          value="ALL"
          title={t('budget.period.allTooltip')}
          className="min-w-0 flex-none whitespace-nowrap px-3"
        >
          {t('budget.period.all')}
        </TabsTrigger>
        <TabsTrigger
          value="CUSTOM"
          title={t('budget.period.customTooltip')}
          className="min-w-0 flex-none whitespace-nowrap px-3"
        >
          {t('budget.period.custom')}
        </TabsTrigger>
      </TabsList>
    </Tabs>
  )
}

/** Inline custom date range picker shown when `period === 'CUSTOM'`. */
export function CustomRangeInputs({
  from,
  to,
  onFromChange,
  onToChange,
}: {
  from: string
  to: string
  onFromChange: (value: string) => void
  onToChange: (value: string) => void
}) {
  const { t } = useTranslation()
  const baseId = useId()
  const fromId = `${baseId}-from`
  const toId = `${baseId}-to`
  return (
    <div className="flex flex-wrap items-center gap-2">
      <div className="flex items-center gap-1.5">
        <label htmlFor={fromId} className="text-xs text-muted-foreground shrink-0">
          {t('transactions.filterFrom')}
        </label>
        <DateInput id={fromId} value={from} onChange={onFromChange} className="w-36" />
      </div>
      <div className="flex items-center gap-1.5">
        <label htmlFor={toId} className="text-xs text-muted-foreground shrink-0">
          {t('transactions.filterTo')}
        </label>
        <DateInput id={toId} value={to} onChange={onToChange} className="w-36" />
      </div>
    </div>
  )
}
