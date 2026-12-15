import '@testing-library/jest-dom/vitest'
import { fireEvent, render, screen, within } from '@testing-library/react'
import { MemoryRouter } from 'react-router'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { useBudgetLens } from '@/features/budget/lens'
import { clearStoredAmounts } from '@/features/budget/stored-amount'
import type { CoupleBalance } from '@/types/api'
import { CoupleBalancePage } from './CoupleBalancePage'
import { splitNeed } from './couple-split'

const state = vi.hoisted(() => ({ data: undefined as unknown, isLoading: false, isError: false, refetch: vi.fn() }))

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, options?: { value?: unknown; count?: number; amount?: string }) =>
      options ? `${key}:${options.amount ?? options.value ?? options.count ?? ''}` : key,
    i18n: { resolvedLanguage: 'en', language: 'en' },
  }),
}))
vi.mock('@/features/budget/hooks', () => ({ useCoupleBalance: () => state }))
vi.mock('./CashflowForecastCard', () => ({
  CashflowForecastCard: () => <p>forecast of {useBudgetLens().scope}</p>,
}))
vi.mock('@/components/shared/CurrencyDisplay', () => ({
  CurrencyDisplay: ({ value }: { value: number }) => <span>{value.toFixed(2)}</span>,
}))

const balance: CoupleBalance = {
  jointAccounts: [{ id: 1, name: 'Joint', balance: 1000, sharePercent: 50 }],
  jointBalance: 1000,
  windows: [
    { months: 3, monthsCovered: 3, burnRate: 800, everydayRate: 400, monthlyNeed: 500, equalContribution: 250, monthlyFunding: 414.99, monthlyDelta: -85.01, runwayMonths: 1.3, categories: [{ categoryId: 2, name: 'Food', color: '#22c55e', monthlyAmount: 640 }, { monthlyAmount: 160 }], tricountMonthsCovered: 2, tricountMonthlyAvg: 95, tricountCategories: [{ categoryId: 3, name: 'Trips', color: '#0ea5e9', monthlyAmount: 91 }], combinedCategories: [{ categoryId: 2, name: 'Food', color: '#22c55e', monthlyAmount: 655 }] },
    { months: 6, monthsCovered: 4, burnRate: 700, everydayRate: 420, monthlyNeed: 520, equalContribution: 260, monthlyFunding: 640, monthlyDelta: 120, categories: [], tricountMonthsCovered: 2, tricountMonthlyAvg: 47.5, tricountCategories: [], combinedCategories: [] },
  ],
  monthlyProvision: 100,
  provisions: [{ seriesId: 5, label: 'Tax', cadence: 'YEARLY', amount: 1200, monthlyAmount: 100 }],
  monthlyIncome: 3000,
  incomeMonthsCovered: 6,
  tricounts: [
    { connectionId: 7, title: 'Home', balance: -19.25, needsReview: 2, lastSyncedAt: '2026-01-15T10:00:00Z' },
    { connectionId: 8, title: 'Trip', balance: 0, needsReview: 0 },
  ],
}

function renderPage() {
  return render(<MemoryRouter><CoupleBalancePage /></MemoryRouter>)
}

it('forecasts the joint accounts, whatever the selector says', () => {
  Object.assign(state, { data: balance, isLoading: false, isError: false })
  renderPage()
  expect(screen.getByText('forecast of joint')).toBeInTheDocument()
})

describe('splitNeed', () => {
  it('halves the need, and gives the odd cent to one side only', () => {
    const split = splitNeed(100.01, 'equal', 0, 0)!
    expect(split.me.amount + split.partner.amount).toBeCloseTo(100.01, 10)
    expect(split.me.percent).toBe(50)
  })

  it('follows the incomes, and waits for both', () => {
    expect(splitNeed(500, 'prorata', 3000, 2000)).toEqual({
      me: { percent: 60, amount: 300 },
      partner: { percent: 40, amount: 200 },
    })
    expect(splitNeed(500, 'prorata', 3000, NaN)).toBeNull()
  })
})

