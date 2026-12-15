import { useTranslation } from 'react-i18next'
import { Switch } from '@/components/ui/switch'
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { useCashflow } from '@/features/budget/hooks'
import type { BudgetScope } from '@/features/budget/lens'
import { COMPACT_TAB } from './budget-meta'
import { CustomRangeInputs, PeriodToggle } from './budget-utils'
import { PeriodNavigator } from './PeriodNavigator'
import { useBudgetPeriod } from './BudgetPeriodContext'

const SCOPES: BudgetScope[] = ['me', 'joint', 'household']

/** The overview's own query, so the bounds of the period cost it nothing more. */
function PeriodControls() {
  const {
    period, setPeriod, anchor, setAnchor,
    customFrom, setCustomFrom, customTo, setCustomTo, customRange,
  } = useBudgetPeriod()
  const { data } = useCashflow(period, anchor, customRange)

  return (
    <div className="flex flex-wrap items-center justify-between gap-1 lg:ml-auto xl:gap-2 lg:justify-end">
      <PeriodNavigator period={period} from={data?.from} to={data?.to} onAnchorChange={setAnchor} />
      {period === 'CUSTOM' && (
        <CustomRangeInputs
          from={customFrom}
          to={customTo}
          onFromChange={setCustomFrom}
          onToChange={setCustomTo}
        />
      )}
      <PeriodToggle value={period} onChange={(next) => { setPeriod(next); setAnchor(undefined) }} />
    </div>
  )
}

/**
 * The one toolbar of the budget figures: whose money they read, whether off-net-worth accounts
 * count and, where the page follows it, the period. One row on a desktop, two below.
 */
export function BudgetToolbar({ periodic }: { periodic: boolean }) {
  const { t } = useTranslation()
  const { scope, setScope, includeOffNetWorth, setIncludeOffNetWorth } = useBudgetPeriod()

  return (
    <div className="flex flex-col gap-2 lg:flex-row lg:flex-wrap lg:items-center">
      <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-2 lg:justify-start">
        <Tabs value={scope} onValueChange={(value) => setScope(value as BudgetScope)}>
          <TabsList aria-label={t('budget.scope.label')}>
            {SCOPES.map((value) => (
              <TabsTrigger
                key={value}
                value={value}
                title={t(`budget.scope.${value}Hint`)}
                className={COMPACT_TAB}
              >
                {t(`budget.scope.${value}`)}
              </TabsTrigger>
            ))}
          </TabsList>
        </Tabs>
        <label
          className="flex items-center gap-1.5 text-xs text-muted-foreground"
          title={t('budget.scope.offNetWorthHint')}
        >
          <Switch size="sm" checked={includeOffNetWorth} onCheckedChange={setIncludeOffNetWorth} />
          {t('budget.scope.offNetWorth')}
        </label>
      </div>
      {periodic && <PeriodControls />}
    </div>
  )
}
