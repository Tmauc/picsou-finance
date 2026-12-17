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
  'budget.flow.breakdown': 'Où part votre argent',
  'budget.flow.directCategory': 'Général',
  'budget.flow.collapseAll': 'Tout plier',
  'budget.flow.expandAll': 'Tout déplier',
  'budget.flow.collapseCategory': 'Plier {{name}}',
  'budget.flow.expandCategory': 'Déplier {{name}}',
  'budget.flow.transactionsCount': '{{count}} transactions',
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
    t: (key: string, opts?: { name?: string; count?: number }) =>
      (LABELS[key] ?? key)
        .replace('{{name}}', opts?.name ?? '')
        .replace('{{count}}', opts?.count != null ? String(opts.count) : ''),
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
  usePatchTransaction: () => ({ mutateAsync: vi.fn(), isPending: false }),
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

    expect(hooks.useCategoryDetail).toHaveBeenLastCalledWith(42, 'YTD', '2025-12-31', undefined, false)
    expect(screen.getByRole('tab', { name: 'Année' })).toHaveAttribute('aria-selected', 'true')

    fireEvent.click(screen.getByRole('link', { name: /Crédit immo/ }))

    expect(hooks.useCategoryDetail).toHaveBeenLastCalledWith(43, 'YTD', '2025-12-31', undefined, false)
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

    expect(hooks.useCategoryDetail).toHaveBeenLastCalledWith(42, 'ALL', undefined, undefined, false)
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

      expect(hooks.useCategoryDetail).toHaveBeenLastCalledWith(42, 'CUSTOM', undefined, expectedRange, false)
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

describe('SpendingPage parent category deduplication and direct-row drill', () => {
  beforeEach(() => {
    window.sessionStorage.clear()
    window.localStorage.clear()
    hooks.useCashflowFlow.mockReset()
    hooks.useSpendingByCategory.mockReset()
    hooks.useCategoryDetail.mockReset()

    setFlowData(NO_TRANSFERS_FLOW)
    hooks.useSpendingByCategory.mockReturnValue({
      data: {
        period: 'CYCLE',
        from: '2026-01-01',
        to: '2026-01-31',
        totalExpense: 270,
        categories: [
          {
            categoryId: 2,
            slug: 'courses',
            name: 'Courses',
            color: '#f59e0b',
            icon: null,
            amount: 120,
            count: 5,
            share: 120 / 270,
            parentId: null,
            parentName: null,
            parentColor: null,
          },
          {
            categoryId: 51,
            slug: null,
            name: 'Sport',
            color: '#f472b6',
            icon: null,
            amount: 60,
            count: 1,
            share: 60 / 270,
            parentId: 5,
            parentName: 'Loisirs',
            parentColor: '#ec4899',
          },
          {
            categoryId: 5,
            slug: 'loisirs',
            name: 'Loisirs',
            color: '#ec4899',
            icon: null,
            amount: 50,
            count: 3,
            share: 50 / 270,
            parentId: null,
            parentName: null,
            parentColor: null,
          },
          {
            categoryId: 50,
            slug: null,
            name: 'Cinéma',
            color: '#fbcfe8',
            icon: null,
            amount: 40,
            count: 2,
            share: 40 / 270,
            parentId: 5,
            parentName: 'Loisirs',
            parentColor: '#ec4899',
          },
        ],
      },
      isLoading: false,
      isError: false,
      refetch: vi.fn(),
    })
    hooks.useCategoryDetail.mockImplementation(
      (categoryId: number, period: CashflowPeriod, _anchor?: string, _range?: unknown, direct?: boolean) => ({
        data: {
          categoryId,
          name: categoryId === 51 ? 'Sport' : 'Loisirs',
          color: '#ec4899',
          period,
          total: direct ? -50 : -150,
          count: direct ? 3 : 6,
          from: '2026-01-01',
          to: '2026-01-31',
          children: direct
            ? []
            : [
                { categoryId: 51, name: 'Sport', color: '#f472b6', total: -60, count: 1 },
                { categoryId: 50, name: 'Cinéma', color: '#fbcfe8', total: -40, count: 2 },
              ],
          directTotal: direct ? undefined : -50,
          directCount: direct ? undefined : 3,
          transactions: [],
        },
        isLoading: false,
        isError: false,
        refetch: vi.fn(),
      }),
    )
  })

  it('renders the parent once with combined totals, a General sub-row, and drills direct vs subtree', () => {
    renderBudgetDrillApp()

    const links = screen.getAllByRole('link')
    // Order: Loisirs (group 150 €) -> Sport (60 €) -> Général (50 €) -> Cinéma (40 €) -> Courses (120 €)
    expect(links.map((el) => el.getAttribute('href'))).toEqual([
      '/budget/spending/5',
      '/budget/spending/51',
      '/budget/spending/5?direct=true',
      '/budget/spending/50',
      '/budget/spending/2',
    ])

    // "Loisirs" appears once, with combined count (6 transactions) and combined total (150 €).
    expect(screen.getAllByText('Loisirs')).toHaveLength(1)
    expect(links[0]).toHaveTextContent('6 transactions')
    expect(links[2]).toHaveTextContent('Général')
    expect(links[2]).toHaveTextContent('3 transactions')

    // Clicking "Général" opens the direct-only drill for the parent.
    fireEvent.click(links[2])
    expect(hooks.useCategoryDetail).toHaveBeenLastCalledWith(5, 'CYCLE', undefined, undefined, true)
    expect(screen.getByText('Loisirs · Général')).toBeInTheDocument()

    // Returning and clicking the parent group opens the full subtree drill (direct = false).
    fireEvent.click(screen.getByRole('link', { name: 'Retour' }))
    fireEvent.click(screen.getByRole('link', { name: /Loisirs/ }))
    expect(hooks.useCategoryDetail).toHaveBeenLastCalledWith(5, 'CYCLE', undefined, undefined, false)
  })
})

