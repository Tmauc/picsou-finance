import '@testing-library/jest-dom/vitest'
import { fireEvent, render, screen } from '@testing-library/react'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { SimulatedLoan } from '@/components/loan/LoanSimulatorCard'
import { clearStoredAmounts } from '@/features/budget/stored-amount'
import type { LoanSummary } from '@/types/api'
import { HousingCostCard } from './HousingCostCard'

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key, i18n: { resolvedLanguage: 'en', language: 'en' } }),
}))
vi.mock('@/components/shared/CurrencyDisplay', () => ({
  CurrencyDisplay: ({ value }: { value: number }) => <span>{value}</span>,
}))

const loan = (summary: Partial<LoanSummary>, sharePercent: number): SimulatedLoan => ({
  accountId: 1, name: 'Loan', sharePercent,
  data: { summary: { remainingInstallments: 10, ...summary } as LoanSummary, schedule: [] },
})
const half = loan({ monthlyInterest: 150, monthlyInsurance: 20, monthlyCapital: 400 }, 50)
const repaid = loan({ remainingInstallments: 0, monthlyInterest: 99, monthlyInsurance: 9, monthlyCapital: 9 }, 50)

describe('HousingCostCard', () => {
  beforeEach(() => clearStoredAmounts())

  it('separates what is lost from what is saved, for the part then for the whole', () => {
    render(<HousingCostCard accountId={7} sharePercent={60} loans={[half, repaid]} />)
    expect(screen.getByTestId('housing-lost')).toHaveTextContent('170')
    expect(screen.getByTestId('housing-saved')).toHaveTextContent('400')

    fireEvent.change(screen.getByLabelText('property.housingCost.taxField'), { target: { value: '1200' } })
    fireEvent.change(screen.getByLabelText('property.housingCost.chargesField'), { target: { value: '50' } })
    expect(screen.getByTestId('housing-lost')).toHaveTextContent('260')

    fireEvent.mouseDown(screen.getByRole('tab', { name: 'shareToggle.whole' }), { button: 0 })
    expect(screen.getByTestId('housing-lost')).toHaveTextContent('490')
    expect(screen.getByTestId('housing-saved')).toHaveTextContent('800')
  })

  it('keeps what is typed for that property only', () => {
    const { unmount } = render(<HousingCostCard accountId={7} sharePercent={100} loans={[]} />)
    fireEvent.change(screen.getByLabelText('property.housingCost.taxField'), { target: { value: '1200' } })
    unmount()
    const again = render(<HousingCostCard accountId={7} sharePercent={100} loans={[]} />)
    expect(screen.getByTestId('housing-lost')).toHaveTextContent('100')
    expect(screen.queryByRole('tab')).not.toBeInTheDocument()
    again.unmount()
    render(<HousingCostCard accountId={8} sharePercent={100} loans={[]} />)
    expect(screen.getByTestId('housing-lost')).toHaveTextContent('0')
  })
})
