import '@testing-library/jest-dom/vitest'
import { beforeAll, beforeEach, describe, expect, it, vi } from 'vitest'
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { correctionOf, sortGaps } from '@/features/tricount/gaps'
import { TricountTab } from './TricountTab'
import type {
  TricountConnection,
  TricountEntriesResponse,
  TricountEntryDetail,
  TricountEntryStatusFilter,
  TricountHouseholdAvailable,
  TricountReviewCandidate,
  TricountSettlementBreakdown,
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

Element.prototype.scrollIntoView = () => {}
vi.stubGlobal('ResizeObserver', class { observe() {} disconnect() {} })

const mocks = vi.hoisted(() => ({
  connections: [] as TricountConnection[],
  household: [] as TricountHouseholdAvailable[],
  joinMutate: vi.fn(),
  entriesByStatus: {} as Partial<Record<TricountEntryStatusFilter, TricountEntriesResponse>>,
  candidates: [] as TricountReviewCandidate[],
  breakdown: null as TricountSettlementBreakdown | null,
  lastBreakdownCall: { connectionId: 0, entryId: null as number | null },
  lastEntriesCall: { status: '' as string, q: '' as string },
  previewMutateAsync: vi.fn(),
  createMutateAsync: vi.fn(),
  syncMutateAsync: vi.fn(),
  matchMutateAsync: vi.fn(),
  removeMutateAsync: vi.fn(),
  lastCovered: undefined as number | undefined,
  unlinkMutateAsync: vi.fn(),
  ignoreMutateAsync: vi.fn(),
  deleteMutateAsync: vi.fn(),
  correctMutateAsync: vi.fn(),
  cashWallet: undefined as { id: number } | undefined,
  payInCash: vi.fn(),
  activateCashWallet: vi.fn(),
}))

vi.mock('@/features/tricount/cash', () => ({
  useCashWallet: () => ({ wallet: mocks.cashWallet, isLoaded: true }),
  usePayInCash: () => ({ mutateAsync: mocks.payInCash, isPending: false }),
  useActivateCashWallet: () => ({ mutateAsync: mocks.activateCashWallet, isPending: false }),
}))

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, opts?: Record<string, unknown>) =>
      opts?.count != null
        ? `${key}:${opts.count}`
        : key === 'common.labelColon'
          ? `${String(opts?.label)}:`
          : key.startsWith('sync.tricount.gaps.line')
          ? `${key} ${Object.values(opts ?? {}).join(' ')}`
          : key,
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
  useHouseholdTricounts: () => ({ data: mocks.household }),
  useJoinHouseholdTricount: () => ({ mutate: mocks.joinMutate, isPending: false, error: null }),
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
  useTricountEntryCandidates: (_entryId: number, _q: string, covered?: number) => {
    mocks.lastCovered = covered
    return { data: mocks.candidates, isLoading: false, isError: false, refetch: vi.fn() }
  },
  useTricountSettlementBreakdown: (connectionId: number, entryId: number | null) => {
    mocks.lastBreakdownCall = { connectionId, entryId }
    return {
      data: entryId != null ? mocks.breakdown : undefined,
      isLoading: false,
      isError: false,
      refetch: vi.fn(),
    }
  },
  useMatchTricountEntry: () => ({
    mutateAsync: mocks.matchMutateAsync,
    isPending: false,
  }),
  useRemoveTricountTransaction: () => ({
    mutateAsync: mocks.removeMutateAsync,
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
  useCorrectTricountEntries: () => ({
    mutateAsync: mocks.correctMutateAsync,
    isPending: false,
  }),
  useDeleteTricountConnection: () => ({
    mutateAsync: mocks.deleteMutateAsync,
    isPending: false,
  }),
}))

const NONE = { count: 0, amount: 0, balanceImpact: 0 }
const NO_GAPS = { ...NONE, tricountAboveBank: NONE, bankAboveTricount: NONE }