describe('CoupleBalancePage', () => {
  beforeEach(() => {
    localStorage.clear()
    state.data = balance
    state.isError = false
  })

  it('shows the joint figures of the selected window', () => {
    renderPage()
    expect(screen.getByText('800.00')).toBeInTheDocument()
    expect(screen.getByText('budget.couple.months:1.3')).toBeInTheDocument()
    fireEvent.mouseDown(screen.getByRole('tab', { name: 'budget.couple.source.joint' }))
    expect(screen.getByText('budget.flow.node.uncategorized')).toBeInTheDocument()
    fireEvent.mouseDown(screen.getByRole('tab', { name: 'budget.couple.months:6' }))
    expect(screen.getByText('700.00')).toBeInTheDocument()
    expect(screen.getByText('budget.couple.runwayNone')).toBeInTheDocument()
  })

  it('drops the spread charges from the contribution when asked', () => {
    renderPage()
    expect(screen.getAllByText('250.00')).toHaveLength(2)
    fireEvent.click(screen.getByRole('switch'))
    expect(screen.getAllByText('200.00')).toHaveLength(2)
  })

  it('prefills the member income, keeps the partner one on the device and forgets it at sign-out', () => {
    const first = renderPage()
    fireEvent.mouseDown(screen.getByRole('tab', { name: 'budget.couple.prorata' }))
    expect(screen.getByLabelText('budget.couple.myIncome')).toHaveValue('3000')
    expect(screen.getByText('budget.couple.incomesMissing')).toBeInTheDocument()
    fireEvent.change(screen.getByLabelText('budget.couple.partnerIncome'), { target: { value: '2000' } })
    expect(screen.getByText('300.00')).toBeInTheDocument()
    first.unmount()

    renderPage()
    fireEvent.mouseDown(screen.getByRole('tab', { name: 'budget.couple.prorata' }))
    expect(screen.getByLabelText('budget.couple.partnerIncome')).toHaveValue('2000')
    clearStoredAmounts()
    expect(localStorage).toHaveLength(0)
  })

  it('weighs what comes in against the need, and says what each should add', () => {
    const page = renderPage()
    expect(screen.getByText('414.99')).toBeInTheDocument()
    expect(screen.getByText('budget.couple.deficit')).toBeInTheDocument()
    expect(screen.getByText('-85.01')).toBeInTheDocument()
    // Rounded up to the cent: two halves must cover the gap.
    expect(screen.getByText(/budget\.couple\.topUp:.*42\.51/)).toBeInTheDocument()
    page.unmount()

    state.data = { ...balance, windows: [balance.windows[1]] }
    const richer = renderPage()
    expect(screen.getByText('budget.couple.surplus')).toBeInTheDocument()
    expect(screen.queryByText(/budget\.couple\.topUp/)).not.toBeInTheDocument()
    richer.unmount()

    state.data = { ...balance, windows: [{ ...balance.windows[0], monthsCovered: 0, monthlyFunding: 0, monthlyDelta: -100 }] }
    renderPage()
    expect(screen.getByText('budget.couple.fundingNoHistory')).toBeInTheDocument()
    expect(screen.queryByText('budget.couple.deficit')).not.toBeInTheDocument()
  })

  it('says who owes whom on each Tricount and links to its tab', () => {
    renderPage()
    expect(screen.getByText('budget.couple.youOwe')).toBeInTheDocument()
    expect(screen.getByText('19.25')).toBeInTheDocument()
    expect(screen.getByText('budget.couple.toReview:2')).toBeInTheDocument()
    expect(screen.getByText('budget.couple.settled')).toBeInTheDocument()
    expect(screen.getByRole('link', { name: 'budget.couple.openTricount' })).toHaveAttribute('href', '/sync?tab=tricount')
  })

  it('switches the shared spending between the couple, the joint account and the Tricounts', () => {
    const page = renderPage()
    const card = within(screen.getByText('budget.couple.categories').closest<HTMLElement>('[data-slot=card]')!)
    expect(card.getByRole('tab', { name: 'budget.couple.source.all' })).toHaveAttribute('aria-selected', 'true')
    expect(card.getByText('655.00')).toBeInTheDocument()
    fireEvent.mouseDown(card.getByRole('tab', { name: 'budget.couple.source.joint' }))
    expect(card.getByText('640.00')).toBeInTheDocument()
    fireEvent.mouseDown(card.getByRole('tab', { name: 'budget.couple.source.tricount' }))
    expect(card.getByText('91.00')).toBeInTheDocument()
    // The contributions still follow the joint account alone.
    expect(screen.getAllByText('250.00')).toHaveLength(2)
    page.unmount()

    state.data = { ...balance, tricounts: [] }
    renderPage()
    expect(screen.queryByRole('tab', { name: 'budget.couple.source.all' })).not.toBeInTheDocument()
    expect(screen.getByText('640.00')).toBeInTheDocument()
    expect(screen.queryByText('95.00')).not.toBeInTheDocument()
  })

  it('averages the Tricounts over the chosen window, without a joint account too', () => {
    state.data = { ...balance, jointAccounts: [] }
    renderPage()
    expect(screen.getByText('95.00')).toBeInTheDocument()
    expect(screen.getByText('budget.couple.averagedOver:2')).toBeInTheDocument()
    expect(screen.getByText('Trips')).toBeInTheDocument()
    fireEvent.mouseDown(screen.getByRole('tab', { name: 'budget.couple.months:6' }))
    expect(screen.getByText('47.50')).toBeInTheDocument()
  })

  it('explains the empty page without a joint account, and offers a retry on error', () => {
    state.data = { ...balance, jointAccounts: [] }
    const page = renderPage()
    expect(screen.getByText(/budget\.couple\.noJointAccount/)).toBeInTheDocument()
    expect(screen.getByRole('link', { name: 'budget.couple.openAccounts' })).toHaveAttribute('href', '/accounts')
    expect(screen.queryByText('800.00')).not.toBeInTheDocument()
    expect(screen.getByText('Home')).toBeInTheDocument()
    page.unmount()
    state.isError = true
    renderPage()
    expect(screen.getByText('budget.couple.error')).toBeInTheDocument()
  })
})
