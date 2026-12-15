import { useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Area, AreaChart, CartesianGrid, ReferenceLine, XAxis, YAxis } from 'recharts'
import { AlertBanner } from '@/components/shared/AlertBanner'
import { CurrencyDisplay } from '@/components/shared/CurrencyDisplay'
import { ErrorState } from '@/components/shared/ErrorState'
import { NumericInput } from '@/components/shared/NumericInput'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { type ChartConfig, ChartContainer, ChartTooltip } from '@/components/ui/chart'
import { Label } from '@/components/ui/label'
import { Skeleton } from '@/components/ui/skeleton'
import { Switch } from '@/components/ui/switch'
import { useBudgetForecast } from '@/features/budget/hooks'
import { useStoredAmount } from '@/features/budget/stored-amount'
import { useMoney } from '@/hooks/use-money'
import { AXIS_PROPS, fittedTickFormatter, fittedYTicks, ticksWidth } from '@/lib/chart-axis'
import { capitalizeFirst, formatDate, localeFromLanguage, parseAmount, toDate } from '@/lib/utils'
import type { BudgetForecast, ForecastMonth } from '@/types/api'

const DEFAULT_THRESHOLD = '1000'

function monthName(month: string, locale: string, style: 'short' | 'long'): string {
  const name = toDate(month).toLocaleDateString(locale, {
    month: style,
    year: style === 'long' ? 'numeric' : undefined,
  })
  return capitalizeFirst(name, locale)
}

/** Takes the month alone, so the test can render it without a chart. */
export function ForecastTooltip({ active, payload, locale }: {
  active?: boolean
  payload?: ReadonlyArray<{ payload: ForecastMonth }>
  locale: string
}) {
  const { t } = useTranslation()
  if (!active || !payload?.length) return null
  const point = payload[0].payload
  const rows = [
    ['balance', point.projectedEndingBalance],
    ['income', point.projectedIncome],
    ['fixed', -point.projectedFixedExpenses],
    ['variable', -point.projectedVariableExpenses],
  ] as const
  return (
    <div className="space-y-1 rounded-xl bg-popover px-3 py-2.5 text-xs text-popover-foreground shadow-lg ring-1 ring-foreground/5 dark:ring-foreground/10">
      <p className="font-medium">{monthName(point.month, locale, 'long')}</p>
      {rows.map(([key, value]) => (
        <p key={key} className="flex justify-between gap-4">
          <span className="text-muted-foreground">{t(`budget.forecast.${key}`)}</span>
          <CurrencyDisplay value={value} className="font-medium" />
        </p>
      ))}
      {point.dueItems.length > 0 && (
        <div className="border-t border-border/60 pt-1">
          {point.dueItems.map((item) => (
            <p key={`${item.label}-${item.dueDate}`} className="flex justify-between gap-4">
              <span className="text-muted-foreground">{item.label} · {formatDate(item.dueDate)}</span>
              <CurrencyDisplay value={-item.amount} className="font-medium" />
            </p>
          ))}
        </div>
      )}
    </div>
  )
}

function ForecastChart({ months, threshold }: { months: ForecastMonth[]; threshold: number | null }) {
  const { t, i18n } = useTranslation()
  const money = useMoney()
  const locale = localeFromLanguage(i18n.resolvedLanguage ?? i18n.language)
  const config = useMemo(() => ({
    projectedEndingBalance: { label: t('budget.forecast.balance'), color: 'var(--chart-1)' },
  }) satisfies ChartConfig, [t])
  const ticks = useMemo(
    () => fittedYTicks([...months.map((m) => m.projectedEndingBalance), ...(threshold == null ? [] : [threshold])]),
    [months, threshold],
  )
  const tickFormatter = fittedTickFormatter(ticks, money)
  return (
    <ChartContainer config={config} className="h-[240px] w-full">
      <AreaChart data={months} margin={{ top: 10, right: 10, left: 0, bottom: 0 }}>
        <CartesianGrid strokeDasharray="3 3" vertical={false} />
        <XAxis dataKey="month" {...AXIS_PROPS} minTickGap={16} tickFormatter={(month: string) => monthName(month, locale, 'short')} />
        <YAxis
          {...AXIS_PROPS}
          ticks={ticks}
          domain={[ticks[0], ticks[ticks.length - 1]]}
          tickFormatter={tickFormatter}
          width={ticksWidth(ticks, tickFormatter)}
        />
        <ChartTooltip content={<ForecastTooltip locale={locale} />} />
        <Area
          dataKey="projectedEndingBalance"
          type="monotone"
          baseValue={ticks[0]}
          fill="var(--color-projectedEndingBalance)"
          fillOpacity={0.12}
          stroke="var(--color-projectedEndingBalance)"
          strokeWidth={2}
          dot={false}
          activeDot={{ r: 4 }}
        />
        {threshold != null && (
          <ReferenceLine y={threshold} stroke="var(--destructive)" strokeDasharray="4 4" />
        )}
      </AreaChart>
    </ChartContainer>
  )
}

