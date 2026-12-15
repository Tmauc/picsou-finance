import type { ActiveLoan, WealthAttribution } from '@/types/api'

/** Past this the answer is "not with these figures" rather than a date. */
const MAX_MONTHS = 60 * 12

export interface FireInput {
  capital: number
  monthlySavings: number
  /** Loan payments included, as the bank debits them. */
  annualExpenses: number
  loans: ActiveLoan[]
  withdrawalRatePercent: number
  /** Above inflation, so every amount stays in today's euros. */
  realReturnPercent: number
  /** Replaces the computed capital when the member states one. */
  customTarget: number | null
}

export interface LoanEnd {
  accountId: number
  name: string
  monthlyPayment: number
  month: number
}

export interface FireResult {
  /** Months until the capital covers the need; null when it never does. */
  months: number | null
  /** What is needed if one stopped today, and on the day it is reached. */
  requiredToday: number
  requiredThen: number | null
  /** Spending left once every dated loan is repaid, a year. */
  expensesAfterLoans: number
  progressPercent: number
  loanEnds: LoanEnd[]
}

/** The financial wealth a simulation starts from, less what a sale today would owe when asked. */
export function startingCapital(data: WealthAttribution, netOfTax: boolean): number {
  const tax = data.taxBuckets.reduce((sum, bucket) => sum + bucket.latentTax, 0)
  return netOfTax ? data.liquidNetWorth - tax : data.liquidNetWorth
}

/**
 * When the capital can carry the spending.
 *
 * A loan ends: its payments are a fixed sum to hold, not a spending to fund for ever. So the need is
 * the lasting spending over the withdrawal rate, plus the payments still due that day. Once a loan is
 * repaid its payment goes to savings. A loan without an end date stays in the spending. The balance of
 * a loan not tied to a property already lowers the capital, so its payments are not counted twice.
 */
export function simulateFire(input: FireInput): FireResult {
  const dated = input.loans.flatMap((loan) =>
    loan.remainingMonths != null && loan.remainingMonths > 0
      ? [{ ...loan, month: loan.remainingMonths }]
      : [],
  )
  const payments = dated.reduce((sum, loan) => sum + loan.monthlyPayment, 0)
  const expensesAfterLoans = Math.max(0, input.annualExpenses - payments * 12)
  const lasting = expensesAfterLoans / (input.withdrawalRatePercent / 100)
  const required = (month: number) =>
    input.customTarget ??
    lasting +
      dated
        .filter((loan) => loan.linkedToProperty)
        .reduce((sum, loan) => sum + loan.monthlyPayment * Math.max(0, loan.month - month), 0)

  const growth = (1 + input.realReturnPercent / 100) ** (1 / 12)
  let capital = input.capital
  let months: number | null = null
  for (let month = 0; month <= MAX_MONTHS; month++) {
    if (capital >= required(month)) {
      months = month
      break
    }
    const freed = dated
      .filter((loan) => loan.month <= month)
      .reduce((sum, loan) => sum + loan.monthlyPayment, 0)
    capital = capital * growth + input.monthlySavings + freed
  }

  const requiredToday = required(0)
  return {
    months,
    requiredToday,
    requiredThen: months == null ? null : required(months),
    expensesAfterLoans,
    progressPercent:
      requiredToday > 0 ? Math.min(100, Math.max(0, (input.capital / requiredToday) * 100)) : 100,
    loanEnds: dated
      .map(({ accountId, name, monthlyPayment, month }) => ({ accountId, name, monthlyPayment, month }))
      .sort((a, b) => a.month - b.month),
  }
}
