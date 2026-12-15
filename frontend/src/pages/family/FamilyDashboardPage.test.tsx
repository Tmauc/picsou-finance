import '@testing-library/jest-dom/vitest'
import { fireEvent, render, screen } from '@testing-library/react'
import { MemoryRouter } from 'react-router'
import { describe, expect, it, vi } from 'vitest'
import type { SharedAccountInfo } from '@/features/family/api'

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, options?: Record<string, unknown>) =>
      options ? `${key} ${Object.values(options).join(' ')}` : key,
    i18n: { resolvedLanguage: 'en', language: 'en' },
  }),
}))
vi.mock('@/features/accounts/hooks', () => ({ useInstitutionLogoUrl: () => () => null }))

const joint: SharedAccountInfo = {
  id: 1,
  name: 'Joint account with a rather long name',
  ownerName: 'Robin',
  type: 'CHECKING',
  currency: 'EUR',
  color: '#6366f1',
  institution: { name: 'Example Bank', hasLogo: false },
  isManual: false,
  lastSyncedAt: '2026-01-10T08:00:00Z',
  status: 'INACTIVE',
  readable: true,
  sharePercent: 50,
  balance: 5950.02,
  balanceEur: 2975.01,
  fullBalance: 5950.02,
}
const sharedAccounts: SharedAccountInfo[] = [
  joint,
  { ...joint, id: 2, name: 'Livret', type: 'LIVRET_A', status: 'ACTIVE', readable: false, sharePercent: 100, balanceEur: 12000, fullBalance: 12000 },
  { ...joint, id: 3, name: 'Mortgage', type: 'LOAN', balance: 400000, balanceEur: -200000, fullBalance: -400000 },
  { ...joint, id: 4, name: 'Old account', status: 'CLOSED', closedAt: '2026-01-02' },
]

vi.mock('@/features/family/hooks', () => ({
  useFamilyDashboard: () => ({
    isLoading: false,
    isError: false,
    refetch: vi.fn(),
    data: { totalSharedNetWorth: 12000, sharedAccounts, sharedGoals: [] },
  }),
}))

const { FamilyDashboardPage } = await import('./FamilyDashboardPage')

const renderPage = () => render(<MemoryRouter><FamilyDashboardPage /></MemoryRouter>)

describe('FamilyDashboardPage', () => {
  it('translates shared account types via accountTypeLabelKey instead of raw enum codes', () => {
    renderPage()

    expect(screen.getByText('accountTypes.livretA')).toBeInTheDocument()
    expect(screen.queryByText('accounts.types.LIVRET_A')).not.toBeInTheDocument()
  })

  it('shows a shared account like the accounts page, and opens the ones the viewer can read', () => {
    renderPage()
    expect(screen.getByRole('link', { name: joint.name })).toHaveAttribute('href', '/accounts/1')
    expect(screen.getAllByText('50% · Robin')).toHaveLength(2)
    expect(screen.getByText(/^\D?2,975\.01$/)).toBeInTheDocument()
    expect(screen.getByText(/ofTotal \D?5,950\.02$/)).toBeInTheDocument()
    expect(screen.getAllByText('Example Bank')).toHaveLength(3)
    expect(screen.getAllByText('accounts.status.INACTIVE')).toHaveLength(2)
    // A balance shared without the account: the owner's name, and nothing to open.
    expect(screen.getByText('Robin')).toBeInTheDocument()
    expect(screen.getByText('Livret')).toBeInTheDocument()
    expect(screen.queryByRole('link', { name: 'Livret' })).not.toBeInTheDocument()
    expect(screen.getByText(/^-\D?200,000\.00$/)).toBeInTheDocument()
  })

  it('folds the closed accounts until asked', () => {
    renderPage()
    expect(screen.queryByText('Old account')).not.toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'accounts.status.closedSection 1' }))
    expect(screen.getByRole('link', { name: 'Old account' })).toHaveAttribute('href', '/accounts/4')
  })
})