describe('SpendingPage collapsible parent categories', () => {
  beforeEach(() => {
    window.sessionStorage.clear()
    window.localStorage.clear()
    hooks.useCashflowFlow.mockReset()
    hooks.useSpendingByCategory.mockReset()
    hooks.useCategoryDetail.mockReset()
    setFlowData(NO_TRANSFERS_FLOW)
  })

  function setGroupedBreakdown() {
    hooks.useSpendingByCategory.mockReturnValue({
      data: {
        period: 'CYCLE',
        from: '2026-01-01',
        to: '2026-01-31',
        totalExpense: 500,
        categories: [
          {
            categoryId: 51,
            slug: null,
            name: 'Sport',
            color: '#f472b6',
            icon: null,
            amount: 60,
            count: 1,
            share: 60 / 500,
            parentId: 5,
            parentName: 'Loisirs',
            parentColor: '#ec4899',
          },
          {
            categoryId: 50,
            slug: null,
            name: 'Cinéma',
            color: '#fbcfe8',
            icon: null,
            amount: 40,
            count: 2,
            share: 40 / 500,
            parentId: 5,
            parentName: 'Loisirs',
            parentColor: '#ec4899',
          },
          {
            categoryId: 61,
            slug: null,
            name: 'Loyer',
            color: '#818cf8',
            icon: null,
            amount: 300,
            count: 1,
            share: 300 / 500,
            parentId: 6,
            parentName: 'Logement',
            parentColor: '#6366f1',
          },
          {
            categoryId: 2,
            slug: 'courses',
            name: 'Courses',
            color: '#f59e0b',
            icon: null,
            amount: 100,
            count: 4,
            share: 100 / 500,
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
  }

  it('hides collapse controls when no parent category has sub-categories', () => {
    hooks.useSpendingByCategory.mockReturnValue({
      data: {
        period: 'CYCLE',
        from: '2026-01-01',
        to: '2026-01-31',
        totalExpense: 100,
        categories: [
          {
            categoryId: 2,
            slug: 'courses',
            name: 'Courses',
            color: '#f59e0b',
            icon: null,
            amount: 100,
            count: 4,
            share: 1,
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

    renderPage()
    expect(screen.queryByRole('button', { name: 'Tout plier' })).not.toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'Tout déplier' })).not.toBeInTheDocument()
    expect(screen.queryByRole('button', { name: /Plier / })).not.toBeInTheDocument()
  })

  it('toggles an individual parent without navigating and preserves row drill-down', () => {
    setGroupedBreakdown()
    hooks.useCategoryDetail.mockReturnValue({
      data: {
        categoryId: 5,
        name: 'Loisirs',
        color: '#ec4899',
        period: 'CYCLE',
        total: -100,
        count: 3,
        from: '2026-01-01',
        to: '2026-01-31',
        children: [],
        transactions: [],
      },
      isLoading: false,
      isError: false,
      refetch: vi.fn(),
    })

    renderBudgetDrillApp()

    expect(screen.getByText('Sport')).toBeInTheDocument()
    expect(screen.getByText('Cinéma')).toBeInTheDocument()
    expect(screen.getByText('Loyer')).toBeInTheDocument()

    const collapseLoisirs = screen.getByRole('button', { name: 'Plier Loisirs' })
    expect(collapseLoisirs).toHaveAttribute('aria-expanded', 'true')
    fireEvent.click(collapseLoisirs)

    // Loisirs sub-categories are hidden, Logement stays expanded, and we did not navigate away.
    expect(screen.queryByText('Sport')).not.toBeInTheDocument()
    expect(screen.queryByText('Cinéma')).not.toBeInTheDocument()
    expect(screen.getByText('Loyer')).toBeInTheDocument()
    expect(hooks.useCategoryDetail).not.toHaveBeenCalled()

    const expandLoisirs = screen.getByRole('button', { name: 'Déplier Loisirs' })
    expect(expandLoisirs).toHaveAttribute('aria-expanded', 'false')

    // Clicking the parent row link still opens the category detail page even when collapsed.
    fireEvent.click(screen.getByRole('link', { name: /Loisirs/ }))
    expect(hooks.useCategoryDetail).toHaveBeenCalledWith(5, 'CYCLE', undefined, undefined, false)
  })

  it('supports Collapse all / Expand all and persists collapsed IDs in localStorage across reload', () => {
    setGroupedBreakdown()

    const { unmount } = renderPage()

    fireEvent.click(screen.getByRole('button', { name: 'Tout plier' }))
    expect(screen.queryByText('Sport')).not.toBeInTheDocument()
    expect(screen.queryByText('Cinéma')).not.toBeInTheDocument()
    expect(screen.queryByText('Loyer')).not.toBeInTheDocument()
    expect(screen.getByText('Courses')).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Tout déplier' })).toBeInTheDocument()
    expect(window.localStorage.getItem('picsou.spending.collapsedCategories')).toBe('[5,6]')

    // Simulate reload: collapsed state survives remount.
    unmount()
    renderPage()
    expect(screen.queryByText('Sport')).not.toBeInTheDocument()
    expect(screen.queryByText('Loyer')).not.toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Tout déplier' })).toBeInTheDocument()

    fireEvent.click(screen.getByRole('button', { name: 'Tout déplier' }))
    expect(screen.getByText('Sport')).toBeInTheDocument()
    expect(screen.getByText('Loyer')).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Tout plier' })).toBeInTheDocument()
    expect(window.localStorage.getItem('picsou.spending.collapsedCategories')).toBe('[]')
  })

  it('falls back gracefully when localStorage holds invalid JSON or throws', () => {
    setGroupedBreakdown()
    window.localStorage.setItem('picsou.spending.collapsedCategories', '{not-valid-json')

    renderPage()
    expect(screen.getByText('Sport')).toBeInTheDocument()
    expect(screen.getByText('Loyer')).toBeInTheDocument()
  })
})
