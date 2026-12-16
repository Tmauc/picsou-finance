import '@testing-library/jest-dom/vitest'
import { fireEvent, render, screen } from '@testing-library/react'
import { MemoryRouter, Route, Routes } from 'react-router'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { useBudgetPeriod } from './BudgetPeriodContext'
import { BudgetLayout } from './BudgetLayout'

vi.stubGlobal('ResizeObserver', class { observe() {} disconnect() {} })

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string) => key,
    i18n: { resolvedLanguage: 'en', language: 'en' },
  }),
}))
vi.mock('@/app/route-prefetch', () => ({ prefetchRoute: vi.fn() }))
vi.mock('@/features/budget/hooks', () => ({
  useUncategorized: () => ({ data: [{}, {}] }),
  useBudgetAnomalies: () => ({ data: [{}] }),
  useCashflow: () => ({ data: { from: '2026-01-01', to: '2026-01-31' } }),
  useBudgetSettings: () => ({ data: { cycleStartDay: 1 } }),
}))

function Page() {
  const { scope, period, anchor } = useBudgetPeriod()
  return <p>{`${scope} ${period} ${anchor}`}</p>
}

function renderAt(path: string) {
  return render(
    <MemoryRouter initialEntries={[path]}>
      <Routes>
        <Route path="/budget" element={<BudgetLayout />}>
          <Route path="*" element={<Page />} />
          <Route index element={<Page />} />
        </Route>
      </Routes>
    </MemoryRouter>,
  )
}

function choose(name: string) {
  const tab = screen.getByRole('tab', { name })
  fireEvent.mouseDown(tab, { button: 0, ctrlKey: false })
  fireEvent.click(tab)
}

describe('BudgetLayout', () => {
  beforeEach(() => window.sessionStorage.clear())

  it('drives the scope and the period of the page from one toolbar', () => {
    renderAt('/budget')
    fireEvent.click(screen.getByRole('button', { name: 'budget.period.prev' }))
    expect(screen.getByText('me CYCLE 2025-12-31')).toBeInTheDocument()
    choose('budget.scope.joint')
    choose('budget.period.ytd')
    expect(screen.getByText('joint YTD undefined')).toBeInTheDocument()
    expect(screen.getByRole('switch', { name: 'budget.scope.offNetWorth' })).toBeChecked()
  })

  it('counts the anomalies with what is left to categorize', () => {
    renderAt('/budget')
    expect(screen.getByRole('link', { name: /budget\.tab\.categorize/ })).toHaveTextContent('3')
  })

  it('keeps the period where the figures follow it, and the scope where it applies', () => {
    const page = renderAt('/budget/spending/42')
    expect(screen.getAllByRole('button', { name: 'budget.period.prev' })).toHaveLength(1)
    page.unmount()
    const subscriptions = renderAt('/budget/subscriptions')
    expect(screen.getByRole('tab', { name: 'budget.scope.me' })).toBeInTheDocument()
    expect(screen.queryByRole('tab', { name: 'budget.period.cycle' })).not.toBeInTheDocument()
    subscriptions.unmount()
    renderAt('/budget/transactions')
    expect(screen.queryByRole('tab')).not.toBeInTheDocument()
  })

  it('collapses the secondary tabs in a menu named after the open one', () => {
    renderAt('/budget/settings')
    expect(screen.queryByRole('link', { name: 'budget.tab.transactions' })).not.toBeInTheDocument()
    const more = screen.getByRole('button', { name: 'budget.tab.manage' })
    expect(more).toHaveAttribute('aria-current', 'page')
    fireEvent.pointerDown(more, { button: 0, ctrlKey: false })
    fireEvent.click(screen.getByRole('menuitem', { name: 'budget.tab.transactions' }))
    expect(screen.getByRole('button', { name: 'budget.tab.transactions' })).toBeInTheDocument()
  })
})
