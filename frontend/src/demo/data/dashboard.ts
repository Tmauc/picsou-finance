import type { Account, DashboardData, LoanBreakdown } from '@/types/api'
import { LIABILITY_ACCOUNT_TYPES } from '@/lib/constants'
import { isLiveAccount } from '@/features/accounts/status'
import { mockGoals } from './goals'
import { demoLoanSchedule } from './loans'
import { netWorthHistory } from './history'

const round2 = (n: number) => Math.round(n * 100) / 100

function withShare(amounts: Omit<LoanBreakdown, 'principalSharePercent'>): LoanBreakdown {
  const monthly = amounts.monthlyPrincipal + amounts.monthlyInterest + amounts.monthlyInsurance
  return { ...amounts, principalSharePercent: monthly > 0 ? round2((amounts.monthlyPrincipal / monthly) * 100) : 0 }
}

function loanBreakdown({ debt }: Account): LoanBreakdown {
  const { summary } = demoLoanSchedule(debt)
  return withShare({
    monthlyPrincipal: summary.monthlyCapital,
    monthlyInterest: summary.monthlyInterest,
    monthlyInsurance: summary.monthlyInsurance,
    paidPrincipalTotal: summary.capitalRepaid,
    paidInterestTotal: summary.interestRepaid,
    paidInsuranceTotal: summary.insuranceRepaid,
    initialPrincipal: summary.totalCapitalCost,
  })
}

function sumBreakdowns(parts: LoanBreakdown[]): LoanBreakdown | undefined {
  const sum = (field: keyof LoanBreakdown) => round2(parts.reduce((total, part) => total + part[field], 0))
  return parts.length === 0 ? undefined : withShare({
    monthlyPrincipal: sum('monthlyPrincipal'),
    monthlyInterest: sum('monthlyInterest'),
    monthlyInsurance: sum('monthlyInsurance'),
    paidPrincipalTotal: sum('paidPrincipalTotal'),
    paidInterestTotal: sum('paidInterestTotal'),
    paidInsuranceTotal: sum('paidInsuranceTotal'),
    initialPrincipal: sum('initialPrincipal'),
  })
}

export function mockDashboard(accounts: Account[]): DashboardData {
  // Derived from the accounts with DashboardService's rule, so the dashboard and the Accounts page
  // report one net worth: pockets are skipped (their wallet already counts them), and a liability
  // is the positive amount owed.
  const topLevel = accounts.filter(a => a.parentAccountId == null && isLiveAccount(a))
  const assets = topLevel.filter(a => !LIABILITY_ACCOUNT_TYPES.includes(a.type))
  const liabilities = topLevel.filter(a => LIABILITY_ACCOUNT_TYPES.includes(a.type))

  const totalAssets = round2(assets.reduce((sum, a) => sum + a.currentBalanceEur, 0))
  const totalLiabilities = round2(liabilities.reduce((sum, a) => sum + Math.abs(a.currentBalanceEur), 0))

  const toItem = (a: Account, divisor: number) => ({
    accountId: a.id,
    name: a.name,
    color: a.color,
    balanceEur: a.currentBalanceEur,
    percentage: divisor > 0 ? Math.round((a.currentBalanceEur / divisor) * 1000) / 10 : 0,
    accountType: a.type,
    hasHoldings: ['PEA', 'COMPTE_TITRES', 'CRYPTO'].includes(a.type),
  })

  // The donut excludes receivables, so its divisor is the included assets only; the wealth
  // modes and the history curve use `assets`, which keeps the peer loans.
  const distributable = assets.filter(a => a.type !== 'PEER_LOAN')
  const distributableTotal = round2(distributable.reduce((sum, a) => sum + a.currentBalanceEur, 0))

  return {
    totalNetWorth: round2(totalAssets - totalLiabilities),
    totalLiabilities,
    totalMonthlyPayment: liabilities.reduce((sum, a) => sum + (a.debt?.monthlyPayment ?? 0), 0),
    loanBreakdown: sumBreakdowns(liabilities.filter(a => a.debt).map(loanBreakdown)),
    netWorthHistory: netWorthHistory(topLevel.map(a => a.id), 12, false, accounts),
    distribution: distributable.map(a => toItem(a, distributableTotal)),
    assets: assets.map(a => toItem(a, totalAssets)),
    // A configured loan and the demo card, so demo mode exercises both liability rows
    // (issues #18, #197). Optional fields are omitted, as the backend does for nulls.
    liabilities: liabilities.map(a => {
      const owed = Math.abs(a.currentBalanceEur)
      const row = {
        accountId: a.id,
        name: a.name,
        color: a.color,
        balanceEur: owed,
        percentage: round2((owed / totalLiabilities) * 100),
        accountType: a.type,
        hasHoldings: false,
      }
      if (a.debt) {
        return {
          ...row,
          monthlyPayment: a.debt.monthlyPayment ?? undefined,
          breakdown: loanBreakdown(a),
          percentPaid: Math.round(((a.debt.borrowedAmount - owed) / a.debt.borrowedAmount) * 100),
        }
      }
      return {
        ...row,
        paymentDueAmountEur: a.paymentDueAmount ?? undefined,
        paymentDueDate: a.paymentDueDate ?? undefined,
      }
    }),
    goalSummaries: mockGoals,
  }
}
