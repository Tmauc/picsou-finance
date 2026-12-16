import '@testing-library/jest-dom/vitest'
import { fireEvent, render, screen } from '@testing-library/react'
import { describe, expect, it, vi } from 'vitest'
import { demoLoanSchedule } from '@/demo/data/loans'
import { LoanSimulatorCard } from './LoanSimulatorCard'

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, values?: Record<string, unknown>) =>
      values ? `${key}:${Object.values(values).join('|')}` : key,
    i18n: { resolvedLanguage: 'en', language: 'en' },
  }),
}))

const data = demoLoanSchedule(
  {
    linkedAccountId: null, linkedAccountName: null, borrowedAmount: 100000, interestRate: 0.03, monthlyPayment: null,
    lenderName: null, startDate: '2020-01-01', endDate: '2040-01-01', insuranceMonthly: 20, fileFees: null,
  },
  '2026-01-15',
)
const loan = { accountId: 1, name: 'Home loan', sharePercent: 50, data }

describe('LoanSimulatorCard', () => {
  it('starts from the loan as it is and follows the fields', () => {
    render(<LoanSimulatorCard loans={[loan]} />)
    expect(screen.getByText('debt.simulator.months:0')).toBeInTheDocument()
    const lump = screen.getByLabelText('debt.simulator.lumpSum')
    fireEvent.change(lump, { target: { value: '20000' } })
    expect(screen.queryByText('debt.simulator.months:0')).not.toBeInTheDocument()
    fireEvent.change(lump, { target: { value: '999999' } })
    expect(screen.getByText('debt.simulator.repaid')).toBeInTheDocument()
    fireEvent.change(lump, { target: { value: '.' } })
    expect(screen.getByRole('status')).toHaveTextContent('debt.simulator.invalid')
  })

  it('doubles the balance for the whole of a loan held at half', () => {
    render(<LoanSimulatorCard loans={[loan]} />)
    const whole = new Intl.NumberFormat('en', { minimumFractionDigits: 2 }).format(data.summary.remainingBalance * 2)
    expect(screen.queryByText(new RegExp(whole))).not.toBeInTheDocument()
    fireEvent.mouseDown(screen.getByRole('tab', { name: 'shareToggle.whole' }), { button: 0 })
    expect(screen.getByText(new RegExp(whole))).toBeInTheDocument()
  })

  it('shows nothing once every loan is repaid', () => {
    const { container } = render(<LoanSimulatorCard loans={[{ ...loan, data: { ...data, schedule: [] } }]} />)
    expect(container).toBeEmptyDOMElement()
  })
})
