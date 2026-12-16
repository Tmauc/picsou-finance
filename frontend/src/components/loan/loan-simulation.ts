import type { LoanInstallment, LoanScheduleResponse } from '@/types/api'

const cents = (value: number) => Math.round(value * 100) / 100

/** A loan as it stands today, read from its schedule. */
export interface RunningLoan {
  balance: number
  /** Nominal yearly rate, in percent. */
  ratePercent: number
  /** The instalment, insurance included. */
  payment: number
  insurance: number
  /** The instalments still due. */
  due: LoanInstallment[]
}

export interface Scenario {
  lumpSum: number
  ratePercent: number
  insurance: number
  /** What the change buys: fewer instalments, or smaller ones. */
  keep: 'payment' | 'duration'
}

export interface SimulationResult {
  interestSaved: number
  insuranceSaved: number
  monthsGained: number
  payment: number
  /** Null when the lump sum repays everything. */
  endDate: string | null
}

/**
 * Every amount of a schedule is weighed by the viewer's share; `factor` brings them to the part to
 * simulate. Null when nothing is left to repay, or without a schedule to read.
 */
export function runningLoan({ summary, schedule }: LoanScheduleResponse, factor = 1): RunningLoan | null {
  const due = schedule.slice(summary.paidInstallments)
  if (due.length === 0 || summary.remainingBalance <= 0 || summary.totalCapitalCost <= 0) return null
  // The first interest, on the whole principal, is the one where rounding to the cent weighs least.
  const rate = (schedule[0].interest / summary.totalCapitalCost) * 1200
  return {
    balance: cents(summary.remainingBalance * factor),
    ratePercent: Math.round(rate * 1000) / 1000,
    payment: cents(summary.monthlyPayment * factor),
    insurance: cents(summary.monthlyInsurance * factor),
    due,
  }
}

function annuity(balance: number, monthlyRate: number, months: number): number {
  return cents(monthlyRate === 0 ? balance / months : (balance * monthlyRate) / (1 - (1 + monthlyRate) ** -months))
}

/** The instalments as the backend computes them, the last one taking what is left. */
function repay(balance: number, monthlyRate: number, credit: number, maxMonths: number) {
  let remaining = balance
  let interest = 0
  let months = 0
  while (remaining > 0 && months < maxMonths) {
    months++
    const part = cents(remaining * monthlyRate)
    interest += part
    remaining = months === maxMonths ? 0 : cents(Math.max(0, remaining - (credit - part)))
  }
  return { interest, months }
}

/**
 * What a repayment or a renegotiation made today changes, the remaining instalments of the loan
 * being the reference. Penalties and fees are left out.
 *
 * Both sides go through the same calculation, so a scenario that changes nothing saves exactly zero.
 */
export function simulateLoan(loan: RunningLoan, scenario: Scenario): SimulationResult {
  const term = loan.due.length
  const credit = loan.payment - loan.insurance
  const before = repay(loan.balance, loan.ratePercent / 1200, credit, term)

  const balance = cents(Math.max(0, loan.balance - scenario.lumpSum))
  const monthlyRate = scenario.ratePercent / 1200
  const unchanged = balance === loan.balance && scenario.ratePercent === loan.ratePercent
  const newCredit =
    balance === 0 ? 0 : scenario.keep === 'payment' || unchanged ? credit : annuity(balance, monthlyRate, term)
  const after = repay(balance, monthlyRate, newCredit, term)
  return {
    interestSaved: cents(before.interest - after.interest),
    insuranceSaved: cents(loan.insurance * before.months - scenario.insurance * after.months),
    monthsGained: before.months - after.months,
    payment: balance === 0 ? 0 : cents(newCredit + scenario.insurance),
    endDate: after.months === 0 ? null : loan.due[after.months - 1].date,
  }
}
