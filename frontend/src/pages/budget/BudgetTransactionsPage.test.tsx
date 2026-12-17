import '@testing-library/jest-dom/vitest'
import { beforeAll, beforeEach, describe, it, expect, vi } from 'vitest'
import { render, screen } from '@testing-library/react'
import { MemoryRouter } from 'react-router'
import type { Transaction } from '@/types/api'
import { BudgetTransactionsPage } from './BudgetTransactionsPage'

const hooks = vi.hoisted(() => ({
  useTransactions: vi.fn(),
}))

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
    i18n: { resolvedLanguage: 'en', language: 'en' },
  }),
}))

vi.mock('@/features/budget/hooks', () => ({
  useTransactions: hooks.useTransactions,
  useCategories: () => ({ data: [] }),
  useCategorize: () => ({ mutate: vi.fn() }),
  usePatchTransaction: () => ({ mutateAsync: vi.fn(), isPending: false }),
  useMerchantLogoUrl: () => () => null,
}))

vi.mock('@/hooks/use-touch-device', () => ({ useIsTouchDevice: () => false }))

vi.mock('@/features/accounts/hooks', () => ({
  useAccounts: () => ({ data: [] }),
}))

// The filter test has no transaction to associate with a peer loan.
vi.mock('@/features/peer-loans/hooks', () => ({
  useOpenPeerLoans: () => ({ data: [] }),
  useCreatePeerLoanFromTransaction: () => ({ mutateAsync: vi.fn(), isPending: false }),
  useAssignPeerLoanRepayment: () => ({ mutateAsync: vi.fn(), isPending: false }),
}))

describe('BudgetTransactionsPage filters', () => {
  beforeEach(() => {
    hooks.useTransactions.mockReset()
    hooks.useTransactions.mockReturnValue({ data: [], isLoading: false, isError: false, refetch: vi.fn() })
  })

  it('names the account and category filters for assistive technology', () => {
    render(
      <MemoryRouter>
        <BudgetTransactionsPage />
      </MemoryRouter>,
    )

    expect(screen.getByRole('combobox', { name: 'transactions.account' })).toBeInTheDocument()
    expect(screen.getByRole('combobox', { name: 'common.category' })).toBeInTheDocument()
  })

  it('displays the 50% share badge, personal share, and raw amount for joint account transactions', () => {
    const jointTx: Transaction = {
      id: 101,
      date: '2026-10-12',
      description: 'MENAGE JOINT',
      merchantLabel: 'Ménage Joint',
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
      personalSharePercent: null,
      effectiveSharePercent: 50,
    }
    hooks.useTransactions.mockReturnValue({
      data: [jointTx],
      isLoading: false,
      isError: false,
      refetch: vi.fn(),
    })

    render(
      <MemoryRouter>
        <BudgetTransactionsPage />
      </MemoryRouter>,
    )

    expect(screen.getByText(/50\s?%/)).toBeInTheDocument()
    expect(screen.getByText(/-.*45[.,]00/)).toBeInTheDocument()
    expect(screen.getByText(/budget\.recurring\.ofRawAmount:.*90[.,]00/)).toBeInTheDocument()
  })

  it('displays a Tricount IMPORTED_CO_PAYER transaction at its personal share (-100,00) with 50% badge and 200,00 raw caption (never -50,00)', () => {
    const coPayerTx: Transaction = {
      id: 102,
      date: '2026-10-14',
      description: 'RAMONAGE POELE (Tricount — Conjoint)',
      merchantLabel: 'Ramonage Poêle',
      amount: -100,
      type: null,
      category: 'Logement',
      nativeCurrency: 'EUR',
      isManual: false,
      ticker: null,
      name: null,
      quantity: null,
      pricePerUnit: null,
      fees: null,
      budgetNeutral: false,
      accountId: 43,
      accountName: 'Tricount Maison',
      personalSharePercent: null,
      sharedTotalAmount: -200,
      sharedSharePercent: 50,
    }
    hooks.useTransactions.mockReturnValue({
      data: [coPayerTx],
      isLoading: false,
      isError: false,
      refetch: vi.fn(),
    })

    render(
      <MemoryRouter>
        <BudgetTransactionsPage />
      </MemoryRouter>,
    )

    expect(screen.getByText(/50\s?%/)).toBeInTheDocument()
    expect(screen.getByText(/-.*100[.,]00/)).toBeInTheDocument()
    expect(screen.queryByText(/50[.,]00/)).not.toBeInTheDocument()
    expect(screen.getByText(/budget\.recurring\.ofRawAmount:.*200[.,]00/)).toBeInTheDocument()
  })
})
