import { useTranslation } from 'react-i18next'
import { Link } from 'react-router'
import { CaretRight } from '@phosphor-icons/react'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import { Progress } from '@/components/ui/progress'
import { CurrencyDisplay } from '@/components/shared/CurrencyDisplay'
import { cn, formatLocalDate, formatPercent, toLocalIsoDate } from '@/lib/utils'
import type { DashboardLiability, LoanBreakdown } from '@/types/api'

interface Props {
  liabilities: DashboardLiability[]
  totalMonthlyPayment?: number | null
  /** The loans added up; absent when none has a schedule. */
  loanBreakdown?: LoanBreakdown | null
}

/**
 * Renders the dashboard's liabilities as their own reading, separate from assets and
 * portfolio performance (issue #18). Each row shows the outstanding amount in red, then
 * a loan's repayment progress, monthly payment and what it goes to, or a credit card's next
 * statement. A row opens its account.
 */
export function LiabilitiesCard({ liabilities, totalMonthlyPayment, loanBreakdown }: Props) {
  const { t } = useTranslation()
  const totalDebt = liabilities.reduce((sum, l) => sum + l.balanceEur, 0)

  return (
    <Card>
      <CardHeader>
        <CardTitle>{t('dashboard.liabilities')}</CardTitle>
        <CardDescription className="flex flex-wrap gap-x-4 gap-y-1">
          <span>
            {t('common.labelColon', { label: t('dashboard.totalLiabilities') })}{' '}
            <span className="font-medium text-destructive">
              <CurrencyDisplay value={totalDebt} />
            </span>
          </span>
          {totalMonthlyPayment != null && (
            <span>
              {t('common.labelColon', { label: t('dashboard.monthlyPayment') })}{' '}
              <span className="font-medium text-foreground">
                <CurrencyDisplay value={totalMonthlyPayment} />{t('dashboard.perMonthSuffix')}
              </span>
            </span>
          )}
          {loanBreakdown && (
            <>
              <span>
                {t('common.labelColon', { label: t('dashboard.loanBreakdown.paidPrincipal') })}{' '}
                <span className="font-medium text-foreground">
                  <CurrencyDisplay value={loanBreakdown.paidPrincipalTotal} />
                </span>
              </span>
              <span>
                {t('common.labelColon', { label: t('dashboard.loanBreakdown.paidCost') })}{' '}
                <span className="font-medium text-foreground">
                  <CurrencyDisplay value={loanBreakdown.paidInterestTotal + loanBreakdown.paidInsuranceTotal} />
                </span>
              </span>
            </>
          )}
        </CardDescription>
      </CardHeader>
      <CardContent className="space-y-3">
        {liabilities.map((liability) => (
          <Link
            key={liability.accountId}
            to={`/accounts/${liability.accountId}`}
            className="flex flex-col gap-1.5 rounded-xl bg-muted/40 px-4 py-3 transition-colors hover:bg-muted/70"
          >
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-2 min-w-0">
                <span
                  className="size-2 shrink-0 rounded-full"
                  style={{ background: liability.color }}
                />
                <span className="truncate text-sm font-medium">{liability.name}</span>
              </div>
              <span className="flex shrink-0 items-center gap-1.5 text-sm font-semibold text-destructive">
                <CurrencyDisplay value={liability.balanceEur} />
                <CaretRight className="size-3.5 text-muted-foreground" aria-hidden="true" />
              </span>
            </div>

            {liability.accountType === 'CREDIT_CARD'
              ? <CardStatement liability={liability} />
              : <LoanProgress liability={liability} />}
            {liability.breakdown && <LoanSplit breakdown={liability.breakdown} />}
          </Link>
        ))}
      </CardContent>
    </Card>
  )
}

