import '@testing-library/jest-dom/vitest'
import { render, screen, fireEvent, waitFor, within } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Transaction } from '@/types/api'

let language = 'fr'

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string) => key,
    i18n: { resolvedLanguage: language, language },
  }),
}))

vi.mock('@/hooks/use-mobile', () => ({ useIsMobile: () => false }))
vi.mock('react-router', () => ({
  useNavigate: () => navigate,
  useLocation: () => ({ pathname: '/budget/transactions', search: '' }),
}))

const navigate = vi.fn()

const { TransactionDetailSheet } = await import('./TransactionDetailSheet')

const LOCALES = {
  fr: 'fr-FR',
  en: 'en-US',
  de: 'de-DE',
  es: 'es-ES',
} as const

const dateOptions = {
  weekday: 'long',
  day: 'numeric',
  month: 'long',
  year: 'numeric',
} as const

function transaction(date: string): Transaction {
  return {
    id: 1,
    date,
    description: 'Synthetic transaction',
    amount: 10,
    type: null,
    category: null,
    nativeCurrency: 'EUR',
    isManual: false,
    txType: null,
    ticker: null,
    name: null,
    quantity: null,
    pricePerUnit: null,
    fees: null,
    budgetNeutral: false,
  }
}

function detail(date: string) {
  return (
    <TransactionDetailSheet
      transaction={transaction(date)}
      open
      onClose={vi.fn()}
    />
  )
}

describe('TransactionDetailSheet date', () => {
  beforeEach(() => {
    language = 'fr'
    // Deliberately disagree with both the app language and jsdom's en-US browser locale.
    document.documentElement.lang = 'it'
  })

  afterEach(() => {
    vi.unstubAllEnvs()
  })

  it('follows every supported app locale when the mounted tree rerenders', () => {
    const date = '2026-10-02'
    const view = render(detail(date))

    for (const [appLanguage, locale] of Object.entries(LOCALES)) {
      language = appLanguage
      view.rerender(detail(date))

      const raw = new Intl.DateTimeFormat(locale, dateOptions)
        .format(new Date(`${date}T00:00:00`))
      const expected = raw.charAt(0).toLocaleUpperCase(locale) + raw.slice(1)
      expect(screen.getByText(expected)).toBeInTheDocument()
    }
  })

  it('keeps a date-only transaction on its calendar day west of UTC', () => {
    vi.stubEnv('TZ', 'America/New_York')
    const date = '2026-07-31'

    render(detail(date))

    const raw = new Intl.DateTimeFormat('fr-FR', dateOptions)
      .format(new Date(`${date}T00:00:00`))
    const expected = raw.charAt(0).toLocaleUpperCase('fr-FR') + raw.slice(1)
    expect(screen.getByText(expected)).toBeInTheDocument()
  })
})

describe('TransactionDetailSheet peer-loan link', () => {
  function linkedTransaction(): Transaction {
    return {
      ...transaction('2026-02-01'),
      amount: 100,
      peerLoanLink: { kind: 'REPAYMENT', accountId: 16, accountName: 'Jean' },
    }
  }

  it('hides the link actions and points at the loan when the row is linked', () => {
    const onClose = vi.fn()
    render(
      <TransactionDetailSheet
        transaction={linkedTransaction()}
        open
        onClose={onClose}
        onCreatePeerLoan={vi.fn()}
        onAssignRepayment={vi.fn()}
      />,
    )

    expect(screen.queryByText('peerLoan.fromTransaction.action')).not.toBeInTheDocument()
    expect(screen.queryByText('peerLoan.fromTransaction.assignAction')).not.toBeInTheDocument()
    const link = screen.getByText('peerLoan.linkedTransaction')
    expect(link).toBeInTheDocument()

    fireEvent.click(link)
    expect(onClose).toHaveBeenCalled()
    expect(navigate).toHaveBeenCalledWith('/accounts/16', {
      state: { from: '/budget/transactions' },
    })
  })

  it('keeps the link actions for an unlinked transaction', () => {
    render(
      <TransactionDetailSheet
        transaction={{ ...transaction('2026-02-01'), peerLoanLink: null }}
        open
        onClose={vi.fn()}
        onCreatePeerLoan={vi.fn()}
        canCreatePeerLoan={() => true}
        onAssignRepayment={vi.fn()}
        canAssignRepayment={() => true}
      />,
    )

    expect(screen.getByText('peerLoan.fromTransaction.action')).toBeInTheDocument()
    expect(screen.getByText('peerLoan.fromTransaction.assignAction')).toBeInTheDocument()
    expect(screen.queryByText('peerLoan.linkedTransaction')).not.toBeInTheDocument()
  })
})

