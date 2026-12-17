import '@testing-library/jest-dom/vitest'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { fireEvent, render, screen } from '@testing-library/react'
import { MemoryRouter, Route, Routes } from 'react-router'
import { beforeAll, beforeEach, describe, expect, it, vi } from 'vitest'
import type { BudgetScope, Transaction } from '@/types/api'
import { BudgetPeriodProvider, useBudgetPeriod } from './BudgetPeriodContext'

const hooks = vi.hoisted(() => ({
  useCategoryDetail: vi.fn(),
}))

// jsdom lacks matchMedia, which useIsMobile (TransactionDetailSheet inside TransactionsList) probes.
beforeAll(() => {
  Object.defineProperty(window, 'matchMedia', {
    writable: true,
    value: (query: string) => ({
      matches: false,
      media: query,
      onchange: null,
      addEventListener: () => {},
      removeEventListener: () => {},
      addListener: () => {},
      removeListener: () => {},
      dispatchEvent: () => false,
    }),
  })
})

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, opts?: Record<string, unknown>) =>
      opts?.amount != null ? `${key}:${String(opts.amount)}` : key,
    i18n: { resolvedLanguage: 'fr', language: 'fr' },
  }),
}))

vi.mock('@/features/budget/hooks', () => ({
  useBudgetSettings: () => ({ data: { cycleStartDay: 1 } }),
  useCategoryDetail: hooks.useCategoryDetail,
  useCategories: () => ({ data: [] }),
  useCategorize: () => ({ mutate: vi.fn(), isPending: false }),
  usePatchTransaction: () => ({ mutateAsync: vi.fn(), isPending: false }),
  useMerchantLogoUrl: () => () => null,
}))

const { CategoryDetailPage } = await import('./CategoryDetailPage')

function ScopeSwitcher() {
  const { setScope } = useBudgetPeriod()
  return (
    <div>
      {(['me', 'joint', 'household'] as BudgetScope[]).map((s) => (
        <button key={s} type="button" onClick={() => setScope(s)}>
          scope:{s}
        </button>
      ))}
    </div>
  )
}

function renderPage(entry = '/budget/spending/12', withScopeSwitcher = false) {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return render(
    <QueryClientProvider client={qc}>
      <MemoryRouter initialEntries={[entry]}>
        <BudgetPeriodProvider>
          {withScopeSwitcher && <ScopeSwitcher />}
          <Routes>
            <Route path="/budget/spending/:categoryId" element={<CategoryDetailPage />} />
          </Routes>
        </BudgetPeriodProvider>
      </MemoryRouter>
    </QueryClientProvider>,
  )
}

function makeTx(overrides: Partial<Transaction>): Transaction {
  return {
    id: 1,
    date: '2026-10-12',
    description: 'MENAGE SERVICE',
    merchantLabel: 'Ménage Service',
    amount: -90,
    type: null,
    category: 'Ménage & entretien',
    nativeCurrency: 'EUR',
    isManual: false,
    ticker: null,
    name: null,
    quantity: null,
    pricePerUnit: null,
    fees: null,
    budgetNeutral: false,
    accountId: 42,
    accountName: 'Compte Joint (CM)',
    ...overrides,
  }
}