function LoanProgress({ liability }: { liability: DashboardLiability }) {
  const { t } = useTranslation()
  const { percentPaid, monthlyPayment } = liability

  if (percentPaid == null) {
    return (
      <div className="flex items-center gap-1.5">
        <span
          aria-label="Parameters not configured"
          className="flex size-3.5 shrink-0 items-center justify-center rounded-full border border-muted-foreground/60 text-[9px] text-muted-foreground"
        >
          i
        </span>
        <span className="text-xs italic text-muted-foreground">
          {t('dashboard.loanParamsUnconfigured')}
        </span>
      </div>
    )
  }

  return (
    <div className="flex items-center gap-2">
      <Progress
        value={percentPaid}
        className="flex-1 [&_[data-slot=progress-indicator]]:bg-primary/60 dark:[&_[data-slot=progress-indicator]]:bg-primary/75"
      />
      <span className="shrink-0 text-xs text-muted-foreground">
        {formatPercent(percentPaid, { fractionDigits: 0 })}
        {monthlyPayment != null && (
          <> · <CurrencyDisplay value={monthlyPayment} className="text-foreground" />{t('dashboard.perMonthSuffix')}</>
        )}
      </span>
    </div>
  )
}

/** What the installment goes to, then what the loan has cost so far. */
function LoanSplit({ breakdown }: { breakdown: LoanBreakdown }) {
  const { t } = useTranslation()
  const parts = [
    { key: 'principal', value: breakdown.monthlyPrincipal, color: 'bg-primary' },
    { key: 'interest', value: breakdown.monthlyInterest, color: 'bg-(--slice-4)' },
    { key: 'insurance', value: breakdown.monthlyInsurance, color: 'bg-muted-foreground' },
  ].filter((part) => part.value > 0)

  return (
    <div className="space-y-1.5 text-xs text-muted-foreground">
      {parts.length > 0 && (
        <>
          <div
            role="img"
            aria-label={t('dashboard.loanBreakdown.barLabel')}
            className="flex h-2 w-full gap-px overflow-hidden rounded-full bg-muted"
          >
            {parts.map((part) => (
              <span key={part.key} className={part.color} style={{ flexGrow: part.value, flexBasis: 0 }} />
            ))}
          </div>
          <p className="flex flex-wrap gap-x-3 gap-y-0.5">
            {parts.map((part) => (
              <span key={part.key} className="inline-flex items-center gap-1.5">
                <span aria-hidden="true" className={cn('size-1.5 shrink-0 rounded-full', part.color)} />
                {t(`dashboard.loanBreakdown.${part.key}`)}{' '}
                <CurrencyDisplay value={part.value} className="text-foreground" />
                {part.key === 'principal' && ` (${formatPercent(breakdown.principalSharePercent, { fractionDigits: 0 })})`}
              </span>
            ))}
          </p>
        </>
      )}
      <p>
        {t('common.labelColon', { label: t('dashboard.loanBreakdown.paidPrincipal') })}{' '}
        <CurrencyDisplay value={breakdown.paidPrincipalTotal} className="text-foreground" />{' '}
        {t('dashboard.loanBreakdown.repaidOf')}{' '}
        <CurrencyDisplay value={breakdown.initialPrincipal} className="text-foreground" />
        {' · '}
        {t('common.labelColon', { label: t('dashboard.loanBreakdown.paidCost') })}{' '}
        <CurrencyDisplay
          value={breakdown.paidInterestTotal + breakdown.paidInsuranceTotal}
          className="text-foreground"
        />
      </p>
    </div>
  )
}

/** A card has no amortisation: what matters is the next statement, when the provider knows it. */
function CardStatement({ liability }: { liability: DashboardLiability }) {
  const { t } = useTranslation()
  const { paymentDueAmountEur, paymentDueDate, cardNature } = liability

  if (paymentDueAmountEur == null && !paymentDueDate) return null
  // A due date already behind us is the last statement, already debited: say so, not "due".
  // Debited on its date: from that day on it is the last statement (as the sync counts it).
  const settled = cardNature === 'DEFERRED_DEBIT'
    && paymentDueDate != null && paymentDueDate <= toLocalIsoDate()

  return (
    <p className="text-xs text-muted-foreground">
      {paymentDueAmountEur != null && (
        <>
          {t(settled ? 'dashboard.lastStatement' : 'dashboard.amountDue')}{' '}
          <span className="font-medium text-foreground">
            <CurrencyDisplay value={paymentDueAmountEur} />
          </span>
        </>
      )}
      {paymentDueAmountEur != null && paymentDueDate && ' · '}
      {paymentDueDate && t(settled ? 'dashboard.debitedOn' : 'dashboard.dueOn', { date: formatLocalDate(paymentDueDate) })}
    </p>
  )
}
