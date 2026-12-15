import '@testing-library/jest-dom/vitest'
import { beforeAll, beforeEach, describe, expect, it, vi } from 'vitest'
import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { TricountTab } from './TricountTab'
import type {
  TricountConnection,
  TricountEntriesResponse,
  TricountEntryStatusFilter,
  TricountReviewCandidate,
} from '@/types/api'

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

const mocks = vi.hoisted(() => ({
  connections: [] as TricountConnection[],
  entriesByStatus: {} as Partial<Record<TricountEntryStatusFilter, TricountEntriesResponse>>,
  candidates: [] as TricountReviewCandidate[],
  lastEntriesCall: { status: '' as string, q: '' as string },
  previewMutateAsync: vi.fn(),
  createMutateAsync: vi.fn(),
  syncMutateAsync: vi.fn(),
  matchMutateAsync: vi.fn(),
  unlinkMutateAsync: vi.fn(),
  ignoreMutateAsync: vi.fn(),
  deleteMutateAsync: vi.fn(),
}))

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, opts?: Record<string, unknown>) =>
      opts?.count != null ? `${key}:${opts.count}` : key,
    i18n: { language: 'en', resolvedLanguage: 'en' },
  }),
}))

vi.mock('@/features/tricount/hooks', () => ({
  useTricountConnections: () => ({
    data: mocks.connections,
    isLoading: false,
    isError: false,
    refetch: vi.fn(),
  }),
  useTricountPreview: () => ({
    mutateAsync: mocks.previewMutateAsync,
    isPending: false,
  }),
  useCreateTricountConnection: () => ({
    mutateAsync: mocks.createMutateAsync,
    isPending: false,
  }),
  useSyncTricountConnection: () => ({
    mutateAsync: mocks.syncMutateAsync,
    isPending: false,
  }),
  useTricountEntries: (
    _id: number,
    status: TricountEntryStatusFilter,
    q: string,
    enabled: boolean,
  ) => {
    mocks.lastEntriesCall = { status, q }
    return {
      data: enabled ? mocks.entriesByStatus[status] : undefined,
      isLoading: false,
      isError: false,
      refetch: vi.fn(),
    }
  },
  useTricountEntryCandidates: (entryId: number | null) => ({
    data: entryId != null ? mocks.candidates : undefined,
    isLoading: false,
    isError: false,
    refetch: vi.fn(),
  }),
  useMatchTricountEntry: () => ({
    mutateAsync: mocks.matchMutateAsync,
    isPending: false,
  }),
  useUnlinkTricountEntry: () => ({
    mutateAsync: mocks.unlinkMutateAsync,
    isPending: false,
  }),
  useIgnoreTricountEntry: () => ({
    mutateAsync: mocks.ignoreMutateAsync,
    isPending: false,
  }),
  useDeleteTricountConnection: () => ({
    mutateAsync: mocks.deleteMutateAsync,
    isPending: false,
  }),
}))

