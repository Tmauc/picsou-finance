import { useId, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Label } from '@/components/ui/label'
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { CurrencyDisplay } from '@/components/shared/CurrencyDisplay'
import { InfoTip } from '@/components/shared/InfoTip'
import { NumericInput } from '@/components/shared/NumericInput'
import { useMoney } from '@/hooks/use-money'
import { formatPercent, localeFromLanguage, parseAmount } from '@/lib/utils'
import type { WealthAttribution } from '@/types/api'
import { simulateFire, startingCapital } from './fire'

function RateSlider({ label, value, min, max, step, onChange }: {
  label: string
  value: number
  min: number
  max: number
  step: number
  onChange: (value: number) => void
}) {
  const id = useId()
  const text = formatPercent(value)
  return (
    <div className="space-y-2">
      <div className="flex items-baseline justify-between gap-3">
        <Label htmlFor={id}>{label}</Label>
        <span className="text-sm font-semibold tabular-nums text-foreground">{text}</span>
      </div>
      <input
        id={id}
        type="range"
        min={min}
        max={max}
        step={step}
        value={value}
        aria-valuetext={text}
        onChange={(e) => onChange(Number(e.target.value))}
        className="range-input w-full"
        style={{ '--range-fill': `${((value - min) / (max - min)) * 100}%` } as React.CSSProperties}
      />
    </div>
  )
}

function AmountField({ label, placeholder, value, invalid, onChange }: {
  label: string
  placeholder: string
  value: string
  invalid: boolean
  onChange: (value: string) => void
}) {
  const id = useId()
  return (
    <div className="space-y-2">
      <Label htmlFor={id}>{label}</Label>
      <NumericInput
        id={id}
        value={value}
        placeholder={placeholder}
        aria-invalid={invalid || undefined}
        onChange={(e) => onChange(e.target.value)}
      />
    </div>
  )
}

/** What a field states: the real figure while it is empty, undefined when it is no number. */
function stated<T>(raw: string, fallback: T): number | T | undefined {
  if (raw.trim() === '') return fallback
  const value = parseAmount(raw)
  return Number.isFinite(value) ? value : undefined
}

