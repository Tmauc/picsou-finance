import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Skeleton } from '@/components/ui/skeleton'
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { CurrencyDisplay } from '@/components/shared/CurrencyDisplay'
import { ErrorState } from '@/components/shared/ErrorState'
import { useWealthAttribution } from '@/features/analysis/hooks'
import { cn, formatDate, formatDecimal } from '@/lib/utils'
import type { AttributionPeriod, WealthAttribution, WealthScope } from '@/types/api'
import { FireSimulator } from './FireSimulator'

const PERIODS: AttributionPeriod[] = ['1m', '3m', '6m', '1y', 'ytd', 'all']
const SCOPES: WealthScope[] = ['me', 'household']

interface BridgeStep {
  key: 'start' | 'savings' | 'principal' | 'markets' | 'end'
  value: number
  /** The net worth before and after the step; the same one for the two ends. */
  from: number
  to: number
}

function bridge(data: WealthAttribution): BridgeStep[] {
  const afterSavings = data.startNetWorth + data.financialSavings
  const afterPrincipal = afterSavings + data.mortgagePrincipalPaid
  const end = data.endNetWorth
  return [
    { key: 'start', value: data.startNetWorth, from: data.startNetWorth, to: data.startNetWorth },
    { key: 'savings', value: data.financialSavings, from: data.startNetWorth, to: afterSavings },
    { key: 'principal', value: data.mortgagePrincipalPaid, from: afterSavings, to: afterPrincipal },
    { key: 'markets', value: data.marketAndPropertyEffect, from: afterPrincipal, to: end },
    { key: 'end', value: end, from: end, to: end },
  ]
}

/**
 * The steps from one net worth to the other. The scale spans the levels reached and not zero, or a
 * month's savings would be invisible next to the wealth: the two ends are marks, never bars whose
 * length could be compared.
 */
function Bridge({ data }: { data: WealthAttribution }) {
  const { t } = useTranslation()
  const steps = bridge(data)
  const levels = steps.map((step) => step.to)
  const low = Math.min(...levels)
  const span = Math.max(...levels) - low || 1
  const at = (level: number) => ((level - low) / span) * 100

  return (
    <ol className="space-y-3">
      {steps.map((step) => {
        const total = step.key === 'start' || step.key === 'end'
        const left = at(Math.min(step.from, step.to))
        const width = at(Math.max(step.from, step.to)) - left
        return (
          <li
            key={step.key}
            className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-4 gap-y-1.5 sm:grid-cols-[11rem_minmax(0,1fr)_8rem]"
          >
            <span className={cn('text-sm', total ? 'font-medium text-foreground' : 'text-muted-foreground')}>
              {t(`analysis.attribution.steps.${step.key}`)}
            </span>
            <CurrencyDisplay
              value={step.value}
              showSign={!total}
              colorBySign={!total}
              className="text-right text-sm font-semibold sm:order-last"
            />
            <div aria-hidden="true" className="relative col-span-2 h-3 rounded-full bg-muted sm:col-span-1">
              {total ? (
                <span
                  className="absolute inset-y-0 w-1 -translate-x-1/2 rounded-full bg-foreground"
                  style={{ left: `${at(step.to)}%` }}
                />
              ) : (
                <span
                  className={cn(
                    'absolute inset-y-0 min-w-0.5 rounded-full',
                    step.value < 0 ? 'bg-destructive' : 'bg-chart-3',
                  )}
                  style={{ left: `${left}%`, width: `${width}%` }}
                />
              )}
            </div>
          </li>
        )
      })}
    </ol>
  )
}

function Kpi({ label, hint, children }: { label: string; hint?: string; children: React.ReactNode }) {
  return (
    <div className="rounded-xl bg-muted/40 px-4 py-3">
      <p className="text-xs text-muted-foreground">{label}</p>
      <p className="mt-1 text-lg font-semibold tabular-nums text-foreground">{children}</p>
      {hint && <p className="mt-0.5 text-xs text-muted-foreground">{hint}</p>}
    </div>
  )
}

/** Why the net worth moved, then when it could carry the household: both read the same scope. */
export function AttributionSection() {
  const { t } = useTranslation()
  const [period, setPeriod] = useState<AttributionPeriod>('1y')
  const [scope, setScope] = useState<WealthScope>('me')
  const { data, isError, isPlaceholderData, refetch } = useWealthAttribution(period, scope)

  if (isError) return <ErrorState title={t('analysis.error')} onRetry={() => void refetch()} />
  if (!data) return <Skeleton className="h-96 w-full rounded-xl" />

  return (
    <div className={cn('space-y-6 transition-opacity', isPlaceholderData && 'opacity-60')}>
      <Tabs value={scope} onValueChange={(value) => setScope(value as WealthScope)}>
        <TabsList aria-label={t('budget.scope.label')}>
          {SCOPES.map((value) => (
            <TabsTrigger key={value} value={value} title={t(`budget.scope.${value}Hint`)}>
              {t(`budget.scope.${value}`)}
            </TabsTrigger>
          ))}
        </TabsList>
      </Tabs>

      <Card>
        <CardHeader>
          <CardTitle>{t('analysis.attribution.title')}</CardTitle>
        </CardHeader>
        <CardContent className="space-y-6">
          <div className="grid gap-3 sm:grid-cols-3">
            <Kpi label={t('analysis.attribution.netWorth')}>
              <CurrencyDisplay value={data.endNetWorth} />
            </Kpi>
            <Kpi label={t('analysis.attribution.liquid')}>
              <CurrencyDisplay value={data.liquidNetWorth} />
            </Kpi>
            <Kpi
              label={t('analysis.attribution.emergency')}
              hint={
                data.emergencyFundMonths == null
                  ? t('analysis.attribution.emergencyUnknown')
                  : undefined
              }
            >
              {data.emergencyFundMonths == null
                ? '–'
                : t('analysis.attribution.months', { value: formatDecimal(data.emergencyFundMonths, 1) })}
            </Kpi>
          </div>

          <div className="flex flex-wrap items-center justify-between gap-3">
            <p className="text-sm text-muted-foreground">
              {t('analysis.attribution.range', { from: formatDate(data.from), to: formatDate(data.to) })}{' '}
              <CurrencyDisplay value={data.totalDelta} showSign colorBySign className="font-semibold" />
            </p>
            <Tabs value={period} onValueChange={(value) => setPeriod(value as AttributionPeriod)}>
              <TabsList aria-label={t('analysis.attribution.period')}>
                {PERIODS.map((value) => (
                  <TabsTrigger key={value} value={value} className="min-w-11 px-2">
                    {t(`analysis.attribution.periods.${value}`)}
                  </TabsTrigger>
                ))}
              </TabsList>
            </Tabs>
          </div>

          <Bridge data={data} />

          <div className="space-y-1 text-xs text-muted-foreground">
            <p>{t('analysis.attribution.note')}</p>
            {data.realEstateNetEquity > 0 && data.activeLoans.some((loan) => !loan.linkedToProperty) && (
              <p>{t('analysis.attribution.unlinkedLoan')}</p>
            )}
            {data.partialAccounts > 0 && (
              <p>{t('analysis.attribution.partial', { count: data.partialAccounts })}</p>
            )}
          </div>
        </CardContent>
      </Card>

      {/* Another scope is another household: the figures typed for one do not carry over. */}
      <FireSimulator key={data.scope} data={data} />
    </div>
  )
}
