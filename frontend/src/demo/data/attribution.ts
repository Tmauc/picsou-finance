import type { Account, AttributionPeriod, WealthAttribution, WealthScope } from '@/types/api'
import { mockDashboard } from './dashboard'
import { demoLoanSchedule } from './loans'
import { isoDate } from './dates'

const round2 = (n: number) => Math.round(n * 100) / 100
const MONTHS: Record<Exclude<AttributionPeriod, 'ytd'>, number> = { '1m': 1, '3m': 3, '6m': 6, '1y': 11, all: 11 }
const CASH_TYPES = ['CHECKING', 'SAVINGS', 'LEP', 'LIVRET_A']
const MORTGAGE_ID = 15

/** Read from the demo dashboard and loans, so the bridge ends on the net worth shown elsewhere. */
export function mockAttribution(
  accounts: Account[], period: AttributionPeriod, scope: WealthScope,
): WealthAttribution {
  const { totalNetWorth: end, netWorthHistory, assets } = mockDashboard(accounts)
  const now = new Date()
  const months = period === 'ytd' ? Math.max(1, now.getMonth()) : MONTHS[period]
  const start = netWorthHistory[Math.max(0, netWorthHistory.length - 1 - months)]
  const of = (types: string[]) =>
    round2(assets.filter((a) => types.includes(a.accountType)).reduce((sum, a) => sum + a.balanceEur, 0))

  const loans = accounts.filter((a) => a.type === 'LOAN' && a.debt)
  const activeLoans = loans.map((a) => ({
    accountId: a.id, name: a.name, remainingBalance: a.currentBalanceEur,
    monthlyPayment: a.debt!.monthlyPayment ?? 0,
    remainingMonths: demoLoanSchedule(a.debt).summary.remainingInstallments,
    linkedToProperty: a.id === MORTGAGE_ID, sharePercent: 100,
  }))
  const mortgagePrincipalPaid = round2(
    loans.reduce((sum, a) => sum + demoLoanSchedule(a.debt).summary.monthlyCapital * months, 0))
  const totalDelta = round2(end - start.total)
  const financialSavings = 640 * months
  const mortgage = activeLoans.find((loan) => loan.linkedToProperty)?.remainingBalance ?? 0
  const realEstateNetEquity = round2(of(['REAL_ESTATE']) - mortgage)
  const cashReserve = of(CASH_TYPES)
  const monthlyBurnRate = 2850

  const bucket = (kind: 'CTO' | 'PEA' | 'ASSURANCE_VIE', amount: number, taxRatePercent: number) => {
    const latentGain = round2(amount * 0.18)
    return { kind, amount, latentGain, taxRatePercent, latentTax: round2((latentGain * taxRatePercent) / 100) }
  }
  const taxed = [
    bucket('CTO', of(['COMPTE_TITRES', 'BROKERAGE', 'CRYPTO', 'PRECIOUS_METALS', 'SCPI', 'CROWDFUNDING']), 31.4),
    bucket('PEA', of(['PEA', 'PER', 'EMPLOYEE_SAVINGS']), 18.6),
    bucket('ASSURANCE_VIE', of(['ASSURANCE_VIE']), 17.2),
  ]
  const taxedAmount = taxed.reduce((sum, b) => sum + b.amount, 0)
  return {
    scope, from: start.date, to: isoDate(now),
    startNetWorth: start.total, endNetWorth: end, totalDelta, financialSavings, mortgagePrincipalPaid,
    marketAndPropertyEffect: round2(totalDelta - financialSavings - mortgagePrincipalPaid),
    partialAccounts: 0,
    liquidNetWorth: round2(end - realEstateNetEquity), realEstateNetEquity, cashReserve,
    monthlyBurnRate, emergencyFundMonths: Math.round((cashReserve / monthlyBurnRate) * 10) / 10,
    trailingMonths: 12, trailingAnnualExpenses: monthlyBurnRate * 12, trailingMonthlySavings: 640,
    activeLoans,
    taxBuckets: [
      ...taxed,
      {
        kind: 'TAX_FREE', amount: round2(end - taxedAmount),
        latentGain: 0, taxRatePercent: 0, latentTax: 0,
      },
    ],
  }
}
