import '@testing-library/jest-dom/vitest'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { fireEvent, render, screen } from '@testing-library/react'
import { MemoryRouter, Route, Routes, useLocation } from 'react-router'
import { beforeAll, beforeEach, describe, expect, it, vi } from 'vitest'
import type { CashflowFlowResponse, CashflowPeriod } from '@/types/api'
import { useAppStore } from '@/stores/app-store'
import { BudgetPeriodProvider } from './BudgetPeriodContext'
import { BudgetToolbar } from './BudgetToolbar'

const LABELS: Record<string, string> = {
  'budget.flow.diagram': 'Flux du cycle',
  'budget.flow.includeTransfers': 'Épargne et virements',
  'budget.flow.empty': 'Aucun flux à afficher sur cette période.',
  'budget.flow.inflows': 'Entrées',
  'budget.flow.outflows': 'Répartition du revenu',
  'budget.flow.node.savingsAccount': 'Épargne · {{name}}',
  'budget.flow.node.investmentAccount': 'Investissement · {{name}}',
  'budget.flow.node.withdrawalAccount': 'Retrait · {{name}}',
  'budget.flow.node.unspent': 'Non dépensé',
  'budget.flow.node.addedToBalance': 'Ajouté au solde',
  'budget.flow.node.addedToBalanceHint': 'Inclut les liquidités issues de retraits ou virements.',
  'budget.flow.node.shortfall': 'Pris sur le solde',
  'budget.period.cycle': 'Cycle',
  'budget.period.ytd': 'Année',
  'budget.period.all': 'Tout',
  'budget.period.allTooltip': 'Depuis toujours',
  'budget.period.custom': 'Perso',
  'budget.period.customTooltip': 'Période personnalisée',
  'transactions.filterFrom': 'Du',
  'transactions.filterTo': 'Au',
  'common.back': 'Retour',
}

const hooks = vi.hoisted(() => ({
  useCashflowFlow: vi.fn(),
  useSpendingByCategory: vi.fn(),
  useCategoryDetail: vi.fn(),
  refetchFlow: vi.fn(),
}))

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, opts?: { name?: string }) =>
      (LABELS[key] ?? key).replace('{{name}}', opts?.name ?? ''),
    i18n: { resolvedLanguage: 'fr', language: 'fr' },
  }),
}))

vi.mock('@/features/budget/hooks', () => ({
  useCashflow: () => ({ data: undefined }),
  useCashflowFlow: hooks.useCashflowFlow,
  useSpendingByCategory: hooks.useSpendingByCategory,
  useCategoryDetail: hooks.useCategoryDetail,
  useCategories: () => ({ data: [] }),
  useCategorize: () => ({ mutate: vi.fn(), isPending: false }),
  useUpdateTransactionShare: () => ({ mutateAsync: vi.fn(), isPending: false }),
  useMerchantLogoUrl: () => () => null,
}))

vi.mock('@/components/shared/TransactionsList', () => ({
  TransactionsList: () => <div data-testid="transactions-list" />,
}))

vi.mock('./PeriodNavigator', () => ({
  PeriodNavigator: ({
    period,
    onAnchorChange,
  }: {
    period: CashflowPeriod
    onAnchorChange: (anchorIso: string) => void
  }) =>
    period === 'ALL' || period === 'CUSTOM' ? null : (
      <div data-testid="period-navigator">
        <button
          type="button"
          onClick={() => onAnchorChange(period === 'YTD' ? '2025-12-31' : '2025-04-01')}
        >
          select-past-anchor
        </button>
      </div>
    ),
}))