describe('CategoryDetailPage back control', () => {
  beforeEach(() => {
    window.sessionStorage.clear()
    hooks.useCategoryDetail.mockReset()
    hooks.useCategoryDetail.mockReturnValue({
      data: {
        categoryId: 12,
        name: 'Groceries',
        color: '#0B6B4F',
        total: -240,
        count: 3,
        from: '2026-10-01',
        to: '2026-10-31',
        children: [],
        transactions: [],
      },
      isLoading: false,
      isError: false,
      refetch: vi.fn(),
    })
  })

  it('links back to /budget/spending with common.back in the loaded state', () => {
    renderPage()

    expect(screen.getByRole('link', { name: 'common.back' })).toHaveAttribute(
      'href',
      '/budget/spending',
    )
  })

  it('keeps the back link in the loading state', () => {
    hooks.useCategoryDetail.mockReturnValue({
      data: undefined,
      isLoading: true,
      isError: false,
      refetch: vi.fn(),
    })

    renderPage()

    expect(screen.getByRole('link', { name: 'common.back' })).toHaveAttribute(
      'href',
      '/budget/spending',
    )
  })

  it('keeps the back link in the error state', () => {
    hooks.useCategoryDetail.mockReturnValue({
      data: undefined,
      isLoading: false,
      isError: true,
      refetch: vi.fn(),
    })

    renderPage()

    expect(screen.getByRole('link', { name: 'common.back' })).toHaveAttribute(
      'href',
      '/budget/spending',
    )
    expect(screen.getByText('budget.detail.error')).toBeInTheDocument()
  })

  it.each(['not-a-number', '0', '-5'])('shows notFound with a back link on invalid category id %s', (badId) => {
    renderPage(`/budget/spending/${badId}`)

    expect(screen.getByRole('link', { name: 'common.back' })).toHaveAttribute(
      'href',
      '/budget/spending',
    )
    expect(screen.getByText('budget.detail.notFound')).toBeInTheDocument()
  })

  it('passes direct=true when ?direct=true is set and shows the parent · General title', () => {
    renderPage('/budget/spending/12?direct=true')

    expect(hooks.useCategoryDetail).toHaveBeenLastCalledWith(12, 'CYCLE', undefined, undefined, true)
    expect(screen.getByText('Groceries · budget.flow.directCategory')).toBeInTheDocument()
  })

  it('shows a General sub-row in the subcategories card when a parent has direct transactions', () => {
    hooks.useCategoryDetail.mockReturnValue({
      data: {
        categoryId: 5,
        name: 'Loisirs',
        color: '#ec4899',
        total: -150,
        count: 4,
        from: '2026-10-01',
        to: '2026-10-31',
        children: [{ categoryId: 51, name: 'Sport', color: '#f472b6', total: -100, count: 2 }],
        directTotal: -50,
        directCount: 2,
        transactions: [],
      },
      isLoading: false,
      isError: false,
      refetch: vi.fn(),
    })

    renderPage('/budget/spending/5')

    expect(screen.getByRole('link', { name: /Sport/ })).toHaveAttribute('href', '/budget/spending/51')
    expect(screen.getByRole('link', { name: /budget\.flow\.directCategory/ })).toHaveAttribute(
      'href',
      '/budget/spending/5?direct=true',
    )
  })

  it('shows the 50% badge, personal share, and raw amount for joint account rows in Me scope and 100% in Joint/Household scopes', () => {
    hooks.useCategoryDetail.mockReturnValue({
      data: {
        categoryId: 12,
        name: 'Ménage & entretien',
        color: '#0B6B4F',
        total: -75,
        count: 2,
        from: '2026-10-01',
        to: '2026-10-31',
        children: [],
        transactions: [
          // 50% joint account row without explicit personalSharePercent override -> -45.00 of 90.00
          makeTx({
            id: 1,
            merchantLabel: 'Aide Ménagère',
            amount: -90,
            personalSharePercent: null,
            effectiveSharePercent: 50,
          }),
          // Joint account row with explicit 30% personalSharePercent -> -30.00 of 100.00 (no double division)
          makeTx({
            id: 2,
            merchantLabel: 'Pressing',
            amount: -100,
            personalSharePercent: 30,
            effectiveSharePercent: 30,
          }),
        ],
      },
      isLoading: false,
      isError: false,
      refetch: vi.fn(),
    })

    renderPage('/budget/spending/12', true)

    // Scope "me": 50% badge + -45,00 € + raw 90,00 €, and 30% badge + -30,00 € + raw 100,00 €
    expect(screen.getByText(/50\s?%/)).toBeInTheDocument()
    expect(screen.getByText(/-.*45[.,]00/)).toBeInTheDocument()
    expect(screen.getByText(/budget\.recurring\.ofRawAmount:.*90[.,]00/)).toBeInTheDocument()
    expect(screen.getByText(/30\s?%/)).toBeInTheDocument()
    expect(screen.getByText(/-.*30[.,]00/)).toBeInTheDocument()
    expect(screen.getByText(/budget\.recurring\.ofRawAmount:.*100[.,]00/)).toBeInTheDocument()

    // Switch to "joint": full 100% amounts, no share badges, no "of raw" captions
    fireEvent.click(screen.getByRole('button', { name: 'scope:joint' }))
    expect(screen.queryByText(/50\s?%/)).not.toBeInTheDocument()
    expect(screen.queryByText(/30\s?%/)).not.toBeInTheDocument()
    expect(screen.queryByText(/budget\.recurring\.ofRawAmount/)).not.toBeInTheDocument()
    expect(screen.getByText(/-.*90[.,]00/)).toBeInTheDocument()
    expect(screen.getByText(/-.*100[.,]00/)).toBeInTheDocument()

    // Switch to "household": still full 100% amounts with no share badges
    fireEvent.click(screen.getByRole('button', { name: 'scope:household' }))
    expect(screen.queryByText(/50\s?%/)).not.toBeInTheDocument()
    expect(screen.queryByText(/30\s?%/)).not.toBeInTheDocument()
    expect(screen.queryByText(/budget\.recurring\.ofRawAmount/)).not.toBeInTheDocument()
    expect(screen.getByText(/-.*90[.,]00/)).toBeInTheDocument()
    expect(screen.getByText(/-.*100[.,]00/)).toBeInTheDocument()
  })

  it('displays a Tricount IMPORTED_CO_PAYER row as -100,00 + 50% + of 200,00 (never -50,00) in Me scope', () => {
    hooks.useCategoryDetail.mockReturnValue({
      data: {
        categoryId: 12,
        name: 'Logement',
        color: '#6366f1',
        total: -145,
        count: 2,
        from: '2026-10-01',
        to: '2026-10-31',
        children: [],
        transactions: [
          makeTx({
            id: 10,
            merchantLabel: 'Ramonage Poêle',
            amount: -100,
            personalSharePercent: null,
            sharedTotalAmount: -200,
            sharedSharePercent: 50,
          }),
          makeTx({
            id: 11,
            merchantLabel: 'Aide Ménagère',
            amount: -90,
            personalSharePercent: null,
            effectiveSharePercent: 50,
          }),
        ],
      },
      isLoading: false,
      isError: false,
      refetch: vi.fn(),
    })

    renderPage('/budget/spending/12', true)

    // Both rows show a 50% badge; co-payer shows -100,00 + of 200,00 (NEVER -50,00)
    expect(screen.getAllByText(/50\s?%/)).toHaveLength(2)
    expect(screen.getByText(/^-\s?145[.,]00/)).toBeInTheDocument()
    expect(screen.getByText(/^-\s?100[.,]00/)).toBeInTheDocument()
    expect(screen.queryByText(/50[.,]00/)).not.toBeInTheDocument()
    expect(screen.getByText(/budget\.recurring\.ofRawAmount:.*200[.,]00/)).toBeInTheDocument()
    expect(screen.getByText(/^-\s?45[.,]00/)).toBeInTheDocument()
    expect(screen.getByText(/budget\.recurring\.ofRawAmount:.*90[.,]00/)).toBeInTheDocument()

    // Switching to joint removes badges and raw captions on both rows
    fireEvent.click(screen.getByRole('button', { name: 'scope:joint' }))
    expect(screen.queryByText(/50\s?%/)).not.toBeInTheDocument()
    expect(screen.queryByText(/budget\.recurring\.ofRawAmount/)).not.toBeInTheDocument()
  })
})