describe('TransactionDetailSheet drawer and delete confirmation', () => {
  it('renders a right side sheet on desktop instead of a centered dialog', () => {
    render(detail('2026-02-01'))
    const dialog = screen.getByRole('dialog')
    expect(dialog).toHaveAttribute('data-slot', 'sheet-content')
    expect(dialog).toHaveAttribute('data-side', 'right')
    expect(dialog).toHaveAttribute('data-size', 'sm')
  })

  it('requires confirmation before deleting a manual transaction and surfaces errors', async () => {
    const onClose = vi.fn()
    const onDelete = vi.fn()
      .mockRejectedValueOnce(new Error('Network down'))
      .mockResolvedValueOnce(undefined)

    render(
      <TransactionDetailSheet
        transaction={{ ...transaction('2026-02-01'), id: 77, isManual: true }}
        open
        onClose={onClose}
        onDelete={onDelete}
      />,
    )

    fireEvent.click(screen.getByRole('button', { name: 'common.delete' }))
    expect(onDelete).not.toHaveBeenCalled()

    const confirmDialog = await screen.findByRole('dialog')
    expect(within(confirmDialog).getByText('transactions.deleteTitle')).toBeInTheDocument()

    // First attempt fails -> keeps ConfirmDialog open with error alert
    fireEvent.click(within(confirmDialog).getByRole('button', { name: 'common.delete' }))
    await waitFor(() => expect(within(confirmDialog).getByRole('alert')).toBeInTheDocument())
    expect(onClose).not.toHaveBeenCalled()

    // Cancelling after an error reopens the Sheet without closing it and clears the error on retry
    fireEvent.click(within(confirmDialog).getByRole('button', { name: 'common.cancel' }))
    await waitFor(() => {
      const sheet = screen.getByRole('dialog')
      expect(sheet).toHaveAttribute('data-slot', 'sheet-content')
    })
    expect(onClose).not.toHaveBeenCalled()

    fireEvent.click(screen.getByRole('button', { name: 'common.delete' }))
    const retryDialog = await screen.findByRole('dialog')
    expect(within(retryDialog).queryByRole('alert')).not.toBeInTheDocument()

    // Second attempt succeeds -> calls onClose
    fireEvent.click(within(retryDialog).getByRole('button', { name: 'common.delete' }))
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1))
    expect(onDelete).toHaveBeenCalledWith(77)
  })
})

describe('TransactionDetailSheet personal share editor', () => {
  it('computes exact percentage from reimbursed amount and submits it, or resets to null', async () => {
    const onUpdatePersonalShare = vi.fn().mockResolvedValue(undefined)
    const onClose = vi.fn()
    render(
      <TransactionDetailSheet
        open
        onClose={onClose}
        transaction={{ ...transaction('2026-01-10'), id: 88, amount: -23.45 }}
        onUpdatePersonalShare={onUpdatePersonalShare}
      />,
    )

    // Typing reimbursed amount 7.50 on 23.45 -> my share 15.95 -> 68.0171%
    const reimbursedInput = screen.getByLabelText('transactions.personalShare.reimbursedLabel')
    fireEvent.change(reimbursedInput, { target: { value: '7.50' } })
    expect((screen.getByLabelText('transactions.personalShare.percentLabel') as HTMLInputElement).value).toBe('68.0171')
    expect((screen.getByLabelText('transactions.personalShare.myShareLabel') as HTMLInputElement).value).toBe('15.95')

    fireEvent.click(screen.getByRole('button', { name: 'common.save' }))
    await waitFor(() => expect(onUpdatePersonalShare).toHaveBeenCalledWith(88, 68.0171))

    // Reset button sends null to inherit account ownership
    onUpdatePersonalShare.mockClear()
    fireEvent.click(screen.getByRole('button', { name: 'transactions.personalShare.resetDefault' }))
    await waitFor(() => expect(onUpdatePersonalShare).toHaveBeenCalledWith(88, null))
  })
})

describe('TransactionDetailSheet exceptional income', () => {
  const NAME = { name: 'transactions.exceptional.title' }

  function sheet(tx: Partial<Transaction>, onSetExceptional?: (id: number, on: boolean) => Promise<unknown>) {
    return render(
      <TransactionDetailSheet
        transaction={{ ...transaction('2026-10-02'), ...tx }}
        open
        onClose={vi.fn()}
        onSetExceptional={onSetExceptional}
      />,
    )
  }

  it('saves the flag on the spot and puts it back when the save fails', async () => {
    const save = vi.fn().mockResolvedValueOnce({}).mockRejectedValueOnce(new Error('offline'))
    sheet({}, save)
    const toggle = screen.getByRole('switch', NAME)
    fireEvent.click(toggle)
    await waitFor(() => expect(toggle).toBeEnabled())
    expect(save).toHaveBeenLastCalledWith(1, true)
    expect(toggle).toBeChecked()

    fireEvent.click(toggle)
    expect(await screen.findByRole('alert')).toBeInTheDocument()
    expect(save).toHaveBeenLastCalledWith(1, false)
    expect(toggle).toBeChecked()
  })

  it('is offered on a budgeted income only', () => {
    const save = vi.fn()
    for (const tx of [{ amount: -10 }, { budgetNeutral: true }]) {
      const { unmount } = sheet(tx, save)
      expect(screen.queryByRole('switch', NAME)).not.toBeInTheDocument()
      unmount()
    }
    sheet({})
    expect(screen.queryByRole('switch', NAME)).not.toBeInTheDocument()
  })
})
