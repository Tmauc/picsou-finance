import '@testing-library/jest-dom/vitest'
import { afterEach, beforeAll, it, expect, vi } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { useAppStore } from '@/stores/app-store'
import { RecurringTab } from './RecurringTab'

beforeAll(() => {
  Object.defineProperty(window, 'matchMedia', {
    configurable: true,
    writable: true,
    value: (query: string) => ({
      matches: false, media: query, onchange: null,
      addEventListener: () => {}, removeEventListener: () => {},
      addListener: () => {}, removeListener: () => {}, dispatchEvent: () => false,
    }),
  })
})

const recurringMocks = vi.hoisted(() => ({
  createState: { mutate: vi.fn(), isPending: false, error: null as unknown },
  logoFetchEnabled: false,
  seriesData: [] as Array<Record<string, unknown>>,
  calendarData: [{
    seriesId: 1,
    dueDate: '2026-10-01',
    label: 'American Express',
    expectedAmount: 75,
    categoryColor: null,
    creditCardPayment: true,
    rewardPoints: 1365,
  }] as Array<Record<string, unknown>>,
}))

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, opts?: Record<string, unknown>) =>
      key === 'accounts.amex.miles'
        ? 'Miles gagnés ce cycle'
        : opts && 'amount' in opts
          ? `${key}:${String(opts.amount)}`
          : opts && 'count' in opts
            ? `${key}:${String(opts.count)}`
            : key,
    i18n: { resolvedLanguage: 'fr' },
  }),
}))
vi.mock('@/features/budget/hooks', () => ({
  useBudgetSettings: () => ({ data: { logoFetchEnabled: recurringMocks.logoFetchEnabled } }),
  useMerchantLogoUrl: () => (brandId: number | null | undefined) =>
    recurringMocks.logoFetchEnabled && brandId != null ? `/api/merchants/${brandId}/logo` : null,
  useCategories: () => ({ data: [] }),
  useCreateRecurring: () => recurringMocks.createState,
  useUpdateRecurring: () => ({ mutate: vi.fn(), isPending: false, error: null }),
  useDetectRecurring: () => ({ mutate: vi.fn(), isPending: false }),
  useRecurring: () => ({ data: recurringMocks.seriesData, isLoading: false, isError: false, refetch: vi.fn() }),
  useRecurringCalendar: () => ({
    data: recurringMocks.calendarData,
    isLoading: false, isError: false, refetch: vi.fn(),
  }),
}))
vi.mock('@/components/shared/CurrencyDisplay', () => ({ CurrencyDisplay: () => <span>75 EUR</span> }))
vi.mock('./ActivityFeed', () => ({ ActivityFeed: () => null }))
vi.mock('./SubscriptionCard', () => ({
  SubscriptionCard: ({ series }: { series: { label: string } }) => <div>{series.label}</div>,
}))

afterEach(() => {
  cleanup()
  document.documentElement.lang = ''
  useAppStore.getState().setHideAmounts(false)
  recurringMocks.createState = { mutate: vi.fn(), isPending: false, error: null }
  recurringMocks.logoFetchEnabled = false
  recurringMocks.seriesData = []
  recurringMocks.calendarData = [{
    seriesId: 1,
    dueDate: '2026-10-01',
    label: 'American Express',
    expectedAmount: 75,
    categoryColor: null,
    creditCardPayment: true,
    rewardPoints: 1365,
  }]
})

it('exposes the complete AMEX reward label despite visual truncation', () => {
  // Points follow the interface language, not the browser's, with a drawable non-breaking space.
  document.documentElement.lang = 'fr'
  render(<RecurringTab />)
  const label = screen.getByTitle(/American Express/)
  const expected = 'American Express · 1 365 Miles gagnés ce cycle'
  expect(label).toHaveAttribute('title', expected)
  expect(label).toHaveAttribute('aria-label', expected)
})

it('masks AMEX reward points when privacy mode hides amounts', () => {
  document.documentElement.lang = 'fr'
  useAppStore.getState().setHideAmounts(true)
  render(<RecurringTab />)
  const label = screen.getByTitle(/American Express/)
  const expected = 'American Express · ***** Miles gagnés ce cycle'
  expect(label).toHaveAttribute('title', expected)
  expect(label).toHaveAttribute('aria-label', expected)
  expect(label).not.toHaveTextContent('1 365')
})

it('blocks invalid recurring amounts and displays create mutation errors', () => {
  recurringMocks.createState = { mutate: vi.fn(), isPending: false, error: new Error('Server error') }
  render(<RecurringTab />)
  fireEvent.click(screen.getByRole('button', { name: 'budget.recurring.add' }))

  fireEvent.change(screen.getByLabelText('budget.recurring.label'), { target: { value: 'Netflix' } })
  const amountInput = screen.getByLabelText('budget.recurring.amount')
  const save = screen.getByRole('button', { name: 'common.save' })

  fireEvent.change(amountInput, { target: { value: '-' } })
  expect(save).toBeDisabled()

  fireEvent.change(amountInput, { target: { value: '0' } })
  expect(save).toBeDisabled()

  fireEvent.change(amountInput, { target: { value: '-13,49' } })
  expect(save).toBeEnabled()
  expect(screen.getByRole('alert')).toBeInTheDocument()
})

it('tells the user that expenses are negative and income positive, without an example amount', () => {
  render(<RecurringTab />)
  fireEvent.click(screen.getByRole('button', { name: 'budget.recurring.add' }))

  const amountInput = screen.getByLabelText('budget.recurring.amount')
  expect(amountInput).toHaveAccessibleDescription('budget.recurring.amountHint')
  expect(amountInput).not.toHaveAttribute('placeholder')
})

