import { describe, expect, it } from 'vitest'
import { demoLoanSchedule } from '@/demo/data/loans'
import { runningLoan, simulateLoan } from './loan-simulation'

const schedule = demoLoanSchedule(
  {
    linkedAccountId: null, linkedAccountName: null, borrowedAmount: 200000, interestRate: 0.03, monthlyPayment: null,
    lenderName: null, startDate: '2020-01-01', endDate: '2040-01-01', insuranceMonthly: 40, fileFees: null,
  },
  '2026-01-15',
)
const loan = runningLoan(schedule)!
const same = { lumpSum: 0, ratePercent: loan.ratePercent, insurance: loan.insurance, keep: 'payment' as const }

describe('runningLoan', () => {
  it('reads the rate and the remaining instalments from the schedule', () => {
    expect(loan).toMatchObject({ ratePercent: 3, insurance: 40 })
    expect(loan.due).toHaveLength(schedule.summary.remainingInstallments)
    expect(runningLoan(schedule, 2)!.balance).toBeCloseTo(loan.balance * 2, 2)
  })

  it('is null once repaid or without a schedule', () => {
    expect(runningLoan({ ...schedule, schedule: [] })).toBeNull()
  })
})

describe('simulateLoan', () => {
  it('saves nothing when nothing changes, whatever is kept', () => {
    for (const keep of ['payment', 'duration'] as const) {
      expect(simulateLoan(loan, { ...same, keep })).toEqual({
        interestSaved: 0, insuranceSaved: 0, monthsGained: 0, payment: loan.payment, endDate: schedule.schedule.at(-1)!.date,
      })
    }
  })

  it('agrees with the interest left in the schedule', () => {
    const left = loan.due.reduce((sum, row) => sum + row.interest, 0)
    const cleared = simulateLoan(loan, { ...same, lumpSum: loan.balance })
    expect(Math.abs(cleared.interestSaved - left)).toBeLessThan(1)
    expect(cleared).toMatchObject({ monthsGained: loan.due.length, payment: 0, endDate: null })
    expect(cleared.insuranceSaved).toBe(40 * loan.due.length)
  })

  it('shortens the loan or lowers the instalment, and shortening saves more', () => {
    const shorter = simulateLoan(loan, { ...same, lumpSum: 30000 })
    const lower = simulateLoan(loan, { ...same, lumpSum: 30000, keep: 'duration' })
    expect(shorter.monthsGained).toBeGreaterThan(30)
    expect(shorter.payment).toBe(loan.payment)
    expect(shorter.insuranceSaved).toBe(40 * shorter.monthsGained)
    expect(lower.monthsGained).toBe(0)
    expect(lower.payment).toBeLessThan(loan.payment)
    expect(shorter.interestSaved).toBeGreaterThan(lower.interestSaved)
  })

  it('prices a cheaper rate and a cheaper insurance apart', () => {
    const insurance = simulateLoan(loan, { ...same, insurance: 15 })
    expect(insurance).toMatchObject({ interestSaved: 0, insuranceSaved: 25 * loan.due.length, monthsGained: 0 })
    expect(insurance.payment).toBeCloseTo(loan.payment - 25, 2)
    const rate = simulateLoan(loan, { ...same, ratePercent: 2, keep: 'duration' })
    expect(rate.interestSaved).toBeGreaterThan(10000)
    expect(rate.insuranceSaved).toBe(0)
  })
})
