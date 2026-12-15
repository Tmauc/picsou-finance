import '@testing-library/jest-dom/vitest'
import { describe, expect, it, vi } from 'vitest'
import { fireEvent, render, screen } from '@testing-library/react'
import type { RecurringSeries } from '@/types/api'
import { RecurringCalendarView } from './RecurringCalendarView'
import { projectMonthEvents, summarizeMonthEvents } from './recurring-calendar'

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, opts?: Record<string, unknown>) =>
      opts && 'amount' in opts
        ? `${key}:${String(opts.amount)}`
        : opts && 'count' in opts && 'date' in opts
          ? `${key}:${String(opts.date)}:${String(opts.count)}`
          : key,
    i18n: { resolvedLanguage: 'fr', language: 'fr' },
  }),
}))

vi.mock('@/hooks/use-money', () => ({
  useMoney: () => ({
    amount: (v: number) => `${v} EUR`,
    quantity: (v: string) => v,
  }),
}))

vi.mock('@/components/shared/CurrencyDisplay', () => ({
  CurrencyDisplay: ({ value }: { value: number }) => <span>{value} EUR</span>,
}))

function makeSeries(overrides: Partial<RecurringSeries>): RecurringSeries {
  return {
    id: 1,
    label: 'Netflix',
    counterparty: 'NETFLIX',
    expectedAmount: -15,
    cadence: 'MONTHLY',
    status: 'CONFIRMED',
    nextDueDate: '2026-12-10',
    lastSeenDate: '2026-11-10',
    categoryId: null,
    categoryName: null,
    categoryColor: null,
    categoryIcon: null,
    confidence: 0.9,
    amountMin: -15,
    amountMax: -15,
    variable: false,
    previousAmount: null,
    priceChangedAt: null,
    autoConfirmed: false,
    runtimeStatus: 'SCHEDULED',
    ...overrides,
  }
}

describe('recurring-calendar projection', () => {
  it('projects monthly, quarterly, yearly and weekly active series across months while excluding IGNORED series', () => {
    const series: RecurringSeries[] = [
      makeSeries({ id: 1, label: 'Netflix', cadence: 'MONTHLY', nextDueDate: '2026-12-10', expectedAmount: -15 }),
      makeSeries({ id: 2, label: 'Insurance', cadence: 'QUARTERLY', nextDueDate: '2026-12-15', expectedAmount: -120 }),
      makeSeries({ id: 3, label: 'Domain', cadence: 'YEARLY', nextDueDate: '2027-03-05', expectedAmount: -24 }),
      makeSeries({ id: 4, label: 'Gym', cadence: 'WEEKLY', nextDueDate: '2026-12-07', expectedAmount: -10 }),
      makeSeries({ id: 5, label: 'Old Sub', cadence: 'MONTHLY', status: 'IGNORED', nextDueDate: '2026-12-10', expectedAmount: -99 }),
    ]

    // March 2027 (monthIndex = 2): Netflix (monthly), Insurance (+3m = Mar 15), Domain (Mar 5), Gym (weekly), NO Old Sub
    const marchEvents = projectMonthEvents(series, [], 2027, 2)
    const labels = marchEvents.map((e) => e.label)
    expect(labels).toContain('Netflix')
    expect(labels).toContain('Insurance')
    expect(labels).toContain('Domain')
    expect(labels).toContain('Gym')
    expect(labels).not.toContain('Old Sub')

    const totals = summarizeMonthEvents(marchEvents)
    expect(totals.income).toBe(0)
    expect(totals.expenses).toBeGreaterThan(150)
  })
})

describe('RecurringCalendarView', () => {
  it('navigates between months, shows weighted & raw totals, handles 3+ events overflow and day detail click', () => {
    const series: RecurringSeries[] = [
      makeSeries({
        id: 1,
        label: 'Joint Mortgage',
        expectedAmount: -966.29,
        rawAmount: -1932.58,
        sharePercent: 50,
        nextDueDate: '2026-12-05',
      }),
      makeSeries({
        id: 2,
        label: 'Netflix',
        expectedAmount: -15,
        nextDueDate: '2026-12-05',
        merchantBrandId: 42,
        merchantMonogram: 'N',
      }),
      makeSeries({
        id: 3,
        label: 'Spotify',
        expectedAmount: -11,
        nextDueDate: '2026-12-05',
      }),
      makeSeries({
        id: 4,
        label: 'Salary',
        expectedAmount: 3000,
        nextDueDate: '2026-12-28',
      }),
    ]

    render(
      <RecurringCalendarView
        series={series}
        calendarItems={[]}
        showMerchantLogos={true}
        logoUrlFor={(id) => (id != null ? `/api/merchants/${id}/logo` : null)}
        initialDate={new Date(2026, 11, 15)}
      />,
    )

    // December 2026 shown initially with weighted & raw totals + "+1" overflow on Dec 5
    expect(screen.getByText(/décembre 2026/i)).toBeInTheDocument()
    expect(screen.getByText('+1')).toBeInTheDocument()
    expect(screen.getByText('-992.29 EUR')).toBeInTheDocument()
    expect(screen.getByText('(budget.recurring.ofRawAmount:1958.58 EUR)')).toBeInTheDocument()

    // Click Dec 5 to inspect all 3 events including raw 100% amount & cadence
    fireEvent.click(
      screen.getByRole('button', { name: 'budget.recurring.calendar.dayWithEvents:2026-12-05:3' }),
    )
    expect(screen.getByText('Spotify')).toBeInTheDocument()
    expect(screen.getByText('budget.recurring.ofRawAmount:1932.58 EUR')).toBeInTheDocument()
    expect(screen.getByText(/50\s?%/)).toBeInTheDocument()

    // Navigate to next month (January 2027) -> monthly series project automatically
    fireEvent.click(screen.getByRole('button', { name: 'budget.recurring.calendar.nextMonth' }))
    expect(screen.getByText(/janvier 2027/i)).toBeInTheDocument()
    expect(
      screen.getByRole('button', { name: 'budget.recurring.calendar.dayWithEvents:2027-01-05:3' }),
    ).toBeInTheDocument()

    // Jump back to today (December 2026)
    fireEvent.click(screen.getByRole('button', { name: 'budget.recurring.calendar.today' }))
    expect(screen.getByText(/décembre 2026/i)).toBeInTheDocument()
  })
})