beforeAll(() => {
  Object.defineProperty(window, 'matchMedia', {
    configurable: true,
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

vi.stubGlobal(
  'ResizeObserver',
  class {
    private readonly report: ResizeObserverCallback
    constructor(report: ResizeObserverCallback) {
      this.report = report
    }
    observe() {
      this.report([{ contentRect: { width: 960 } } as ResizeObserverEntry], this as never)
    }
    disconnect() {}
  },
)

const { SpendingPage } = await import('./SpendingPage')
const { CategoryDetailPage } = await import('./CategoryDetailPage')

function renderPage() {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return render(
    <QueryClientProvider client={qc}>
      <MemoryRouter initialEntries={['/budget/spending']}>
        <BudgetPeriodProvider>
          <SpendingPage />
        </BudgetPeriodProvider>
      </MemoryRouter>
    </QueryClientProvider>,
  )
}

function setFlowData(data: CashflowFlowResponse) {
  hooks.useCashflowFlow.mockReturnValue({
    data,
    isLoading: false,
    isError: false,
    refetch: hooks.refetchFlow,
  })
}

const MULTI_LIVRET_FLOW: CashflowFlowResponse = {
  period: 'CYCLE',
  from: '2026-01-01',
  to: '2026-01-31',
  income: 2400,
  expense: 2550.25,
  net: -150.25,
  saved: 800,
  withdrawn: 1500,
  transferredOut: 0,
  transferredIn: 0,
  nodes: [
    { key: 'cat:1', label: 'Salaire', color: '#10b981', type: 'INCOME' },
    { key: 'acct:10', label: 'LDDS', color: '#f59e0b', type: 'WITHDRAWAL', assetClass: 'SAVINGS' },
    { key: '__hub__', label: null, color: null, type: 'HUB' },
    { key: 'cat:2', label: 'Logement', color: '#6366f1', type: 'EXPENSE' },
    { key: 'acct:11', label: 'LEP', color: '#22c55e', type: 'SAVINGS', assetClass: 'SAVINGS' },
    { key: '__unspent__', label: null, color: null, type: 'UNSPENT' },
  ],
  links: [
    { source: 0, target: 2, value: 2400 },
    { source: 1, target: 2, value: 1500 },
    { source: 2, target: 3, value: 2550.25 },
    { source: 2, target: 4, value: 800 },
    { source: 2, target: 5, value: 549.75 },
  ],
}

const NO_TRANSFERS_FLOW: CashflowFlowResponse = {
  period: 'CYCLE',
  from: '2026-01-01',
  to: '2026-01-31',
  income: 2000,
  expense: 1500,
  net: 500,
  saved: 0,
  withdrawn: 0,
  transferredOut: 0,
  transferredIn: 0,
  nodes: [
    { key: 'cat:1', label: 'Salaire', color: '#10b981', type: 'INCOME' },
    { key: '__hub__', label: null, color: null, type: 'HUB' },
    { key: 'cat:2', label: 'Logement', color: '#6366f1', type: 'EXPENSE' },
    { key: '__unspent__', label: null, color: null, type: 'UNSPENT' },
  ],
  links: [
    { source: 0, target: 1, value: 2000 },
    { source: 1, target: 2, value: 1500 },
    { source: 1, target: 3, value: 500 },
  ],
}

const TRANSFERS_ONLY_FLOW: CashflowFlowResponse = {
  period: 'CYCLE',
  from: '2026-01-01',
  to: '2026-01-31',
  income: 0,
  expense: 0,
  net: 0,
  saved: 1000,
  withdrawn: 1000,
  transferredOut: 0,
  transferredIn: 0,
  nodes: [
    { key: 'acct:10', label: 'LDDS', color: '#f59e0b', type: 'WITHDRAWAL', assetClass: 'SAVINGS' },
    { key: '__hub__', label: null, color: null, type: 'HUB' },
    { key: 'acct:11', label: 'LEP', color: '#22c55e', type: 'SAVINGS', assetClass: 'SAVINGS' },
  ],
  links: [
    { source: 0, target: 1, value: 1000 },
    { source: 1, target: 2, value: 1000 },
  ],
}

describe('SpendingPage savings and transfers toggle', () => {
  beforeEach(() => {
    window.sessionStorage.clear()
    hooks.useCashflowFlow.mockReset()
    hooks.refetchFlow.mockReset()
    hooks.useSpendingByCategory.mockReturnValue({
      data: { period: 'CYCLE', from: '2026-01-01', to: '2026-01-31', totalExpense: 0, categories: [] },
      isLoading: false,
      isError: false,
      refetch: vi.fn(),
    })
  })

  it('hides the switch when the period has no savings or transfer movements', () => {
    setFlowData(NO_TRANSFERS_FLOW)
    renderPage()

    expect(screen.queryByRole('switch', { name: 'Épargne et virements' })).not.toBeInTheDocument()
  })

  it('toggles between the full flow and budget-only projection without refetching', () => {
    setFlowData(MULTI_LIVRET_FLOW)
    const { container } = renderPage()

    const toggle = screen.getByRole('switch', { name: 'Épargne et virements' })
    expect(toggle).toHaveAttribute('aria-checked', 'true')
    expect(container.querySelector('.sr-only table')?.textContent).toContain('Ajouté au solde')
    expect(container.querySelector('.sr-only table')?.textContent).toContain('Retrait · LDDS')
    expect(container.querySelector('.sr-only table')?.textContent).toContain('Épargne · LEP')

    fireEvent.click(toggle)

    expect(toggle).toHaveAttribute('aria-checked', 'false')
    const tableText = container.querySelector('.sr-only table')?.textContent ?? ''
    expect(tableText).toContain('Pris sur le solde')
    expect(tableText).not.toContain('Ajouté au solde')
    expect(tableText).not.toContain('Retrait · LDDS')
    expect(tableText).not.toContain('Épargne · LEP')

    // Client-side projection only: no refetch and query parameters stay untouched.
    expect(hooks.refetchFlow).not.toHaveBeenCalled()
    for (const call of hooks.useCashflowFlow.mock.calls) {
      expect(call).toEqual(['CYCLE', undefined, undefined])
    }
  })

  it('keeps the switch visible on a transfers-only period so the user can turn it back on', () => {
    setFlowData(TRANSFERS_ONLY_FLOW)
    const { container } = renderPage()

    const toggle = screen.getByRole('switch', { name: 'Épargne et virements' })
    expect(toggle).toHaveAttribute('aria-checked', 'true')
    expect(container.querySelector('svg')).not.toBeNull()

    fireEvent.click(toggle)

    expect(toggle).toHaveAttribute('aria-checked', 'false')
    expect(screen.getByText('Aucun flux à afficher sur cette période.')).toBeInTheDocument()
    expect(screen.getByRole('switch', { name: 'Épargne et virements' })).toBeInTheDocument()

    fireEvent.click(toggle)

    expect(toggle).toHaveAttribute('aria-checked', 'true')
    expect(screen.queryByText('Aucun flux à afficher sur cette période.')).not.toBeInTheDocument()
    expect(container.querySelector('svg')).not.toBeNull()
  })
})

/** Mirrors BudgetLayout's keyed remount wrapper around `<Outlet />`. */
function KeyedBudgetRoutes() {
  const location = useLocation()
  return (
    <div key={location.pathname}>
      <Routes>
        <Route path="/budget/spending" element={<SpendingPage />} />
        <Route path="/budget/spending/:categoryId" element={<CategoryDetailPage />} />
      </Routes>
    </div>
  )
}

function renderBudgetDrillApp() {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return render(
    <QueryClientProvider client={qc}>
      <MemoryRouter initialEntries={['/budget/spending']}>
        <BudgetPeriodProvider>
          <BudgetToolbar periodic />
          <KeyedBudgetRoutes />
        </BudgetPeriodProvider>
      </MemoryRouter>
    </QueryClientProvider>,
  )
}

function selectPeriodTab(name: string) {
  const tab = screen.getByRole('tab', { name })
  fireEvent.mouseDown(tab, { button: 0, ctrlKey: false })
  fireEvent.click(tab)
}

describe('SpendingPage period filter preservation on category drill-down', () => {
  beforeEach(() => {
    window.sessionStorage.clear()
    hooks.useCashflowFlow.mockReset()
    hooks.useSpendingByCategory.mockReset()
    hooks.useCategoryDetail.mockReset()

    setFlowData(NO_TRANSFERS_FLOW)
    hooks.useSpendingByCategory.mockReturnValue({
      data: {
        period: 'CYCLE',
        from: '2026-01-01',
        to: '2026-01-31',
        totalExpense: 1500,
        categories: [
          {
            categoryId: 42,
            slug: 'credit',
            name: 'Crédit',
            color: '#6366f1',
            icon: null,
            amount: 900,
            count: 3,
            share: 0.6,
            parentId: null,
            parentName: null,
            parentColor: null,
          },
        ],
      },
      isLoading: false,
      isError: false,
      refetch: vi.fn(),
    })
    hooks.useCategoryDetail.mockImplementation((categoryId: number, period: CashflowPeriod) => ({
      data: {
        categoryId,
        name: categoryId === 43 ? 'Crédit immo' : 'Crédit',
        color: '#6366f1',
        period,
        total: 900,
        count: 3,
        from: '2025-01-01',
        to: '2025-12-31',
        children:
          categoryId === 42
            ? [{ categoryId: 43, name: 'Crédit immo', color: '#818cf8', total: 900, count: 3 }]
            : [],
        transactions: [],
      },
      isLoading: false,
      isError: false,
      refetch: vi.fn(),
    }))
  })

  it('preserves YTD (Année) and its selected year anchor across category, subcategory, and back navigation', () => {
    renderBudgetDrillApp()

    selectPeriodTab('Année')
    fireEvent.click(screen.getByRole('button', { name: 'select-past-anchor' }))
    expect(hooks.useSpendingByCategory).toHaveBeenLastCalledWith('YTD', '2025-12-31', undefined)

    fireEvent.click(screen.getByRole('link', { name: /Crédit/ }))

    expect(hooks.useCategoryDetail).toHaveBeenLastCalledWith(42, 'YTD', '2025-12-31', undefined)
    expect(screen.getByRole('tab', { name: 'Année' })).toHaveAttribute('aria-selected', 'true')

    fireEvent.click(screen.getByRole('link', { name: /Crédit immo/ }))

    expect(hooks.useCategoryDetail).toHaveBeenLastCalledWith(43, 'YTD', '2025-12-31', undefined)
    expect(screen.getByRole('tab', { name: 'Année' })).toHaveAttribute('aria-selected', 'true')

    fireEvent.click(screen.getByRole('link', { name: 'Retour' }))

    expect(hooks.useCashflowFlow).toHaveBeenLastCalledWith('YTD', '2025-12-31', undefined)
    expect(hooks.useSpendingByCategory).toHaveBeenLastCalledWith('YTD', '2025-12-31', undefined)
    expect(screen.getByRole('tab', { name: 'Année' })).toHaveAttribute('aria-selected', 'true')
  })

  it('preserves ALL (Tout) when clicking a category and returning', () => {
    renderBudgetDrillApp()

    selectPeriodTab('Tout')
    expect(hooks.useSpendingByCategory).toHaveBeenLastCalledWith('ALL', undefined, undefined)

    fireEvent.click(screen.getByRole('link', { name: /Crédit/ }))

    expect(hooks.useCategoryDetail).toHaveBeenLastCalledWith(42, 'ALL', undefined, undefined)
    expect(screen.getByRole('tab', { name: 'Tout' })).toHaveAttribute('aria-selected', 'true')

    fireEvent.click(screen.getByRole('link', { name: 'Retour' }))

    expect(hooks.useCashflowFlow).toHaveBeenLastCalledWith('ALL', undefined, undefined)
    expect(hooks.useSpendingByCategory).toHaveBeenLastCalledWith('ALL', undefined, undefined)
    expect(screen.getByRole('tab', { name: 'Tout' })).toHaveAttribute('aria-selected', 'true')
  })

  it('preserves CUSTOM date range (from/to) when clicking a category and returning', () => {
    const prevFormat = useAppStore.getState().dateFormat
    useAppStore.getState().setDateFormat('iso')
    try {
      renderBudgetDrillApp()

      selectPeriodTab('Perso')
      fireEvent.change(screen.getByLabelText('Du'), { target: { value: '01-03-2025' } })
      fireEvent.change(screen.getByLabelText('Au'), { target: { value: '30-09-2025' } })

      const expectedRange = { from: '2025-03-01', to: '2025-09-30' }
      expect(hooks.useSpendingByCategory).toHaveBeenLastCalledWith('CUSTOM', undefined, expectedRange)

      fireEvent.click(screen.getByRole('link', { name: /Crédit/ }))

      expect(hooks.useCategoryDetail).toHaveBeenLastCalledWith(42, 'CUSTOM', undefined, expectedRange)
      expect(screen.getByRole('tab', { name: 'Perso' })).toHaveAttribute('aria-selected', 'true')
      expect(screen.getByLabelText('Du')).toHaveValue('01-03-2025')
      expect(screen.getByLabelText('Au')).toHaveValue('30-09-2025')

      fireEvent.click(screen.getByRole('link', { name: 'Retour' }))

      expect(hooks.useCashflowFlow).toHaveBeenLastCalledWith('CUSTOM', undefined, expectedRange)
      expect(hooks.useSpendingByCategory).toHaveBeenLastCalledWith('CUSTOM', undefined, expectedRange)
      expect(screen.getByRole('tab', { name: 'Perso' })).toHaveAttribute('aria-selected', 'true')
      expect(screen.getByLabelText('Du')).toHaveValue('01-03-2025')
      expect(screen.getByLabelText('Au')).toHaveValue('30-09-2025')
    } finally {
      useAppStore.getState().setDateFormat(prevFormat)
    }
  })
})