describe('TricountTab', () => {
  beforeEach(() => {
    mocks.connections = []
    mocks.household = []
    mocks.joinMutate.mockReset()
    mocks.entriesByStatus = {}
    mocks.candidates = []
    mocks.breakdown = null
    mocks.lastBreakdownCall = { connectionId: 0, entryId: null }
    mocks.previewMutateAsync.mockReset()
    mocks.createMutateAsync.mockReset()
    mocks.syncMutateAsync.mockReset()
    mocks.matchMutateAsync.mockReset().mockResolvedValue(undefined)
    mocks.removeMutateAsync.mockReset().mockResolvedValue(undefined)
    mocks.unlinkMutateAsync.mockReset().mockResolvedValue(undefined)
    mocks.ignoreMutateAsync.mockReset().mockResolvedValue(undefined)
    mocks.deleteMutateAsync.mockReset().mockResolvedValue(undefined)
    mocks.cashWallet = undefined
    mocks.payInCash.mockReset().mockResolvedValue(undefined)
    mocks.activateCashWallet.mockReset().mockResolvedValue(undefined)
  })

  it('shows money received as positive and records it in the cash wallet', async () => {
    mocks.cashWallet = { id: 9 }
    mocks.connections = [{
      id: 1, title: 'Home', currency: 'EUR', selfAlias: 'Alice', autoNeutralizeSettlements: true,
      matchedCount: 0, coPayerImportedCount: 0, needsReviewCount: 1, settlementCount: 0, ignoredCount: 0,
    }]
    mocks.entriesByStatus.NEEDS_REVIEW = {
      counts: { all: 1, needsReview: 1, matched: 0, coPayerImported: 0, settlement: 0, ignored: 0, gaps: 0 },
      gapSummary: NO_GAPS,
      entries: [{
        id: 41, externalUuid: 'sale', entryDate: '2026-01-10', entryType: 'INCOME',
        description: 'Sofa sold', payerName: 'Alice', totalAmount: 50, currency: 'EUR',
        selfShare: 25, otherShare: 25, matchStatus: 'NEEDS_REVIEW', matchedTransactions: [],
        candidates: [],
      }],
    }
    render(<TricountTab />)
    fireEvent.click(screen.getByRole('button', { name: 'sync.tricount.entries.toggle:1' }))

    const amount = await screen.findByText((text) => text.includes('50'))
    expect(amount.textContent).not.toMatch(/[-−]/)
    fireEvent.click(screen.getByRole('button', { name: 'sync.tricount.cash.received' }))
    await waitFor(() => expect(mocks.payInCash).toHaveBeenCalledWith(41))
  })

  it('joins a household Tricount under the chosen name, without any link', () => {
    mocks.household = [
      { sourceConnectionId: 4, title: 'Home', currency: 'EUR', participants: ['Bob', 'Guest'] },
      { sourceConnectionId: 5, title: 'Trip', currency: 'EUR', participants: [] },
    ]
    render(<TricountTab />)

    expect(screen.getByText('sync.tricount.household.title')).toBeInTheDocument()
    // Nobody is left to be in the second one: no button to join it.
    expect(screen.getByText('sync.tricount.household.full')).toBeInTheDocument()
    const join = screen.getAllByRole('button', { name: 'sync.tricount.household.joinNamed' })
    expect(join).toHaveLength(1)
    fireEvent.keyDown(screen.getByLabelText('sync.tricount.whoAreYou'), { key: 'ArrowDown' })
    fireEvent.click(screen.getByRole('option', { name: 'Guest' }))
    fireEvent.click(join[0])
    expect(mocks.joinMutate).toHaveBeenCalledWith(
      { sourceConnectionId: 4, selfAlias: 'Guest' },
      expect.anything(),
    )
  })

  it('offers no household Tricount when there is none', () => {
    render(<TricountTab />)
    expect(screen.queryByText('sync.tricount.household.title')).not.toBeInTheDocument()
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
      gaps: 0,
    }
    mocks.connections = [
      {
        id: 7,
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
        gapSummary: NO_GAPS,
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
            matchedTransactions: [],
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
        gapSummary: NO_GAPS,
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
            matchedTransactions: [{
              id: 201,
              accountId: 1,
              accountName: 'Personal Bank',
              date: '2026-01-12',
              description: 'PAIEMENT CB 1001 PICNIC',
              amount: -25,
              currency: 'EUR',
              personalSharePercent: 50,
            }, {
              id: 203,
              accountId: 2,
              accountName: 'Meal vouchers',
              date: '2026-01-10',
              description: 'PICNIC VOUCHER',
              amount: -25,
              currency: 'EUR',
              personalSharePercent: 50,
            }],
            candidates: [],
          },
        ],
      },
      IGNORED: {
        counts,
        gapSummary: NO_GAPS,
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
            matchedTransactions: [],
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
      expect(mocks.matchMutateAsync).toHaveBeenCalledWith({ entryId: 42, transactionIds: [99] }),
    )
    fireEvent.click(screen.getByRole('button', { name: 'sync.tricount.review.ignore' }))
    await waitFor(() => expect(mocks.ignoreMutateAsync).toHaveBeenCalledWith(42))

    // Switch to MATCHED tab: verify side-by-side pair + Unlink + Remap dialog
    const matchedTab = screen.getByRole('tab', { name: 'sync.tricount.entries.tabMatched:1' })
    fireEvent.mouseDown(matchedTab)
    fireEvent.click(matchedTab)
    expect(screen.getByText('Courses Picnic')).toBeInTheDocument()
    expect(screen.getByText('PAIEMENT CB 1001 PICNIC')).toBeInTheDocument()
    expect(screen.getByText('PICNIC VOUCHER')).toBeInTheDocument()
    expect(screen.getByText('sync.tricount.entries.matchType.exact')).toBeInTheDocument()

    // Click Unlink
    fireEvent.click(screen.getByRole('button', { name: 'sync.tricount.entries.unlinkAction' }))
    await waitFor(() => expect(mocks.unlinkMutateAsync).toHaveBeenCalledWith(55))

    // Both legs add up, and one can be taken off.
    expect(screen.getByText('sync.tricount.links.bankTotal')).toBeInTheDocument()
    const removeButtons = screen.getAllByRole('button', { name: 'sync.tricount.links.remove' })
    expect(removeButtons).toHaveLength(2)
    fireEvent.click(removeButtons[1])
    await waitFor(() =>
      expect(mocks.removeMutateAsync).toHaveBeenCalledWith({ entryId: 55, transactionId: 203 }),
    )

    // Edit: swap the voucher for candidate 202.
    fireEvent.click(screen.getByRole('button', { name: 'sync.tricount.entries.remapAction' }))
    const dialog = within(screen.getByRole('dialog'))
    expect(dialog.getByRole('button', { name: 'sync.tricount.links.save:2' })).toBeDisabled()
    fireEvent.click(dialog.getAllByRole('button', { name: 'sync.tricount.links.remove' })[1])
    fireEvent.click(dialog.getByRole('button', { name: 'sync.tricount.links.add' }))
    expect(dialog.getByText('CB AUCHAN COURSES')).toBeInTheDocument()
    expect(dialog.getByText(/links\.exceeds/)).toBeInTheDocument()
    fireEvent.click(dialog.getByRole('button', { name: 'sync.tricount.links.save:2' }))
    await waitFor(() =>
      expect(mocks.matchMutateAsync).toHaveBeenCalledWith({
        entryId: 55,
        transactionIds: [201, 202],
      }),
    )

    // Switch to IGNORED tab and click Restore
    const ignoredTab = screen.getByRole('tab', { name: 'sync.tricount.entries.tabIgnored:1' })
    fireEvent.mouseDown(ignoredTab)
    fireEvent.click(ignoredTab)
    expect(screen.getByText('Ignored Lunch')).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'sync.tricount.entries.restoreAction' }))
    await waitFor(() => expect(mocks.unlinkMutateAsync).toHaveBeenCalledWith(66))
  })

  it('lists the amount gaps by direction and guides to the missing transaction', async () => {
    const counts = {
      all: 2, needsReview: 0, matched: 2, coPayerImported: 0, settlement: 0, ignored: 0, gaps: 2,
    }
    const entry: TricountEntryDetail = {
      id: 55,
      externalUuid: 'entry-gap-1',
      entryDate: '2026-01-10',
      entryType: 'NORMAL',
      description: 'Deliveroo',
      payerName: 'Alice',
      totalAmount: 38.96,
      currency: 'EUR',
      selfShare: 19.48,
      otherShare: 19.48,
      matchStatus: 'MATCHED_MANUAL',
      matchedTransactions: [
        {
          id: 301,
          accountId: 2,
          accountName: 'Meal vouchers',
          date: '2026-01-10',
          description: 'DELIVEROO VOUCHER',
          amount: -25,
          currency: 'EUR',
          personalSharePercent: 22.08,
        },
      ],
      gap: { bankAmount: 25, amount: 13.96, balanceImpact: 6.98 },
      candidates: [],
    }
    const partial: TricountEntryDetail = {
      ...entry,
      id: 56,
      externalUuid: 'entry-gap-2',
      description: 'Groceries',
      totalAmount: 35,
      matchedTransactions: [
        { ...entry.matchedTransactions[0], id: 302, description: 'CB MARKET', amount: -72.82 },
      ],
      gap: { bankAmount: 72.82, amount: -37.82, balanceImpact: -18.91 },
    }
    mocks.candidates = [
      {
        transactionId: 303,
        accountId: 1,
        accountName: 'Personal Bank',
        date: '2026-01-12',
        description: 'PAIEMENT CB 1001 DELIVEROO',
        amount: -13.96,
        currency: 'EUR',
        score: 95,
        resultingPersonalSharePercent: 50,
        resultingPersonalAmount: -6.98,
      },
    ]
    mocks.connections = [
      {
        id: 7,
        title: 'Shared Household',
        currency: 'EUR',
        selfAlias: 'Alice',
        autoNeutralizeSettlements: true,
        matchedCount: 2,
        coPayerImportedCount: 0,
        needsReviewCount: 0,
        settlementCount: 0,
        ignoredCount: 0,
      },
    ]
    const gapSummary = {
      count: 2,
      amount: -23.86,
      balanceImpact: -11.93,
      tricountAboveBank: { count: 1, amount: 13.96, balanceImpact: 6.98 },
      bankAboveTricount: { count: 1, amount: -37.82, balanceImpact: -18.91 },
    }
    mocks.entriesByStatus = {
      MATCHED: { counts, gapSummary, entries: [entry, partial] },
      GAP: { counts, gapSummary, entries: [entry, partial] },
    }
    render(<TricountTab />)
    fireEvent.click(screen.getByRole('button', { name: 'sync.tricount.entries.toggle:2' }))
    expect(screen.queryByText('sync.tricount.gaps.total')).not.toBeInTheDocument()

    const tab = screen.getByRole('tab', { name: 'sync.tricount.entries.tabGaps:2' })
    fireEvent.mouseDown(tab)
    fireEvent.click(tab)
    expect(mocks.lastEntriesCall.status).toBe('GAP')
    expect(screen.getByText('Deliveroo')).toBeInTheDocument()
    expect(screen.getByText('Groceries')).toBeInTheDocument()

    // Partial purchases on their own, with their own subtotal.
    const pill = (id: string) =>
      screen.getByRole('button', { name: `sync.tricount.gaps.filters.${id}` })
    fireEvent.click(pill('bankAboveTricount:1'))
    expect(pill('bankAboveTricount:1')).toHaveAttribute('aria-pressed', 'true')
    expect(screen.queryByText('Deliveroo')).not.toBeInTheDocument()
    expect(screen.getByText('sync.tricount.gaps.inCopayerFavour')).toBeInTheDocument()
    expect(
      screen.queryByRole('button', { name: 'sync.tricount.links.complementAction' }),
    ).not.toBeInTheDocument()

    fireEvent.click(pill('tricountAboveBank:1'))
    expect(screen.queryByText('Groceries')).not.toBeInTheDocument()
    expect(screen.getByText(/^\+\D13\.96$/)).toBeInTheDocument()
    expect(screen.getByText(/^\+\D6\.98$/)).toBeInTheDocument()
    expect(screen.getByText('sync.tricount.gaps.inYourFavour')).toBeInTheDocument()
    expect(screen.getByText(/gaps\.line \D38\.96 \D25\.00/)).toBeInTheDocument()
    expect(screen.getByText(/gaps\.lineGap \+\D13\.96 \+\D6\.98/)).toBeInTheDocument()

    // The missing part leads to the card payment.
    fireEvent.click(screen.getByRole('button', { name: 'sync.tricount.links.complementAction' }))
    const dialog = within(screen.getByRole('dialog'))
    expect(mocks.lastCovered).toBe(25)
    expect(dialog.getByText(/links\.remaining/)).toHaveTextContent('13.96')
    expect(dialog.getByText('sync.tricount.links.exactComplement')).toBeInTheDocument()
    fireEvent.click(dialog.getByRole('button', { name: 'sync.tricount.links.add' }))
    expect(dialog.getByText(/links\.remaining/)).toHaveTextContent('0.00')
    expect(mocks.lastCovered).toBe(38.96)
    fireEvent.click(dialog.getByRole('button', { name: 'sync.tricount.links.save:2' }))
    await waitFor(() =>
      expect(mocks.matchMutateAsync).toHaveBeenCalledWith({
        entryId: 55,
        transactionIds: [301, 303],
      }),
    )
  })

  describe('corrections of the gaps', () => {
    const gapEntry = (
      id: number,
      [description, entryDate]: [string, string],
      [tricount, bank]: [number, number],
      more: Partial<TricountEntryDetail> = {},
    ): TricountEntryDetail => ({
      id,
      externalUuid: `entry-${id}`,
      entryDate,
      entryType: 'NORMAL',
      description,
      payerName: 'Alice',
      totalAmount: tricount,
      currency: 'EUR',
      selfShare: tricount / 2,
      otherShare: tricount / 2,
      matchStatus: 'MATCHED_MANUAL',
      matchedTransactions: [
        {
          id: id + 100,
          accountId: 2,
          accountName: 'Bank',
          date: entryDate,
          description: `CB ${id}`,
          amount: -bank,
          currency: 'EUR',
        },
      ],
      gap: {
        bankAmount: bank,
        amount: Math.round((tricount - bank) * 100) / 100,
        balanceImpact: Math.round((tricount - bank) * 50) / 100,
      },
      candidates: [],
      ...more,
    })

    function openGaps(entries: TricountEntryDetail[]) {
      const counts = {
        all: 9, needsReview: 0, matched: 9, coPayerImported: 0, settlement: 0, ignored: 0,
        gaps: entries.length,
      }
      const above = { ...NONE, count: entries.filter((e) => e.gap!.amount > 0).length }
      const below = { ...NONE, count: entries.length - above.count }
      const gapSummary = {
        ...NONE, count: entries.length, tricountAboveBank: above, bankAboveTricount: below,
      }
      mocks.connections = [
        {
          id: 7,
          title: 'Shared Household',
          currency: 'EUR',
          selfAlias: 'Alice',
          autoNeutralizeSettlements: true,
          matchedCount: 9,
          coPayerImportedCount: 0,
          needsReviewCount: 0,
          settlementCount: 0,
          ignoredCount: 0,
        },
      ]
      mocks.entriesByStatus = {
        MATCHED: { counts, gapSummary, entries },
        GAP: { counts, gapSummary, entries },
      }
      render(<TricountTab />)
      fireEvent.click(screen.getByRole('button', { name: 'sync.tricount.entries.toggle:9' }))
      const tab = screen.getByRole('tab', { name: /tabGaps/ })
      fireEvent.mouseDown(tab)
      fireEvent.click(tab)
    }

    const entries = () => [
      gapEntry(1, ['Bakery', '2026-01-12'], [10, 10.4]),
      gapEntry(2, ['Market', '2026-01-10'], [30, 29.2]),
      gapEntry(3, ['Furniture', '2026-01-11'], [90, 95]),
      // An income cannot be corrected, however small its gap.
      gapEntry(4, ['Refund', '2026-01-13'], [20, 20.1], { entryType: 'INCOME' }),
    ]
    const order = () =>
      screen.getAllByText(/^(Bakery|Market|Furniture|Refund)$/).map((node) => node.textContent)
    const bulkButton = () => screen.getByRole('button', { name: /corrections\.bulkAction/ })

    it('sorts the gaps, the widest first', () => {
      expect(sortGaps(entries(), 'smallest').map((e) => e.id)).toEqual([4, 1, 2, 3])
      expect(sortGaps(entries(), 'newest').map((e) => e.id)).toEqual([4, 1, 3, 2])
      expect(sortGaps(entries(), 'oldest').map((e) => e.id)).toEqual([2, 3, 1, 4])
      openGaps(entries())
      expect(order()).toEqual(['Furniture', 'Market', 'Bakery', 'Refund'])
      expect(screen.getByRole('combobox', { name: 'sync.tricount.gaps.sortLabel' }))
        .toHaveAttribute('data-value', 'largest')
    })

    it('corrects one expense after showing what changes', async () => {
      mocks.correctMutateAsync.mockResolvedValue({ succeeded: [{ entryId: 3 }], failed: [] })
      openGaps(entries())
      const actions = screen.getAllByRole('button', { name: 'sync.tricount.corrections.action' })
      expect(actions).toHaveLength(3)
      fireEvent.click(actions[0])
      const dialog = within(screen.getByRole('dialog'))
      expect(dialog.getByText('Furniture')).toBeInTheDocument()
      expect(dialog.getByText(/90\.00/)).toBeInTheDocument()
      expect(dialog.getByText(/95\.00/)).toBeInTheDocument()
      expect(dialog.getAllByText(/\+\D2\.50/)).toHaveLength(2)
      expect(dialog.getByText('sync.tricount.corrections.partialWarning')).toBeInTheDocument()
      expect(mocks.correctMutateAsync).not.toHaveBeenCalled()

      fireEvent.click(dialog.getByRole('button', { name: 'sync.tricount.corrections.confirm:1' }))
      await waitFor(() =>
        expect(mocks.correctMutateAsync).toHaveBeenCalledWith(
          expect.objectContaining({ connectionId: 7, entryIds: [3], maxDiffEur: undefined }),
        ),
      )
      expect(await dialog.findByText(/corrections\.corrected:1/)).toBeInTheDocument()
    })

    it('corrects the gaps under the limit, among those the filter shows', async () => {
      mocks.correctMutateAsync.mockResolvedValue({
        succeeded: [{ entryId: 2 }],
        failed: [{ entryId: 1, error: 'Sync it first.' }],
      })
      openGaps(entries())
      expect(bulkButton()).toHaveTextContent('bulkAction:1')
      const limit = screen.getByRole('textbox', { name: 'sync.tricount.corrections.otherLimit' })
      fireEvent.change(limit, { target: { value: '0,39' } })
      expect(bulkButton()).toBeDisabled()
      fireEvent.change(limit, { target: { value: '0,8' } })
      expect(bulkButton()).toHaveTextContent('bulkAction:2')

      fireEvent.click(screen.getByRole('button', { name: /filters\.tricountAboveBank/ }))
      expect(bulkButton()).toHaveTextContent('bulkAction:1')
      fireEvent.click(screen.getByRole('button', { name: /filters\.all/ }))

      fireEvent.click(bulkButton())
      const dialog = within(screen.getByRole('dialog'))
      expect(dialog.queryByText('Furniture')).not.toBeInTheDocument()
      // +0.20 for the co-payer on one, -0.40 on the other.
      expect(dialog.getByText(/^-\D0\.20$/)).toBeInTheDocument()
      fireEvent.click(dialog.getByRole('button', { name: 'sync.tricount.corrections.confirm:2' }))
      await waitFor(() =>
        expect(mocks.correctMutateAsync).toHaveBeenCalledWith(
          expect.objectContaining({ connectionId: 7, entryIds: [2, 1], maxDiffEur: 0.8 }),
        ),
      )
      expect(await dialog.findByText(/corrections\.errors:1/)).toBeInTheDocument()
      expect(dialog.getByText(/Sync it first/)).toBeInTheDocument()
    })
  })

  it('opens the settlement breakdown modal from the Settlements tab and displays summary and items', async () => {
    const counts = {
      all: 1,
      needsReview: 0,
      matched: 0,
      coPayerImported: 0,
      settlement: 1,
      ignored: 0,
      gaps: 0,
    }
    mocks.connections = [
      {
        id: 11,
        title: 'Shared flat',
        currency: 'EUR',
        selfAlias: 'Alice',
        autoNeutralizeSettlements: true,
        lastSyncedAt: '2026-12-05T10:00:00Z',
        matchedCount: 0,
        coPayerImportedCount: 0,
        needsReviewCount: 0,
        settlementCount: 1,
        ignoredCount: 0,
      },
    ]
    mocks.entriesByStatus = {
      SETTLEMENT: {
        counts,
        gapSummary: NO_GAPS,
        entries: [
          {
            id: 901,
            externalUuid: 'settle-dec-1',
            entryDate: '2026-12-04',
            entryType: 'BALANCE',
            description: 'Remboursement',
            payerName: 'Robin',
            totalAmount: 344.28,
            currency: 'EUR',
            selfShare: 344.28,
            otherShare: 0,
            matchStatus: 'SETTLEMENT',
            matchedTransactions: [{
              id: 500,
              accountId: 1,
              accountName: 'BoursoBank',
              date: '2026-12-05',
              description: 'VIR ROBIN TRICOUNT',
              amount: 344.28,
              currency: 'EUR',
              personalSharePercent: 0,
            }],
            candidates: [],
          },
        ],
      },
    }
    mocks.breakdown = {
      settlement: {
        id: 901,
        entryDate: '2026-12-04',
        description: 'Remboursement',
        payerName: 'Robin',
        direction: 'INCOMING',
        amount: 344.28,
        signedAmount: 344.28,
        currency: 'EUR',
        matchedTransaction: {
          id: 500,
          accountId: 1,
          accountName: 'BoursoBank',
          date: '2026-12-05',
          description: 'VIR ROBIN TRICOUNT',
          amount: 344.28,
          currency: 'EUR',
          personalSharePercent: 0,
        },
      },
      periodStart: '2026-11-15',
      periodEnd: '2026-12-04',
      totalCreditedToYou: 175.5,
      totalPaidByCopayer: 132,
      periodNet: 43.5,
      carryoverDelta: 300.78,
      items: [
        {
          entryId: 801,
          entryDate: '2026-12-04',
          entryType: 'NORMAL',
          description: 'Picnic',
          payerName: 'Alice',
          totalAmount: 151,
          currency: 'EUR',
          selfShare: 75.5,
          otherShare: 75.5,
          sharePercent: 50,
          signedImpact: 75.5,
          direction: 'CREDITED_TO_YOU',
          matchStatus: 'MATCHED_EXACT',
          matchedTransaction: {
            id: 501,
            accountId: 1,
            accountName: 'BoursoBank',
            date: '2026-12-04',
            description: 'PAIEMENT CB 0412 PICNIC',
            amount: -151,
            currency: 'EUR',
            personalSharePercent: 50,
          },
        },
        {
          entryId: 802,
          entryDate: '2026-11-28',
          entryType: 'NORMAL',
          description: 'Train tickets',
          payerName: 'Robin',
          totalAmount: 264,
          currency: 'EUR',
          selfShare: 132,
          otherShare: 132,
          sharePercent: 50,
          signedImpact: -132,
          direction: 'PAID_BY_COPAYER',
          matchStatus: 'IMPORTED_CO_PAYER',
        },
      ],
    }

    render(<TricountTab />)
    // Click the settlements stat badge to jump directly to the Settlements tab.
    fireEvent.click(screen.getByText('sync.tricount.stats.settlements:1'))
    expect(screen.getByText('Remboursement')).toBeInTheDocument()

    // Open the breakdown dialog.
    fireEvent.click(screen.getByRole('button', { name: 'sync.tricount.breakdown.viewAction' }))
    await waitFor(() =>
      expect(mocks.lastBreakdownCall).toEqual({ connectionId: 11, entryId: 901 }),
    )
    expect(screen.getByText('sync.tricount.breakdown.title')).toBeInTheDocument()
    expect(screen.getByText('sync.tricount.breakdown.creditedToYou')).toBeInTheDocument()
    expect(screen.getByText('sync.tricount.breakdown.paidByCopayer')).toBeInTheDocument()
    expect(screen.getByText('sync.tricount.breakdown.periodNet')).toBeInTheDocument()
    expect(screen.getByText('sync.tricount.breakdown.carryoverDelta')).toBeInTheDocument()
    expect(screen.getByText('Picnic')).toBeInTheDocument()
    expect(screen.getByText('Train tickets')).toBeInTheDocument()
    expect(screen.getByText(/PAIEMENT CB 0412 PICNIC/)).toBeInTheDocument()
  })

  it('shows a Swile charge and its cancellation as one line, and links it under the charge', async () => {
    const counts = {
      all: 1, needsReview: 0, matched: 1, coPayerImported: 0, settlement: 0, ignored: 0, gaps: 0,
    }
    // Linked before the pair was read: the charge alone, for its full amount.
    const entry: TricountEntryDetail = {
      id: 77,
      externalUuid: 'entry-swile',
      entryDate: '2026-01-10',
      entryType: 'NORMAL',
      description: 'Dinner',
      payerName: 'Alice',
      totalAmount: 32,
      currency: 'EUR',
      selfShare: 16,
      otherShare: 16,
      matchStatus: 'MATCHED_MANUAL',
      matchedTransactions: [
        {
          id: 301,
          accountId: 2,
          accountName: 'Bank',
          date: '2026-01-10',
          description: 'Transaction carte : Swile',
          amount: -50,
          currency: 'EUR',
        },
      ],
      candidates: [],
    }
    mocks.candidates = [
      {
        transactionId: 301,
        accountId: 2,
        accountName: 'Bank',
        date: '2026-01-10',
        description: 'Transaction carte : Swile',
        amount: -7,
        currency: 'EUR',
        score: 80,
        complement: { chargeAmount: 50, refundAmount: 43 },
        resultingPersonalSharePercent: 50,
        resultingPersonalAmount: -3.5,
      },
    ]
    mocks.connections = [
      {
        id: 7,
        title: 'Shared Household',
        currency: 'EUR',
        selfAlias: 'Alice',
        autoNeutralizeSettlements: true,
        matchedCount: 1,
        coPayerImportedCount: 0,
        needsReviewCount: 0,
        settlementCount: 0,
        ignoredCount: 0,
      },
    ]
    const gapSummary = { ...NONE, tricountAboveBank: NONE, bankAboveTricount: NONE }
    mocks.entriesByStatus = { MATCHED: { counts, gapSummary, entries: [entry] } }
    render(<TricountTab />)
    fireEvent.click(screen.getByRole('button', { name: 'sync.tricount.entries.toggle:1' }))
    const matchedTab = screen.getByRole('tab', { name: 'sync.tricount.entries.tabMatched:1' })
    fireEvent.mouseDown(matchedTab)
    fireEvent.click(matchedTab)
    fireEvent.click(screen.getByRole('button', { name: 'sync.tricount.entries.remapAction' }))
    const dialog = screen.getByRole('dialog')

    // The charge is taken off, then offered again with its cancellation.
    fireEvent.click(within(dialog).getByRole('button', { name: /sync.tricount.links.remove/ }))
    expect(within(dialog).getByText(/sync\.tricount\.links\.swileComplement/)).toBeInTheDocument()
    expect(within(dialog).getByText(/50\.00.*−.*43\.00|50,00.*−.*43,00/)).toBeInTheDocument()
    fireEvent.click(within(dialog).getByRole('button', { name: 'sync.tricount.links.add' }))
    fireEvent.click(within(dialog).getByRole('button', { name: 'sync.tricount.links.save:1' }))
    await waitFor(() =>
      expect(mocks.matchMutateAsync).toHaveBeenCalledWith({ entryId: 77, transactionIds: [301] }),
    )
  })

  it('shows a payment shared between expenses, and offers a linked one with what is left', async () => {
    mocks.cashWallet = { id: 9 }
    mocks.connections = [{
      id: 1, title: 'Home', currency: 'EUR', selfAlias: 'Alice', autoNeutralizeSettlements: true,
      matchedCount: 1, coPayerImportedCount: 0, needsReviewCount: 1, settlementCount: 0, ignoredCount: 0,
    }]
    const payment = {
      id: 201, accountId: 3, accountName: 'Bank', date: '2025-12-10',
      description: 'CB AMAZON', amount: -28.97, currency: 'EUR',
    }
    const amazon = { entryId: 40, description: 'Amazon', totalAmount: 16.5, currency: 'EUR' }
    const counts = { all: 2, needsReview: 1, matched: 1, coPayerImported: 0, settlement: 0, ignored: 0, gaps: 1 }
    const paid = {
      id: 41, externalUuid: 'b', entryDate: '2025-12-10', entryType: 'NORMAL', description: 'Cable',
      payerName: 'Alice', totalAmount: 12, currency: 'EUR', selfShare: 6, otherShare: 6,
      candidates: [],
    }
    mocks.entriesByStatus.NEEDS_REVIEW = {
      counts, gapSummary: NO_GAPS,
      entries: [{ ...paid, matchStatus: 'NEEDS_REVIEW', matchedTransactions: [] }],
    }
    mocks.entriesByStatus.MATCHED = {
      counts, gapSummary: NO_GAPS,
      entries: [{
        ...paid, matchStatus: 'MATCHED_MANUAL', matchedTransactions: [payment], sharedWith: [amazon],
        gap: { bankAmount: 28.97, amount: -0.47, balanceImpact: -0.37, tricountAmount: 28.5 },
      }],
    }
    mocks.candidates = [{
      ...payment, transactionId: 201, score: 90, resultingPersonalSharePercent: 22.33,
      resultingPersonalAmount: -6.47, linkedTo: [amazon], remainingAmount: 12.47,
    }]
    render(<TricountTab />)
    fireEvent.click(screen.getByRole('button', { name: /sync\.tricount\.entries\.toggle/ }))

    fireEvent.click(screen.getByRole('button', { name: 'sync.tricount.entries.searchMatchAction' }))
    const dialog = within(screen.getByRole('dialog'))
    expect(dialog.getByText(/links\.linkedTo/)).toBeInTheDocument()
    expect(dialog.getByText(/links\.leftOver/)).toBeInTheDocument()
    fireEvent.click(dialog.getByRole('button', { name: 'sync.tricount.links.add' }))
    // 12.00 less what the payment leaves after Amazon: 12.47, not 28.97.
    expect(dialog.getByText(/links\.exceeds/).textContent).toMatch(/0[.,]47/)
    fireEvent.click(dialog.getByRole('button', { name: 'common.cancel' }))

    const matched = screen.getByRole('tab', { name: 'sync.tricount.entries.tabMatched:1' })
    fireEvent.mouseDown(matched)
    fireEvent.click(matched)
    expect(screen.getByText('sync.tricount.links.sharedWith')).toBeInTheDocument()
    expect(correctionOf(mocks.entriesByStatus.MATCHED.entries[0])).toBeUndefined()
  })
})
