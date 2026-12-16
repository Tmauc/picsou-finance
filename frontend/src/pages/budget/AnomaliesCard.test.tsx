import '@testing-library/jest-dom/vitest'
import { fireEvent, render, screen } from '@testing-library/react'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { BudgetAnomaly, Transaction } from '@/types/api'
import { AnomaliesCard } from './AnomaliesCard'

const state = vi.hoisted(() => ({ anomalies: [] as BudgetAnomaly[], dismiss: vi.fn() }))

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, values?: Record<string, unknown>) =>
      values ? `${key} ${Object.values(values).join(' ')}` : key,
    i18n: { resolvedLanguage: 'en', language: 'en' },
  }),
}))
vi.mock('@/components/shared/TransactionDetailSheet', () => ({
  TransactionDetailSheet: ({ transaction, open }: { transaction: Transaction | null; open: boolean }) =>
    open ? <div role="dialog">{transaction?.description}</div> : null,
}))
vi.mock('@/features/budget/hooks', () => ({
  useBudgetAnomalies: () => ({ data: state.anomalies }),
  useCategories: () => ({ data: [] }),
  useCategorize: () => ({ mutate: vi.fn() }),
  useDismissAnomaly: () => ({ mutate: state.dismiss, isPending: false }),
  useMerchantLogoUrl: () => () => null,
  usePatchTransaction: () => ({ mutateAsync: vi.fn() }),
}))

function tx(id: number, description: string): Transaction {
  return {
    id, description, date: '2026-01-10', amount: -42, type: null, category: null, nativeCurrency: 'EUR',
    isManual: false, ticker: null, name: null, quantity: null, pricePerUnit: null, fees: null,
    budgetNeutral: false, accountId: 1, accountName: 'Checking', categoryName: 'Car',
  }
}

describe('AnomaliesCard', () => {
  beforeEach(() => {
    state.dismiss.mockClear()
    state.anomalies = [
      { kind: 'DUPLICATE', fingerprint: '1-2', transaction: tx(2, 'Garage'), duplicateOf: tx(1, 'Garage') },
      { kind: 'OUTLIER', fingerprint: '3', transaction: tx(3, 'Tyres'), categoryMedian: 12 },
    ]
  })

  it('shows nothing without an anomaly', () => {
    state.anomalies = []
    const { container } = render(<AnomaliesCard />)
    expect(container).toBeEmptyDOMElement()
  })

  it('dismisses the anomaly of the row and opens its transaction', () => {
    render(<AnomaliesCard />)
    expect(screen.getByText(/outlierReason Car/)).toBeInTheDocument()
    fireEvent.click(screen.getAllByRole('button', { name: 'budget.anomalies.dismiss' })[0])
    expect(state.dismiss.mock.calls[0][0]).toEqual({ kind: 'DUPLICATE', fingerprint: '1-2' })
    fireEvent.click(screen.getAllByRole('button', { name: 'budget.anomalies.view' })[1])
    expect(screen.getByRole('dialog')).toHaveTextContent('Tyres')
  })

  it('folds a long list', () => {
    state.anomalies = Array.from({ length: 8 }, (_, i) => ({
      kind: 'OUTLIER', fingerprint: String(i), transaction: tx(i, `Row ${i}`), categoryMedian: 12,
    }))
    render(<AnomaliesCard />)
    expect(screen.getAllByRole('listitem')).toHaveLength(5)
    fireEvent.click(screen.getByRole('button', { name: 'budget.anomalies.showAll 8' }))
    expect(screen.getAllByRole('listitem')).toHaveLength(8)
  })
})
