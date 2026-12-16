import '@testing-library/jest-dom/vitest'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { fireEvent, render as renderBare, screen } from '@testing-library/react'
import type { ReactElement } from 'react'
import { TooltipProvider } from '@/components/ui/tooltip'
import { AMOUNT_MASK } from '@/lib/money'
import { useAppStore } from '@/stores/app-store'
import type { WealthAttribution } from '@/types/api'
import { AttributionSection } from './AttributionSection'

const query = vi.hoisted(() => vi.fn())
vi.mock('@/features/analysis/hooks', () => ({ useWealthAttribution: query }))

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, opts?: Record<string, unknown>) =>
      opts ? `${key}:${Object.values(opts).join(',')}` : key,
    i18n: { resolvedLanguage: 'en', language: 'en' },
  }),
}))

const data: WealthAttribution = {
  scope: 'me', from: '2025-01-15', to: '2026-01-15',
  startNetWorth: 100000, endNetWorth: 112000, totalDelta: 12000,
  financialSavings: 9000, mortgagePrincipalPaid: 5000, marketAndPropertyEffect: -2000,
  partialAccounts: 0, liquidNetWorth: 60000, realEstateNetEquity: 52000, cashReserve: 12000,
  monthlyBurnRate: 2000, emergencyFundMonths: 6, trailingMonths: 12, trailingAnnualExpenses: 24000,
  trailingMonthlySavings: 1000,
  activeLoans: [{
    accountId: 7, name: 'Home loan', remainingBalance: 20000, monthlyPayment: 500,
    remainingMonths: 40, linkedToProperty: true, sharePercent: 50,
  }],
  taxBuckets: [
    { kind: 'CTO', amount: 20000, latentGain: 10000, taxRatePercent: 31.4, latentTax: 3140 },
    { kind: 'PEA', amount: 10000, latentGain: 1000, taxRatePercent: 18.6, latentTax: 186 },
    { kind: 'ASSURANCE_VIE', amount: 10000, latentGain: 1000, taxRatePercent: 17.2, latentTax: 172 },
    { kind: 'TAX_FREE', amount: 72000, latentGain: 0, taxRatePercent: 0, latentTax: 0 },
  ],
}

const render = (ui: ReactElement) => renderBare(ui, { wrapper: TooltipProvider })

const result = (value: Partial<WealthAttribution> = {}) =>
  ({ data: { ...data, ...value }, isError: false, isPlaceholderData: false, refetch: vi.fn() })

describe('AttributionSection', () => {
  beforeEach(() => {
    useAppStore.setState({ hideAmounts: false })
    query.mockReset().mockReturnValue(result())
  })

  it('walks from one net worth to the other, signed steps in between', () => {
    render(<AttributionSection />)
    const steps = screen.getAllByRole('listitem').slice(0, 5).map((li) => li.textContent)
    expect(steps[0]).toContain('100,000.00')
    expect(steps[1]).toMatch(/\+\D9,000\.00/)
    expect(steps[2]).toMatch(/\+\D5,000\.00/)
    expect(steps[3]).toMatch(/-\D2,000\.00/)
    expect(steps[4]).toContain('112,000.00')
    expect(screen.getByText('analysis.attribution.months:6.0')).toBeInTheDocument()
  })

  it('asks again for another scope or period', () => {
    render(<AttributionSection />)
    expect(query).toHaveBeenLastCalledWith('1y', 'me')
    fireEvent.mouseDown(screen.getByRole('tab', { name: 'budget.scope.household' }), { button: 0 })
    fireEvent.mouseDown(screen.getByRole('tab', { name: 'analysis.attribution.periods.ytd' }), { button: 0 })
    expect(query).toHaveBeenLastCalledWith('ytd', 'household')
  })

  it('takes the latent tax off the capital in the net view', () => {
    render(<AttributionSection />)
    expect(screen.getAllByText(/60,000\.00/)).toHaveLength(2)
    fireEvent.mouseDown(screen.getByRole('tab', { name: 'analysis.fire.net' }), { button: 0 })
    // 60000 - (3140 + 186 + 172) = 56502
    expect(screen.getByText(/56,502\.00/)).toBeInTheDocument()
    expect(screen.getByText('Home loan')).toBeInTheDocument()
    expect(screen.getByText('analysis.fire.tax:31.4%,18.6%,17.2%')).toBeInTheDocument()
  })

  it('follows what the member types over the real figures', () => {
    render(<AttributionSection />)
    const target = screen.getByLabelText('analysis.fire.target')
    fireEvent.change(target, { target: { value: '50000' } })
    expect(screen.getByTestId('fire-date')).toHaveTextContent('analysis.fire.now')
    fireEvent.change(target, { target: { value: '.' } })
    expect(screen.getByRole('status')).toHaveTextContent('analysis.fire.invalid')
  })

  it('asks for the spending instead of calling a member without any free', () => {
    query.mockReturnValue(result({ trailingAnnualExpenses: 0, monthlyBurnRate: 0, emergencyFundMonths: null }))
    render(<AttributionSection />)
    expect(screen.getByRole('status')).toHaveTextContent('analysis.fire.noExpenses')
    expect(screen.getByText('analysis.attribution.emergencyUnknown')).toBeInTheDocument()
  })

  it('hides every amount in privacy mode', () => {
    useAppStore.setState({ hideAmounts: true })
    const { container } = render(<AttributionSection />)
    expect(screen.getAllByText(new RegExp(AMOUNT_MASK.replaceAll('*', '\\*'))).length).toBeGreaterThan(5)
    expect(container).not.toHaveTextContent(/\d,\d{3}/)
  })
})
