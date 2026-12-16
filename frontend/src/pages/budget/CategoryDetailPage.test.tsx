import '@testing-library/jest-dom/vitest'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { render, screen } from '@testing-library/react'
import { MemoryRouter, Route, Routes } from 'react-router'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { BudgetPeriodProvider } from './BudgetPeriodContext'

const hooks = vi.hoisted(() => ({
  useCategoryDetail: vi.fn(),
}))

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string) => key,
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

vi.mock('@/components/shared/TransactionsList', () => ({
  TransactionsList: () => <div data-testid="transactions-list" />,
}))

const { CategoryDetailPage } = await import('./CategoryDetailPage')

function renderPage(entry = '/budget/spending/12') {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return render(
    <QueryClientProvider client={qc}>
      <MemoryRouter initialEntries={[entry]}>
        <BudgetPeriodProvider>
          <Routes>
            <Route path="/budget/spending/:categoryId" element={<CategoryDetailPage />} />
          </Routes>
        </BudgetPeriodProvider>
      </MemoryRouter>
    </QueryClientProvider>,
  )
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
})
