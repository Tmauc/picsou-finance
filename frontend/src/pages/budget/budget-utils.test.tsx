import '@testing-library/jest-dom/vitest'
import { beforeAll, describe, expect, it, vi } from 'vitest'
import { render, screen } from '@testing-library/react'
import { CustomRangeInputs, PeriodToggle } from './budget-utils'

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

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}))

describe('Budget period controls', () => {
  it('PeriodToggle renders CYCLE, YTD, ALL and CUSTOM options with tooltips', () => {
    render(<PeriodToggle value="CYCLE" onChange={vi.fn()} />)
    expect(screen.getByRole('tab', { name: 'budget.period.cycle' })).toBeInTheDocument()
    expect(screen.getByRole('tab', { name: 'budget.period.ytd' })).toBeInTheDocument()
    const allTab = screen.getByRole('tab', { name: 'budget.period.all' })
    expect(allTab).toBeInTheDocument()
    expect(allTab).toHaveAttribute('title', 'budget.period.allTooltip')
    const customTab = screen.getByRole('tab', { name: 'budget.period.custom' })
    expect(customTab).toBeInTheDocument()
    expect(customTab).toHaveAttribute('title', 'budget.period.customTooltip')
  })

  it('CustomRangeInputs renders From and To date fields', () => {
    render(
      <CustomRangeInputs
        from="2025-11-01"
        to="2025-12-31"
        onFromChange={vi.fn()}
        onToChange={vi.fn()}
      />,
    )
    expect(screen.getByLabelText('transactions.filterFrom')).toBeInTheDocument()
    expect(screen.getByLabelText('transactions.filterTo')).toBeInTheDocument()
  })
})
