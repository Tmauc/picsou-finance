import { useId, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { CurrencyDisplay } from '@/components/shared/CurrencyDisplay'
import { NativeSelect } from '@/components/shared/NativeSelect'
import { NumericInput } from '@/components/shared/NumericInput'
import { ShareToggle } from '@/components/shared/ShareToggle'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Label } from '@/components/ui/label'
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { useMoney } from '@/hooks/use-money'
import { capitalizeFirst, formatPercent, localeFromLanguage, parseAmount, toDate } from '@/lib/utils'
import type { LoanScheduleResponse } from '@/types/api'
import { runningLoan, simulateLoan, type RunningLoan, type Scenario } from './loan-simulation'

export interface SimulatedLoan {
  accountId: number
  name: string
  /** The viewer's share, which already weighs `data`. */
  sharePercent: number
  data: LoanScheduleResponse
}

/** An empty field keeps the loan as it is; undefined when the text is no positive number. */
function stated(raw: string, fallback: number): number | undefined {
  if (raw.trim() === '') return fallback
  const value = parseAmount(raw)
  return Number.isFinite(value) && value >= 0 ? value : undefined
}

function Field({ label, placeholder, value, invalid, onChange }: {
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

function Figure({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div className="rounded-xl bg-muted/40 px-4 py-3">
      <dt className="text-sm text-muted-foreground">{label}</dt>
      <dd className="mt-1 text-lg font-semibold tabular-nums text-foreground">{children}</dd>
    </div>
  )
}

/** The fields and the result for one loan; keyed by loan and by part, so switching starts afresh. */
function Simulation({ loan }: { loan: RunningLoan }) {
  const { t, i18n } = useTranslation()
  const money = useMoney()
  const keepId = useId()
  const [lumpRaw, setLumpRaw] = useState('')
  const [rateRaw, setRateRaw] = useState('')
  const [insuranceRaw, setInsuranceRaw] = useState('')
  const [keep, setKeep] = useState<Scenario['keep']>('payment')

  const lumpSum = stated(lumpRaw, 0)
  const ratePercent = stated(rateRaw, loan.ratePercent)
  const insurance = stated(insuranceRaw, loan.insurance)
  // An invalid field shows no result rather than a figure computed from half the input.
  const result =
    lumpSum === undefined || ratePercent === undefined || insurance === undefined
      ? null
      : simulateLoan(loan, { lumpSum, ratePercent, insurance, keep })

  const locale = localeFromLanguage(i18n.resolvedLanguage ?? i18n.language)
  const monthOf = (date: string) =>
    capitalizeFirst(new Intl.DateTimeFormat(locale, { month: 'long', year: 'numeric' }).format(toDate(date)), locale)

  return (
    <>
      <p className="text-sm text-muted-foreground">
        {t('debt.simulator.today', {
          balance: money.amount(loan.balance),
          payment: money.amount(loan.payment),
          rate: formatPercent(loan.ratePercent, { fractionDigits: 2 }, locale),
          count: loan.due.length,
        })}
      </p>
      <div className="grid gap-4 @[34rem]:grid-cols-3">
        <Field
          label={t('debt.simulator.lumpSum')}
          placeholder={money.amount(0)}
          value={lumpRaw}
          invalid={lumpSum === undefined}
          onChange={setLumpRaw}
        />
        <Field
          label={t('debt.simulator.rate')}
          placeholder={formatPercent(loan.ratePercent, { fractionDigits: 2 }, locale)}
          value={rateRaw}
          invalid={ratePercent === undefined}
          onChange={setRateRaw}
        />
        <Field
          label={t('debt.simulator.insurance')}
          placeholder={money.amount(loan.insurance)}
          value={insuranceRaw}
          invalid={insurance === undefined}
          onChange={setInsuranceRaw}
        />
      </div>
      <div className="space-y-2">
        <p id={keepId} className="text-sm font-medium">{t('debt.simulator.goal')}</p>
        <Tabs value={keep} onValueChange={(value) => setKeep(value as Scenario['keep'])}>
          <TabsList aria-labelledby={keepId}>
            <TabsTrigger value="payment">{t('debt.simulator.shorter')}</TabsTrigger>
            <TabsTrigger value="duration">{t('debt.simulator.lower')}</TabsTrigger>
          </TabsList>
        </Tabs>
      </div>
      {result == null ? (
        <p role="status" className="rounded-xl bg-muted/40 px-4 py-3 text-sm text-muted-foreground">
          {t('debt.simulator.invalid')}
        </p>
      ) : (
        <div className="space-y-3" aria-live="polite">
          <dl className="grid gap-3 @[24rem]:grid-cols-2 @[48rem]:grid-cols-4">
            <Figure label={t('debt.simulator.saved')}>
              <CurrencyDisplay value={result.interestSaved + result.insuranceSaved} />
            </Figure>
            <Figure label={t('debt.simulator.monthsGained')}>
              {t('debt.simulator.months', { count: result.monthsGained })}
            </Figure>
            <Figure label={t('debt.simulator.newPayment')}>
              <CurrencyDisplay value={result.payment} />
            </Figure>
            <Figure label={t('debt.simulator.newEnd')}>
              {result.endDate ? monthOf(result.endDate) : t('debt.simulator.repaid')}
            </Figure>
          </dl>
          <p className="text-sm text-muted-foreground">
            {t('debt.simulator.split', {
              interest: money.amount(result.interestSaved),
              insurance: money.amount(result.insuranceSaved),
            })}
          </p>
        </div>
      )}
      <p className="text-sm text-muted-foreground">{t('debt.simulator.note')}</p>
    </>
  )
}

/** Early repayment and renegotiation, from the real figures of the loan. Nothing is saved. */
export function LoanSimulatorCard({ loans }: { loans: SimulatedLoan[] }) {
  const { t } = useTranslation()
  const [chosenId, setChosenId] = useState<number | null>(null)
  const [whole, setWhole] = useState(false)

  const running = loans.filter((loan) => loan.sharePercent > 0 && runningLoan(loan.data) != null)
  const chosen = running.find((loan) => loan.accountId === chosenId) ?? running[0]
  if (!chosen) return null
  const shared = chosen.sharePercent < 100
  const loan = runningLoan(chosen.data, shared && whole ? 100 / chosen.sharePercent : 1)!

  return (
    <Card>
      <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-3 pb-3">
        <CardTitle className="text-base">{t('debt.simulator.title')}</CardTitle>
        {shared && <ShareToggle whole={whole} onChange={setWhole} />}
      </CardHeader>
      <CardContent className="@container space-y-4">
        {running.length > 1 && (
          <NativeSelect
            aria-label={t('debt.simulator.loan')}
            value={chosen.accountId}
            onChange={(e) => setChosenId(Number(e.target.value))}
          >
            {running.map((item) => (
              <option key={item.accountId} value={item.accountId}>{item.name}</option>
            ))}
          </NativeSelect>
        )}
        <Simulation key={`${chosen.accountId}-${whole}`} loan={loan} />
      </CardContent>
    </Card>
  )
}
