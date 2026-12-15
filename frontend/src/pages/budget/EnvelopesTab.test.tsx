import '@testing-library/jest-dom/vitest'
import { describe, expect, it, vi } from 'vitest'
import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { MemoryRouter } from 'react-router'
import { BudgetLensContext } from '@/features/budget/lens'
import type { Budget } from '@/types/api'

const deleteMutateAsync = vi.fn()
const createMutate = vi.fn()
let budgetsData: Budget[] = [
  {
    id: 1,
    categoryId: 10,
    categoryName: 'Abonnements',
    categoryKind: 'EXPENSE',
    categoryColor: '#6366f1',
    categoryIcon: null,
    monthlyLimit: 100,
    spent: 120,
    remaining: -20,
    percent: 120,
    overBudget: true,
    rollup: false,
    scope: 'me',
    cycleStart: '2026-11-01',
    cycleEnd: '2026-11-30',
    kind: 'FLEX',
    rolloverEnabled: false,
    rolloverAmount: 0,
    effectiveLimit: 100,
    cycleProgressPercent: 40,
  },
]

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, opts?: Record<string, unknown>) =>
      opts && 'name' in opts ? `${key}:${String(opts.name)}` : key,
    i18n: { resolvedLanguage: 'fr', language: 'fr' },
  }),
}))

vi.mock('@/hooks/use-money', () => ({
  useMoney: () => ({ amount: (v: number) => `${v} EUR` }),
}))

vi.mock('@/components/shared/CurrencyDisplay', () => ({
  CurrencyDisplay: ({ value }: { value: number }) => <span>{value} EUR</span>,
}))

vi.mock('@/features/budget/hooks', () => ({
  useBudgets: () => ({ data: budgetsData, isLoading: false, isError: false, refetch: vi.fn() }),
  useCategories: () => ({
    data: [
      { id: 10, name: 'Abonnements', kind: 'EXPENSE', archived: false },
      { id: 11, name: 'Courses', kind: 'EXPENSE', archived: false },
    ],
  }),
  useCreateBudget: () => ({ mutate: createMutate, isPending: false }),
  useUpdateBudget: () => ({ mutate: vi.fn(), isPending: false }),
  useDeleteBudget: () => ({ mutateAsync: deleteMutateAsync, isPending: false }),
}))

const { EnvelopesTab } = await import('./EnvelopesTab')

function renderTab() {
  return render(
    <MemoryRouter initialEntries={['/budget/envelopes']}>
      <EnvelopesTab />
    </MemoryRouter>,
  )
}

function openActionsMenu() {
  fireEvent.pointerDown(
    screen.getByRole('button', { name: 'common.actionsFor:Abonnements' }),
    { button: 0, ctrlKey: false },
  )
}

vi.mock('@/components/budget/CategorySelect', () => ({
  CategorySelect: ({ onChange }: { onChange: (id: number) => void }) => (
    <button type="button" onClick={() => onChange(11)}>pick Courses</button>
  ),
}))

describe('EnvelopesTab', () => {
  it('creates the envelope in the scope on screen', () => {
    render(
      <MemoryRouter>
        <BudgetLensContext.Provider value={{ scope: 'joint', includeOffNetWorth: true }}>
          <EnvelopesTab />
        </BudgetLensContext.Provider>
      </MemoryRouter>,
    )
    fireEvent.click(screen.getByRole('button', { name: 'budget.envelope.add' }))
    expect(screen.getByText(/budget\.scope\.joint/)).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'pick Courses' }))
    fireEvent.change(screen.getByLabelText('budget.envelope.monthlyLimit'), { target: { value: '300' } })
    fireEvent.click(screen.getByRole('switch', { name: 'budget.envelope.rollover.label' }))
    fireEvent.click(screen.getByRole('button', { name: 'common.save' }))
    expect(createMutate).toHaveBeenCalledWith(
      { categoryId: 11, monthlyLimit: 300, scope: 'joint', kind: 'FLEX', rolloverEnabled: true },
      expect.anything(),
    )
  })

  it('follows a fixed charge by status and a flexible one against the day of the cycle', () => {
    const [flex] = budgetsData
    const fixed = { ...flex, kind: 'FIXED' as const, overBudget: false }
    budgetsData = [
      { ...flex, rolloverEnabled: true, rolloverAmount: 35.5, effectiveLimit: 135.5 },
      { ...fixed, id: 2, categoryName: 'Loyer', percent: 98 },
      { ...fixed, id: 3, categoryName: 'Assurance', percent: 0 },
      { ...fixed, id: 4, categoryName: 'Eau', percent: 130, overBudget: true },
    ]
    renderTab()
    budgetsData = [flex]

    expect(screen.getAllByRole('heading', { level: 3 }).map((h) => h.textContent)).toEqual([
      'budget.envelope.group.FIXED',
      'budget.envelope.group.FLEX',
    ])
    for (const status of ['paid', 'pending', 'overspent']) {
      expect(screen.getByText(`budget.envelope.status.${status}`)).toBeInTheDocument()
    }
    // One bar only: a fixed charge has none.
    expect(screen.getByRole('progressbar', { name: 'Abonnements' })).toBeInTheDocument()
    expect(screen.getAllByRole('progressbar')).toHaveLength(1)
    expect(screen.getByTestId('today-marker')).toHaveStyle({ left: '40%' })
    expect(screen.getByText('budget.envelope.rollover.carried')).toBeInTheDocument()
    expect(screen.getByText('135.5 EUR')).toBeInTheDocument()
  })

  it('shows no group heading while every envelope is of one kind', () => {
    renderTab()
    expect(screen.queryByRole('heading', { level: 3 })).not.toBeInTheDocument()
  })

  it('links each envelope card to category spending and exposes Edit / Delete in its actions menu', async () => {
    deleteMutateAsync.mockReset().mockResolvedValue(undefined)
    renderTab()

    // Clicking the card navigates to the category spending detail page.
    expect(screen.getByRole('link', { name: 'Abonnements' })).toHaveAttribute(
      'href',
      '/budget/spending/10',
    )

    // Edit dialog opens from the actions menu and no longer hides Delete in its footer.
    openActionsMenu()
    fireEvent.click(screen.getByRole('menuitem', { name: 'common.edit' }))
    expect(screen.getByRole('dialog')).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'common.delete' })).not.toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'common.cancel' }))

    // Delete opens the confirmation dialog and confirms via mutateAsync.
    openActionsMenu()
    fireEvent.click(screen.getByRole('menuitem', { name: 'common.delete' }))
    expect(screen.getByText('budget.envelope.deleteTitle')).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'common.delete' }))
    await waitFor(() => expect(deleteMutateAsync).toHaveBeenCalledWith(1))
  })

  it('blocks non-finite or zero envelope limits from submitting', () => {
    renderTab()
    openActionsMenu()
    fireEvent.click(screen.getByRole('menuitem', { name: 'common.edit' }))

    const input = screen.getByLabelText('budget.envelope.monthlyLimit')
    const save = screen.getByRole('button', { name: 'common.save' })

    fireEvent.change(input, { target: { value: '.' } })
    expect(save).toBeDisabled()

    fireEvent.change(input, { target: { value: '0' } })
    expect(save).toBeDisabled()

    fireEvent.change(input, { target: { value: '250,5' } })
    expect(save).toBeEnabled()
  })
})
