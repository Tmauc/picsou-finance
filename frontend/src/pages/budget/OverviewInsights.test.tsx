import '@testing-library/jest-dom/vitest'
import { render, screen } from '@testing-library/react'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/ui/tooltip'
import type { BudgetInsights } from '@/types/api'
import { BudgetPeriodProvider } from './BudgetPeriodContext'
import { OverviewInsights } from './OverviewInsights'

const state = vi.hoisted(() => ({ data: undefined as unknown, logos: false }))

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, options?: Record<string, unknown>) =>
      options ? `${key} ${Object.values(options).join(' ')}` : key,
    i18n: { resolvedLanguage: 'en', language: 'en' },
  }),
}))
vi.mock('@/features/budget/hooks', () => ({
  useBudgetInsights: () => ({ data: state.data }),
  useBudgetSettings: () => ({ data: { logoFetchEnabled: state.logos } }),
  useMerchantLogoUrl: () => (id?: number | null) => (id == null ? null : `/api/merchants/${id}/logo`),
}))

const insights: BudgetInsights = {
  safeToSpend: {
    liquidCheckingBalance: 1500,
    upcomingRecurringExpenses: 430,
    heldBack: 0,
    safeToSpend: 1070,
    cycleEnd: '2026-01-31',
    daysRemainingInCycle: 17,
    dailySafeToSpend: 62.94,
  },
  savings: {
    exceptionalIncome: 0,
    liquidSavingsRate: 0.8,
    hasMortgage: true,
    mortgagePrincipalAmortized: 50,
    patrimonialSavingsRate: 0.85,
  },
  topMerchants: [
    { name: 'Corner Shop', merchantBrandId: 4, visits: 2, total: 100, deltaPercent: 25 },
    { name: 'Bookstall', visits: 1, total: 90 },
  ],
}

function renderInsights(current = true) {
  return render(
    <TooltipProvider>
      <BudgetPeriodProvider><OverviewInsights current={current} /></BudgetPeriodProvider>
    </TooltipProvider>,
  )
}

describe('OverviewInsights', () => {
  beforeEach(() => {
    state.data = insights
    state.logos = false
  })

  it('shows what is left to spend, per day until the cycle ends', () => {
    renderInsights()
    expect(screen.getByText(/1,070/)).toBeInTheDocument()
    expect(screen.getByText(/budget\.insights\.perDay .*62\.94 17/)).toBeInTheDocument()
  })

  it('says which income it left out, and nothing when there is none', () => {
    const { unmount } = renderInsights()
    expect(screen.queryByText(/heldBack|exceptionalIncome/)).not.toBeInTheDocument()
    unmount()

    state.data = {
      ...insights,
      safeToSpend: { ...insights.safeToSpend, heldBack: 321 },
      savings: { ...insights.savings, exceptionalIncome: 654 },
    }
    renderInsights()
    expect(screen.getByText(/budget\.insights\.heldBack .*321/)).toBeInTheDocument()
    expect(screen.getByText(/budget\.insights\.exceptionalIncome .*654/)).toBeInTheDocument()
  })

  it('leaves the money left out of a past period', () => {
    renderInsights(false)
    expect(screen.queryByText('budget.insights.safeToSpend')).not.toBeInTheDocument()
    expect(screen.getByText('80.0%')).toBeInTheDocument()
  })

  it('caps a rate the missing income makes meaningless', () => {
    state.data = { ...insights, savings: { ...insights.savings, liquidSavingsRate: -37.4 } }
    const page = renderInsights()
    expect(screen.getByText('< -100%')).toBeInTheDocument()
    expect(screen.queryByText(/3,?740/)).not.toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'budget.insights.savingsRateLabel' })).toBeInTheDocument()
    page.unmount()
    state.data = { ...insights, savings: { ...insights.savings, liquidSavingsRate: -1 } }
    renderInsights()
    expect(screen.getByText('-100.0%')).toBeInTheDocument()
  })

  it('adds the second rate only when a loan is paid back', () => {
    const page = renderInsights()
    expect(screen.getByText(/patrimonialRate 85\.0%/)).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'budget.insights.patrimonialLabel' })).toBeInTheDocument()
    page.unmount()
    state.data = { ...insights, savings: { hasMortgage: false, mortgagePrincipalAmortized: 0 } }
    renderInsights()
    expect(screen.getByText('budget.insights.noIncome')).toBeInTheDocument()
    expect(screen.queryByRole('button')).not.toBeInTheDocument()
  })

  it('ranks the merchants, with logos only when the member allowed them', () => {
    const page = renderInsights()
    expect(screen.getByText(/vsPrevious \+25%/)).toBeInTheDocument()
    expect(screen.getAllByText(/vsPrevious/)).toHaveLength(1)
    expect(page.container.querySelector('img')).toBeNull()
    page.unmount()
    state.logos = true
    const withLogos = renderInsights()
    expect(withLogos.container.querySelector('img')).toHaveAttribute('src', '/api/merchants/4/logo')
  })

  it('stays out of the way until the figures are there', () => {
    state.data = undefined
    expect(renderInsights().container).toBeEmptyDOMElement()
  })
})
