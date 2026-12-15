import '@testing-library/jest-dom/vitest'
import { expect, it, vi } from 'vitest'
import { render, screen } from '@testing-library/react'
import type { RecurringSeries } from '@/types/api'
import { SmoothedChargesCard } from './SmoothedChargesCard'

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, opts?: Record<string, unknown>) => (opts ? `${key} ${JSON.stringify(opts)}` : key),
    i18n: { resolvedLanguage: 'en' },
  }),
}))
vi.mock('@/hooks/use-money', () => ({ useMoney: () => ({ amount: (v: number) => `${v} EUR` }) }))
vi.mock('@/components/shared/CurrencyDisplay', () => ({
  CurrencyDisplay: ({ value }: { value: number }) => <span>{value} EUR</span>,
}))

const series = (id: number, label: string) =>
  ({ id, label, expectedAmount: -600, nextDueDate: '2026-12-01' }) as RecurringSeries

it('shows the monthly provision and reinforces the badge of a renewal within two weeks', () => {
  render(
    <SmoothedChargesCard
      charges={{
        total: 80, yearly: 50, quarterly: 30,
        renewals: [
          { series: series(1, 'Roof'), days: 0 },
          { series: series(2, 'Water'), days: 13 },
          { series: series(3, 'Pool'), days: 14 },
        ],
      }}
    />,
  )
  expect(screen.getByText('80 EUR')).toBeInTheDocument()
  expect(screen.getByText(/smoothed\.detail .*50 EUR.*30 EUR/)).toBeInTheDocument()
  expect(screen.getByText('budget.recurring.renewal.today').className).toContain('bg-primary')
  expect(screen.getByText(/inDays .*13/).className).toContain('bg-primary')
  expect(screen.getByText(/inDays .*14/).className).not.toContain('bg-primary')
})
