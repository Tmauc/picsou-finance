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
  TransactionDetailSheet: ({
    transaction,
    open,
    onClose,
  }: {
    transaction: Transaction | null
    open: boolean
    onClose: () => void
  }) =>
    open ? (
      <div role="dialog" data-testid="tx-detail-sheet">
        <span>{transaction?.description}</span>
        <button type="button" onClick={onClose}>close-sheet</button>
      </div>
    ) : null,
}))
vi.mock('@/features/budget/hooks', () => ({
  useBudgetAnomalies: () => ({ data: state.anomalies }),
  useCategories: () => ({ data: [] }),
  useCategorize: () => ({ mutate: vi.fn() }),
  useDismissAnomaly: () => ({ mutate: state.dismiss, isPending: false }),
  useMerchantLogoUrl: () => () => null,
  usePatchTransaction: () => ({ mutateAsync: vi.fn() }),
}))

function tx(id: number, description: string, overrides: Partial<Transaction> = {}): Transaction {
  return {
    id,
    description,
    date: '2026-01-10',
    amount: -42,
    type: null,
    category: null,
    nativeCurrency: 'EUR',
    isManual: false,
    ticker: null,
    name: null,
    quantity: null,
    pricePerUnit: null,
    fees: null,
    budgetNeutral: false,
    accountId: 1,
    accountName: 'Checking',
    categoryName: 'Car',
    ...overrides,
  }
}

describe('AnomaliesCard', () => {
  beforeEach(() => {
    state.dismiss.mockClear()
    const earlier = tx(1, 'PAIEMENT CB 0112 APPLE.COM/BILL', {
      merchantLabel: 'Apple',
      date: '2026-12-01',
      amount: -14.99,
    })
    const recent = tx(2, 'CARTE XXXX PAYWEB APPLE.COM/BILL', {
      merchantLabel: 'Apple',
      date: '2026-12-02',
      amount: -15,
    })
    state.anomalies = [
      {
        kind: 'DUPLICATE',
        fingerprint: '1-2',
        transaction: recent,
        duplicateOf: earlier,
        duplicateTransaction: earlier,
      },
      { kind: 'OUTLIER', fingerprint: '3', transaction: tx(3, 'Tyres'), categoryMedian: 12 },
    ]
  })

  it('shows nothing without an anomaly', () => {
    state.anomalies = []
    const { container } = render(<AnomaliesCard />)
    expect(container).toBeEmptyDOMElement()
  })

  it('shows twin label, amount and date directly in the duplicate reason', () => {
    render(<AnomaliesCard />)
    const reason = screen.getByText(/duplicateReasonWithTwin/)
    expect(reason).toHaveTextContent('Apple')
    expect(reason).toHaveTextContent(/14[.,]99/)
    expect(reason).toHaveTextContent(/2026/)
  })

  it('dismisses the anomaly of the row and opens an outlier directly', () => {
    render(<AnomaliesCard />)
    expect(screen.getByText(/outlierReason Car/)).toBeInTheDocument()
    fireEvent.click(screen.getAllByRole('button', { name: 'budget.anomalies.dismiss' })[0])
    expect(state.dismiss.mock.calls[0][0]).toEqual({ kind: 'DUPLICATE', fingerprint: '1-2' })
    fireEvent.click(screen.getAllByRole('button', { name: 'budget.anomalies.view' })[1])
    expect(screen.getByTestId('tx-detail-sheet')).toHaveTextContent('Tyres')
  })

  it('compares both duplicate transactions side by side and opens either in one click', () => {
    render(<AnomaliesCard />)
    fireEvent.click(screen.getAllByRole('button', { name: 'budget.anomalies.view' })[0])

    // Both transactions are visible in the comparison dialog with their raw bank descriptions.
    const dialog = screen.getByRole('dialog')
    expect(dialog).toHaveTextContent('budget.anomalies.compareTitle')
    expect(dialog).toHaveTextContent('PAIEMENT CB 0112 APPLE.COM/BILL')
    expect(dialog).toHaveTextContent('CARTE XXXX PAYWEB APPLE.COM/BILL')

    // Click "Open / edit" on the earlier transaction.
    const openButtons = screen.getAllByRole('button', { name: 'budget.anomalies.openTransaction' })
    expect(openButtons).toHaveLength(2)
    fireEvent.click(openButtons[0])
    expect(screen.getByTestId('tx-detail-sheet')).toHaveTextContent('PAIEMENT CB 0112 APPLE.COM/BILL')

    // Closing the sheet returns to the comparison dialog, then open the flagged transaction.
    fireEvent.click(screen.getByRole('button', { name: 'close-sheet' }))
    const openButtonsAgain = screen.getAllByRole('button', { name: 'budget.anomalies.openTransaction' })
    fireEvent.click(openButtonsAgain[1])
    expect(screen.getByTestId('tx-detail-sheet')).toHaveTextContent('CARTE XXXX PAYWEB APPLE.COM/BILL')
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