function ThresholdAlert({ months, threshold }: { months: ForecastMonth[]; threshold: number }) {
  const { t, i18n } = useTranslation()
  const money = useMoney()
  const low = months.find((m) => m.projectedEndingBalance < threshold)
  if (!low) return null
  const cause = low.dueItems[0]?.label
  return (
    <AlertBanner variant="bordered" role="status">
      {t(cause ? 'budget.forecast.belowBecause' : 'budget.forecast.below', {
        month: monthName(low.month, localeFromLanguage(i18n.resolvedLanguage ?? i18n.language), 'long'),
        amount: money.amount(low.projectedEndingBalance),
        threshold: money.amount(threshold),
        cause,
      })}
    </AlertBanner>
  )
}

function ForecastBody({ data, threshold }: { data: BudgetForecast; threshold: number | null }) {
  const { t } = useTranslation()
  const money = useMoney()
  return (
    <>
      {threshold != null && <ThresholdAlert months={data.months} threshold={threshold} />}
      <ForecastChart months={data.months} threshold={threshold} />
      <p className="text-sm text-muted-foreground">
        {t('budget.forecast.basis', {
          balance: money.amount(data.startingBalance),
          variable: money.amount(data.averageVariableExpenses),
        })}
      </p>
    </>
  )
}

/** The projected balance of the current accounts in scope, against the member's own floor. */
export function CashflowForecastCard() {
  const { t } = useTranslation()
  const { hidden } = useMoney()
  const [includeVariable, setIncludeVariable] = useState(true)
  const [thresholdText, setThresholdText] = useStoredAmount('forecast_threshold', DEFAULT_THRESHOLD)
  const { data, isLoading, isError, refetch } = useBudgetForecast(includeVariable)
  const typed = parseAmount(thresholdText)
  const threshold = thresholdText.trim() !== '' && Number.isFinite(typed) ? typed : null

  return (
    <Card>
      <CardHeader>
        <CardTitle className="text-base">{t('budget.forecast.title')}</CardTitle>
      </CardHeader>
      <CardContent className="space-y-4">
        <div className="flex flex-wrap items-end justify-between gap-x-6 gap-y-3">
          <div className="space-y-2">
            <Label htmlFor="forecast-threshold">{t('budget.forecast.threshold')}</Label>
            {/* An input cannot be masked: privacy mode empties and locks it. */}
            <NumericInput
              id="forecast-threshold"
              className="w-36"
              value={hidden ? '' : thresholdText}
              disabled={hidden}
              placeholder={hidden ? '•••' : undefined}
              onChange={(e) => setThresholdText(e.target.value)}
            />
          </div>
          <label className="flex items-center gap-2 text-sm">
            <Switch size="sm" checked={includeVariable} onCheckedChange={setIncludeVariable} />
            {t('budget.forecast.includeVariable')}
          </label>
        </div>
        {isError ? (
          <ErrorState message={t('budget.forecast.error')} onRetry={() => void refetch()} />
        ) : isLoading || !data ? (
          <Skeleton className="h-60 w-full rounded-xl" />
        ) : (
          <ForecastBody data={data} threshold={threshold} />
        )}
      </CardContent>
    </Card>
  )
}