describe('TricountTab', () => {
  beforeEach(() => {
    mocks.connections = []
    mocks.entriesByStatus = {}
    mocks.candidates = []
    mocks.previewMutateAsync.mockReset()
    mocks.createMutateAsync.mockReset()
    mocks.syncMutateAsync.mockReset()
    mocks.matchMutateAsync.mockReset().mockResolvedValue(undefined)
    mocks.unlinkMutateAsync.mockReset().mockResolvedValue(undefined)
    mocks.ignoreMutateAsync.mockReset().mockResolvedValue(undefined)
    mocks.deleteMutateAsync.mockReset().mockResolvedValue(undefined)
  })

  it('verifies a Tricount link, lets the user pick their alias, and connects', async () => {
    mocks.previewMutateAsync.mockResolvedValueOnce({
      publicKey: 'SyntheticKey12345',
      title: 'Shared Household',
      currency: 'EUR',
      members: ['Alice', 'Partner'],
      entryCount: 12,
    })
    mocks.createMutateAsync.mockResolvedValueOnce({
      connection: {
        id: 1,
        publicKey: 'SyntheticKey12345',
        title: 'Shared Household',
        currency: 'EUR',
        selfAlias: 'Alice',
        autoNeutralizeSettlements: true,
        matchedCount: 4,
        coPayerImportedCount: 3,
        needsReviewCount: 0,
        settlementCount: 1,
        ignoredCount: 0,
      },
      matchedExact: 4,
      matchedFuzzy: 0,
      coPayerImported: 3,
      needsReview: 0,
      settlementsNeutralized: 1,
    })

    render(<TricountTab />)
    fireEvent.change(screen.getByLabelText('sync.tricount.linkLabel'), {
      target: { value: 'https://tricount.com/SyntheticKey12345' },
    })
    fireEvent.click(screen.getByRole('button', { name: 'sync.tricount.verify' }))

    await waitFor(() => expect(screen.getByText('Shared Household')).toBeInTheDocument())
    fireEvent.click(screen.getByRole('button', { name: 'sync.tricount.connectAndSync' }))

    await waitFor(() =>
      expect(mocks.createMutateAsync).toHaveBeenCalledWith({
        urlOrKey: 'SyntheticKey12345',
        selfAlias: 'Alice',
        autoNeutralizeSettlements: true,
      }),
    )
  })

  it('inspects needs-review, matched (unlink & remap), and ignored (restore) entries', async () => {
    const counts = {
      all: 4,
      needsReview: 1,
      matched: 1,
      coPayerImported: 1,
      settlement: 0,
      ignored: 1,
    }
    mocks.connections = [
      {
        id: 7,
        publicKey: 'SyntheticKey12345',
        title: 'Shared Household',
        currency: 'EUR',
        selfAlias: 'Alice',
        autoNeutralizeSettlements: true,
        lastSyncedAt: '2026-01-15T10:00:00Z',
        matchedCount: 1,
        coPayerImportedCount: 1,
        needsReviewCount: 1,
        settlementCount: 0,
        ignoredCount: 1,
      },
    ]
    mocks.entriesByStatus = {
      NEEDS_REVIEW: {
        counts,
        entries: [
          {
            id: 42,
            externalUuid: 'entry-manual-1',
            entryDate: '2026-01-13',
            entryType: 'NORMAL',
            description: 'Gift Shared',
            payerName: 'Alice',
            totalAmount: 40,
            currency: 'EUR',
            selfShare: 20,
            otherShare: 20,
            matchStatus: 'NEEDS_REVIEW',
            candidates: [
              {
                transactionId: 99,
                accountId: 1,
                accountName: 'Personal Bank',
                date: '2026-01-13',
                description: 'BOUTIQUE CADEAUX',
                amount: -65,
                currency: 'EUR',
                score: 75,
                resultingPersonalSharePercent: 69.2308,
                resultingPersonalAmount: -45,
              },
            ],
          },
        ],
      },
      MATCHED: {
        counts,
        entries: [
          {
            id: 55,
            externalUuid: 'entry-matched-1',
            entryDate: '2026-01-10',
            entryType: 'NORMAL',
            description: 'Courses Picnic',
            payerName: 'Alice',
            totalAmount: 50,
            currency: 'EUR',
            selfShare: 25,
            otherShare: 25,
            matchStatus: 'MATCHED_EXACT',
            matchScore: 110,
            matchedTransaction: {
              id: 201,
              accountId: 1,
              accountName: 'Personal Bank',
              date: '2026-01-12',
              description: 'PAIEMENT CB 1001 PICNIC',
              amount: -50,
              currency: 'EUR',
              personalSharePercent: 50,
            },
            candidates: [],
          },
        ],
      },
      IGNORED: {
        counts,
        entries: [
          {
            id: 66,
            externalUuid: 'entry-ignored-1',
            entryDate: '2026-01-09',
            entryType: 'NORMAL',
            description: 'Ignored Lunch',
            payerName: 'Alice',
            totalAmount: 18,
            currency: 'EUR',
            selfShare: 9,
            otherShare: 9,
            matchStatus: 'IGNORED',
            candidates: [],
          },
        ],
      },
    }
    mocks.candidates = [
      {
        transactionId: 202,
        accountId: 1,
        accountName: 'Personal Bank',
        date: '2026-01-11',
        description: 'CB AUCHAN COURSES',
        amount: -100,
        currency: 'EUR',
        score: 85,
        resultingPersonalSharePercent: 75,
        resultingPersonalAmount: -75,
      },
    ]

    render(<TricountTab />)
    fireEvent.click(screen.getByRole('button', { name: 'sync.tricount.entries.toggle:4' }))

    // Default tab: NEEDS_REVIEW (since needsReviewCount > 0)
    expect(screen.getByText('Gift Shared')).toBeInTheDocument()
    expect(screen.getByText('BOUTIQUE CADEAUX')).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'sync.tricount.review.link' }))
    await waitFor(() =>
      expect(mocks.matchMutateAsync).toHaveBeenCalledWith({ entryId: 42, transactionId: 99 }),
    )
    fireEvent.click(screen.getByRole('button', { name: 'sync.tricount.review.ignore' }))
    await waitFor(() => expect(mocks.ignoreMutateAsync).toHaveBeenCalledWith(42))

    // Switch to MATCHED tab: verify side-by-side pair + Unlink + Remap dialog
    const matchedTab = screen.getByRole('tab', { name: 'sync.tricount.entries.tabMatched:1' })
    fireEvent.mouseDown(matchedTab)
    fireEvent.click(matchedTab)
    expect(screen.getByText('Courses Picnic')).toBeInTheDocument()
    expect(screen.getByText('PAIEMENT CB 1001 PICNIC')).toBeInTheDocument()
    expect(screen.getByText('sync.tricount.entries.matchType.exact')).toBeInTheDocument()

    // Click Unlink
    fireEvent.click(screen.getByRole('button', { name: 'sync.tricount.entries.unlinkAction' }))
    await waitFor(() => expect(mocks.unlinkMutateAsync).toHaveBeenCalledWith(55))

    // Click Edit (Remap) -> pick candidate 202
    fireEvent.click(screen.getByRole('button', { name: 'sync.tricount.entries.remapAction' }))
    expect(screen.getByText('CB AUCHAN COURSES')).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'sync.tricount.review.link' }))
    await waitFor(() =>
      expect(mocks.matchMutateAsync).toHaveBeenCalledWith({ entryId: 55, transactionId: 202 }),
    )

    // Switch to IGNORED tab and click Restore
    const ignoredTab = screen.getByRole('tab', { name: 'sync.tricount.entries.tabIgnored:1' })
    fireEvent.mouseDown(ignoredTab)
    fireEvent.click(ignoredTab)
    expect(screen.getByText('Ignored Lunch')).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'sync.tricount.entries.restoreAction' }))
    await waitFor(() => expect(mocks.unlinkMutateAsync).toHaveBeenCalledWith(66))
  })
})
