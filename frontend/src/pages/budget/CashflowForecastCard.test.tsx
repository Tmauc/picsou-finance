import '@testing-library/jest-dom/vitest'
import { fireEvent, render, screen } from '@testing-library/react'
import { beforeEach, expect, it, vi } from 'vitest'
import { clearStoredAmounts } from '@/features/budget/stored-amount'
import type { BudgetForecast, ForecastMonth } from '@/types/api'
import { CashflowForecastCard, ForecastTooltip } from './CashflowForecastCard'

const state = vi.hoisted(() => ({ data: undefined as unknown, isLoading: false, isError: false, refetch: vi.fn() }))
const useBudgetForecast = vi.hoisted(() => vi.fn())

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, opts?: Record<string, unknown>) => (opts ? `${key} ${JSON.stringify(opts)}` : key),
    i18n: { resolvedLanguage: 'en', language: 'en' },
  }),
}))
vi.mock('@/features/budget/hooks', () => ({ useBudgetForecast }))
vi.mock('@/components/shared/CurrencyDisplay', () => ({
  CurrencyDisplay: ({ value }: { value: number }) => <span>{value.toFixed(2)}</span>,
}))

const month = (iso: string, balance: number, dueItems: ForecastMonth['dueItems'] = []): ForecastMonth => ({
  month: iso, projectedIncome: 2000, projectedFixedExpenses: 900, projectedVariableExpenses: 300,
  projectedNet: 800, projectedEndingBalance: balance, dueItems,
})
const tax = { label: 'Property Tax', amount: 900, dueDate: '2026-10-15' }
const forecast: BudgetForecast = {
  startingBalance: 1500, averageVariableExpenses: 300, monthsCovered: 3,
  months: [month('2026-09-01', 1400), month('2026-10-01', 620, [tax]), month('2026-11-01', 500)],
}

beforeEach(() => {
  clearStoredAmounts()
  state.data = forecast
  useBudgetForecast.mockReset().mockReturnValue(state)
})

it('names the first month under the 1000 default, and the charge behind it', () => {
  render(<CashflowForecastCard />)
  expect(screen.getByRole('status')).toHaveTextContent(/belowBecause .*October 2026.*620.*1,000.*Property Tax/)
})

it('follows the threshold typed, keeps it, and drops the alert without one', () => {
  const { unmount } = render(<CashflowForecastCard />)
  fireEvent.change(screen.getByLabelText('budget.forecast.threshold'), { target: { value: '550' } })
  // November has no large charge to blame.
  expect(screen.getByRole('status')).toHaveTextContent(/budget\.forecast\.below .*November 2026/)
  unmount()
  render(<CashflowForecastCard />)
  expect(screen.getByLabelText('budget.forecast.threshold')).toHaveValue('550')
  fireEvent.change(screen.getByLabelText('budget.forecast.threshold'), { target: { value: '' } })
  expect(screen.queryByRole('status')).not.toBeInTheDocument()
})

it('asks for the projection without the everyday spending', () => {
  render(<CashflowForecastCard />)
  expect(useBudgetForecast).toHaveBeenLastCalledWith(true)
  fireEvent.click(screen.getByRole('switch'))
  expect(useBudgetForecast).toHaveBeenLastCalledWith(false)
})

it('details the month in the tooltip', () => {
  render(<ForecastTooltip active locale="en-GB" payload={[{ payload: forecast.months[1] }]} />)
  expect(screen.getByText('October 2026')).toBeInTheDocument()
  expect(screen.getByText('620.00')).toBeInTheDocument()
  expect(screen.getByText(/^Property Tax/)).toBeInTheDocument()
})
