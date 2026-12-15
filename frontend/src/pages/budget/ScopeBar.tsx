import { useTranslation } from 'react-i18next'
import { Switch } from '@/components/ui/switch'
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs'
import type { BudgetScope } from '@/features/budget/lens'
import { useBudgetPeriod } from './BudgetPeriodContext'

const SCOPES: BudgetScope[] = ['me', 'joint', 'household']

/** Whose money the budget figures read, and whether off-net-worth accounts count. */
export function ScopeBar() {
  const { t } = useTranslation()
  const { scope, setScope, includeOffNetWorth, setIncludeOffNetWorth } = useBudgetPeriod()

  return (
    <div className="flex flex-wrap items-center justify-between gap-3">
      <Tabs value={scope} onValueChange={value => setScope(value as BudgetScope)}>
        <TabsList aria-label={t('budget.scope.label')}>
          {SCOPES.map(value => (
            <TabsTrigger key={value} value={value} title={t(`budget.scope.${value}Hint`)} className="flex-none px-3">
              {t(`budget.scope.${value}`)}
            </TabsTrigger>
          ))}
        </TabsList>
      </Tabs>
      <label className="flex items-center gap-2 text-sm text-muted-foreground" title={t('budget.scope.offNetWorthHint')}>
        <Switch size="sm" checked={includeOffNetWorth} onCheckedChange={setIncludeOffNetWorth} />
        {t('budget.scope.offNetWorth')}
      </label>
    </div>
  )
}
