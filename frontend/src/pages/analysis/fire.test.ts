import { describe, expect, it } from 'vitest'
import type { ActiveLoan, WealthAttribution } from '@/types/api'
import { simulateFire, startingCapital, type FireInput } from './fire'

const loan: ActiveLoan = {
  accountId: 1, name: 'Home', remainingBalance: 12000, monthlyPayment: 1000, remainingMonths: 12,
  linkedToProperty: true, sharePercent: 50,
}
const base: FireInput = {
  capital: 0, monthlySavings: 1000, annualExpenses: 24000, loans: [], withdrawalRatePercent: 4,
  realReturnPercent: 0, customTarget: null,
}

describe('simulateFire', () => {
  it('needs the yearly spending over the withdrawal rate', () => {
    const result = simulateFire(base)
    expect(result.requiredToday).toBe(600000)
    expect(result.months).toBe(600)
    expect(simulateFire({ ...base, capital: 600000 })).toMatchObject({ months: 0, progressPercent: 100 })
  })

  it('stops counting a payment once its loan is repaid, and saves it from then on', () => {
    const result = simulateFire({ ...base, loans: [loan] })
    expect(result.expensesAfterLoans).toBe(12000)
    // 300 000 for the lasting spending, plus the twelve payments still due today.
    expect(result.requiredToday).toBe(312000)
    expect(result.requiredThen).toBe(300000)
    // 12 months at 1 000, then 2 000 a month.
    expect(result.months).toBe(12 + 144)
    expect(result.loanEnds).toEqual([{ accountId: 1, name: 'Home', monthlyPayment: 1000, month: 12 }])
  })

  it('does not count twice a loan the capital already bears', () => {
    const result = simulateFire({ ...base, loans: [{ ...loan, linkedToProperty: false }] })
    expect(result.requiredToday).toBe(300000)
  })

  it('keeps a loan without an end in the spending', () => {
    const result = simulateFire({ ...base, loans: [{ ...loan, remainingMonths: null }] })
    expect(result.expensesAfterLoans).toBe(24000)
    expect(result.loanEnds).toEqual([])
  })

  it('aims at the stated target, and says when nothing gets there', () => {
    expect(simulateFire({ ...base, customTarget: 10000 }).months).toBe(10)
    expect(simulateFire({ ...base, monthlySavings: -10 }).months).toBeNull()
  })
})

it('takes the latent tax off the capital only when asked', () => {
  const data = {
    liquidNetWorth: 1000, taxBuckets: [{ latentTax: 30 }, { latentTax: 12 }],
  } as unknown as WealthAttribution
  expect(startingCapital(data, false)).toBe(1000)
  expect(startingCapital(data, true)).toBe(958)
})