it('lets the next-due and category cells shrink so the two-column row does not overlap on narrow screens', () => {
  render(<RecurringTab />)
  fireEvent.click(screen.getByRole('button', { name: 'budget.recurring.add' }))

  // A grid cell's default min-width is its content's; a native date input on iOS is wider than half
  // the dialog, so without min-w-0 the Next due cell pushes into the Category cell.
  expect(document.getElementById('rec-due')?.parentElement).toHaveClass('min-w-0')
  expect(document.getElementById('rec-cat')?.parentElement).toHaveClass('min-w-0')
})

it('shows share badge and raw amount on weighted upcoming occurrences only', () => {
  document.documentElement.lang = 'fr'
  recurringMocks.calendarData = [
    {
      seriesId: 10,
      dueDate: '2026-10-05',
      label: 'Joint Mortgage',
      expectedAmount: -966.29,
      sharePercent: 50,
      rawAmount: -1932.58,
      categoryColor: null,
    },
    {
      seriesId: 11,
      dueDate: '2026-10-06',
      label: 'Personal Sub',
      expectedAmount: -15,
      categoryColor: null,
    },
  ]
  render(<RecurringTab />)
  expect(screen.getByText(/50\s?%/)).toBeInTheDocument()
  expect(screen.getAllByText(/^budget\.recurring\.ofRawAmount:/)).toHaveLength(1)
})

it('collapses ignored recurring series below active ones and reveals them on toggle', () => {
  recurringMocks.seriesData = [
    {
      id: 1,
      label: 'Active Streaming',
      expectedAmount: -15,
      cadence: 'MONTHLY',
      status: 'CONFIRMED',
      runtimeStatus: 'SCHEDULED',
      variable: false,
      autoConfirmed: false,
    },
    {
      id: 2,
      label: 'Ignored Old Gym',
      expectedAmount: -30,
      cadence: 'MONTHLY',
      status: 'IGNORED',
      runtimeStatus: 'SCHEDULED',
      variable: false,
      autoConfirmed: false,
    },
  ]
  render(<RecurringTab />)

  expect(screen.getByText('Active Streaming')).toBeInTheDocument()
  expect(screen.queryByText('Ignored Old Gym')).not.toBeInTheDocument()

  const toggle = screen.getByRole('button', { name: 'budget.recurring.ignoredSection:1' })
  expect(toggle).toHaveAttribute('aria-expanded', 'false')

  fireEvent.click(toggle)
  expect(toggle).toHaveAttribute('aria-expanded', 'true')
  expect(screen.getByText('Ignored Old Gym')).toBeInTheDocument()

  fireEvent.click(toggle)
  expect(screen.queryByText('Ignored Old Gym')).not.toBeInTheDocument()
})

it('toggles upcoming payments between List and Calendar views', () => {
  recurringMocks.seriesData = [
    {
      id: 1,
      label: 'Netflix',
      expectedAmount: -15,
      cadence: 'MONTHLY',
      status: 'CONFIRMED',
      nextDueDate: '2026-12-10',
      runtimeStatus: 'SCHEDULED',
      variable: false,
      autoConfirmed: false,
    },
  ]
  render(<RecurringTab />)

  const listTab = screen.getByRole('tab', { name: 'budget.recurring.viewList' })
  const calendarTab = screen.getByRole('tab', { name: 'budget.recurring.viewCalendar' })
  expect(listTab).toHaveAttribute('aria-selected', 'true')
  expect(screen.queryByRole('button', { name: 'budget.recurring.calendar.nextMonth' })).not.toBeInTheDocument()

  fireEvent.mouseDown(calendarTab)
  fireEvent.click(calendarTab)
  expect(calendarTab).toHaveAttribute('aria-selected', 'true')
  expect(screen.getByRole('button', { name: 'budget.recurring.calendar.nextMonth' })).toBeInTheDocument()

  fireEvent.mouseDown(listTab)
  fireEvent.click(listTab)
  expect(listTab).toHaveAttribute('aria-selected', 'true')
  expect(screen.queryByRole('button', { name: 'budget.recurring.calendar.nextMonth' })).not.toBeInTheDocument()
})

it('narrows the series to the price rises or the yearly ones, and offers neither when there is none', () => {
  const series = (id: number, label: string, more: object) => ({
    id, label, status: 'CONFIRMED', cadence: 'MONTHLY', expectedAmount: -10, ...more,
  })
  recurringMocks.seriesData = [
    series(1, 'Streaming', { priceChangeAmount: 2 }),
    series(2, 'Insurance', { cadence: 'YEARLY' }),
    series(3, 'Gym', {}),
  ]
  const page = render(<RecurringTab />)
  const pick = (name: string) => {
    const tab = screen.getByRole('tab', { name: `budget.recurring.filter.${name}` })
    fireEvent.mouseDown(tab)
    fireEvent.click(tab)
  }
  pick('priceRise')
  expect(screen.getByText('Streaming')).toBeInTheDocument()
  expect(screen.queryByText('Insurance')).not.toBeInTheDocument()
  expect(screen.queryByText('Gym')).not.toBeInTheDocument()
  pick('yearly')
  expect(screen.getByText('Insurance')).toBeInTheDocument()
  expect(screen.queryByText('Streaming')).not.toBeInTheDocument()
  pick('all')
  expect(screen.getByText('Gym')).toBeInTheDocument()
  page.unmount()

  recurringMocks.seriesData = [series(3, 'Gym', {})]
  render(<RecurringTab />)
  expect(screen.queryByRole('tab', { name: 'budget.recurring.filter.all' })).not.toBeInTheDocument()
})