/** When the wealth could carry the spending, from the real figures until one is typed over. */
export function FireSimulator({ data }: { data: WealthAttribution }) {
  const { t, i18n } = useTranslation()
  const money = useMoney()
  const [netOfTax, setNetOfTax] = useState(false)
  const [withdrawalRate, setWithdrawalRate] = useState(4)
  const [realReturn, setRealReturn] = useState(5)
  const [expensesRaw, setExpensesRaw] = useState('')
  const [savingsRaw, setSavingsRaw] = useState('')
  const [targetRaw, setTargetRaw] = useState('')
  // Lazy: the React Compiler forbids reading the clock while rendering.
  const [now] = useState(() => new Date())

  const annualExpenses = stated(expensesRaw, data.trailingAnnualExpenses)
  const monthlySavings = stated(savingsRaw, data.trailingMonthlySavings)
  const customTarget = stated(targetRaw, null)
  const capital = startingCapital(data, netOfTax)
  const rateOf = (kind: 'CTO' | 'PEA' | 'ASSURANCE_VIE') =>
    formatPercent(data.taxBuckets.find((bucket) => bucket.kind === kind)?.taxRatePercent ?? 0)
  const rates = { pfu: rateOf('CTO'), social: rateOf('PEA'), life: rateOf('ASSURANCE_VIE') }
  // An invalid field shows no result rather than a figure computed from half the input.
  const result =
    annualExpenses === undefined || monthlySavings === undefined || customTarget === undefined
      ? null
      : simulateFire({
          capital,
          monthlySavings,
          annualExpenses,
          loans: data.activeLoans,
          withdrawalRatePercent: withdrawalRate,
          realReturnPercent: realReturn,
          customTarget,
        })
  // Nothing spent on record and nothing stated: a target of zero would read as already free.
  const unknown = result != null && customTarget === null && (annualExpenses ?? 0) <= 0

  const locale = localeFromLanguage(i18n.resolvedLanguage ?? i18n.language)
  const monthLabel = (months: number) =>
    new Intl.DateTimeFormat(locale, { month: 'long', year: 'numeric' }).format(
      new Date(now.getFullYear(), now.getMonth() + months, 1),
    )

  return (
    <Card>
      <CardHeader>
        <CardTitle>{t('analysis.fire.title')}</CardTitle>
      </CardHeader>
      <CardContent className="space-y-6">
        <p className="text-sm text-muted-foreground">
          {t('analysis.fire.basis', { count: data.trailingMonths })}
        </p>

        <div className="grid gap-x-6 gap-y-5 sm:grid-cols-2 lg:grid-cols-3">
          <AmountField
            label={t('analysis.fire.expenses')}
            placeholder={money.amount(data.trailingAnnualExpenses)}
            value={expensesRaw}
            invalid={annualExpenses === undefined}
            onChange={setExpensesRaw}
          />
          <AmountField
            label={t('analysis.fire.savings')}
            placeholder={money.amount(data.trailingMonthlySavings)}
            value={savingsRaw}
            invalid={monthlySavings === undefined}
            onChange={setSavingsRaw}
          />
          <AmountField
            label={t('analysis.fire.target')}
            placeholder={t('analysis.fire.targetAuto')}
            value={targetRaw}
            invalid={customTarget === undefined}
            onChange={setTargetRaw}
          />
          <RateSlider
            label={t('analysis.fire.withdrawalRate')}
            value={withdrawalRate}
            min={3}
            max={5}
            step={0.1}
            onChange={setWithdrawalRate}
          />
          <RateSlider
            label={t('analysis.fire.realReturn')}
            value={realReturn}
            min={4}
            max={8}
            step={0.5}
            onChange={setRealReturn}
          />
          <div className="space-y-2">
            <p className="flex items-center gap-1.5 text-sm font-medium">
              <span id="fire-tax">{t('analysis.fire.tax', rates)}</span>
              <InfoTip label={t('analysis.fire.taxDetail')}>{t('analysis.fire.taxHint', rates)}</InfoTip>
            </p>
            <Tabs value={netOfTax ? 'net' : 'gross'} onValueChange={(value) => setNetOfTax(value === 'net')}>
              <TabsList aria-labelledby="fire-tax">
                <TabsTrigger value="gross">{t('analysis.fire.gross')}</TabsTrigger>
                <TabsTrigger value="net">{t('analysis.fire.net')}</TabsTrigger>
              </TabsList>
            </Tabs>
          </div>
        </div>

        {result == null || unknown ? (
          <p role="status" className="rounded-xl bg-muted/40 px-4 py-3 text-sm text-muted-foreground">
            {t(unknown ? 'analysis.fire.noExpenses' : 'analysis.fire.invalid')}
          </p>
        ) : (
          <>
            <div className="grid gap-3 sm:grid-cols-3">
              <div className="rounded-xl bg-muted/40 px-4 py-3">
                <p className="text-xs text-muted-foreground">{t('analysis.fire.date')}</p>
                <p className="mt-1 text-lg font-semibold text-foreground" data-testid="fire-date">
                  {result.months == null
                    ? t('analysis.fire.unreachable')
                    : result.months === 0
                      ? t('analysis.fire.now')
                      : monthLabel(result.months)}
                </p>
              </div>
              <div className="rounded-xl bg-muted/40 px-4 py-3">
                <p className="text-xs text-muted-foreground">{t('analysis.fire.required')}</p>
                <p className="mt-1 text-lg font-semibold text-foreground">
                  <CurrencyDisplay value={result.requiredThen ?? result.requiredToday} />
                </p>
              </div>
              <div className="rounded-xl bg-muted/40 px-4 py-3">
                <p className="text-xs text-muted-foreground">{t('analysis.fire.capital')}</p>
                <p className="mt-1 text-lg font-semibold text-foreground">
                  <CurrencyDisplay value={capital} />
                </p>
              </div>
            </div>

            <div className="space-y-2">
              <div className="flex items-baseline justify-between gap-3 text-sm">
                <span className="text-muted-foreground">{t('analysis.fire.progress')}</span>
                <span className="font-semibold tabular-nums text-foreground">
                  {formatPercent(result.progressPercent, { fractionDigits: 0 })}
                </span>
              </div>
              <div
                className="h-2 w-full overflow-hidden rounded-full bg-muted"
                role="progressbar"
                aria-label={t('analysis.fire.progress')}
                aria-valuemin={0}
                aria-valuemax={100}
                aria-valuenow={Math.round(result.progressPercent)}
              >
                <div className="h-full rounded-full bg-primary" style={{ width: `${result.progressPercent}%` }} />
              </div>
            </div>

            {result.loanEnds.length > 0 && customTarget === null && (
              <div className="space-y-1">
                <p className="text-sm font-medium text-foreground">{t('analysis.fire.loansTitle')}</p>
                <ul className="divide-y divide-border/60">
                  {result.loanEnds.map((loan) => (
                    <li key={loan.accountId} className="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-1 py-2 text-sm">
                      <span className="min-w-0 text-foreground">
                        {loan.name} <span className="text-muted-foreground">· {monthLabel(loan.month)}</span>
                      </span>
                      <span className="tabular-nums text-muted-foreground">
                        {t('analysis.fire.perMonthLess', { amount: money.amount(loan.monthlyPayment) })}
                      </span>
                    </li>
                  ))}
                  <li className="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-1 py-2 text-sm">
                    <span className="text-foreground">{t('analysis.fire.expensesAfterLoans')}</span>
                    <CurrencyDisplay value={result.expensesAfterLoans} className="font-semibold text-foreground" />
                  </li>
                </ul>
              </div>
            )}
          </>
        )}

        <p className="text-xs text-muted-foreground">{t('analysis.fire.disclaimer', rates)}</p>
      </CardContent>
    </Card>
  )
}
