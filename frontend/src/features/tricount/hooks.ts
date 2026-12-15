import { keepPreviousData, useMutation, useQuery } from '@tanstack/react-query'
import { useInvalidatingMutation } from '@/hooks/use-invalidating-mutation'
import type {
  TricountBulkCorrection,
  TricountCreateRequest,
  TricountEntryStatusFilter,
  TricountJoinHouseholdRequest,
} from '@/types/api'
import { tricountApi } from './api'

export const tricountKeys = {
  all: ['tricount'] as const,
  connections: () => ['tricount', 'connections'] as const,
  householdAvailable: () => ['tricount', 'household-available'] as const,
  entries: (connectionId: number, status: TricountEntryStatusFilter, q: string) =>
    ['tricount', 'entries', connectionId, status, q] as const,
  candidates: (entryId: number, q: string, covered?: number) =>
    ['tricount', 'candidates', entryId, q, covered] as const,
  settlementBreakdown: (connectionId: number, entryId: number) =>
    ['tricount', 'breakdown', connectionId, entryId] as const,
}

export function useTricountConnections() {
  return useQuery({
    queryKey: tricountKeys.connections(),
    queryFn: tricountApi.listConnections,
  })
}

export function useTricountPreview() {
  return useMutation({
    mutationFn: (urlOrKey: string) => tricountApi.preview(urlOrKey),
  })
}

export function useCreateTricountConnection() {
  return useInvalidatingMutation({
    mutationFn: (data: TricountCreateRequest) => tricountApi.createConnection(data),
    invalidates: [tricountKeys.all, ['accounts'], ['budget']],
    awaitRefresh: true,
  })
}

/** The Tricounts of the members who share an account with this one, not joined yet. */
export function useHouseholdTricounts() {
  return useQuery({
    queryKey: tricountKeys.householdAvailable(),
    queryFn: tricountApi.listHouseholdAvailable,
  })
}

export function useJoinHouseholdTricount() {
  return useInvalidatingMutation({
    mutationFn: (data: TricountJoinHouseholdRequest) => tricountApi.joinHousehold(data),
    invalidates: [tricountKeys.all, ['accounts'], ['budget']],
    awaitRefresh: true,
  })
}

export function useSyncTricountConnection() {
  return useInvalidatingMutation({
    mutationFn: (id: number) => tricountApi.syncConnection(id),
    invalidates: [tricountKeys.all, ['accounts'], ['budget']],
    awaitRefresh: true,
  })
}

export function useTricountEntries(
  connectionId: number,
  status: TricountEntryStatusFilter,
  q: string,
  enabled: boolean,
) {
  return useQuery({
    queryKey: tricountKeys.entries(connectionId, status, q),
    queryFn: () => tricountApi.listEntries(connectionId, status, q),
    // Keeps the tab counts while another tab loads.
    placeholderData: keepPreviousData,
    enabled,
  })
}

export function useTricountEntryCandidates(entryId: number, q: string, covered?: number) {
  return useQuery({
    queryKey: tricountKeys.candidates(entryId, q, covered),
    queryFn: () => tricountApi.getEntryCandidates(entryId, q, covered),
    // Keeps the list in place while a choice ranks it again.
    placeholderData: keepPreviousData,
  })
}

export function useTricountSettlementBreakdown(connectionId: number, entryId: number | null) {
  return useQuery({
    queryKey: tricountKeys.settlementBreakdown(connectionId, entryId ?? 0),
    queryFn: () => tricountApi.getSettlementBreakdown(connectionId, entryId!),
    enabled: entryId != null,
  })
}

export function useMatchTricountEntry() {
  return useInvalidatingMutation({
    mutationFn: ({ entryId, transactionIds }: { entryId: number; transactionIds: number[] }) =>
      tricountApi.matchEntry(entryId, transactionIds),
    invalidates: [tricountKeys.all, ['accounts'], ['budget']],
    awaitRefresh: true,
  })
}

export function useRemoveTricountTransaction() {
  return useInvalidatingMutation({
    mutationFn: ({ entryId, transactionId }: { entryId: number; transactionId: number }) =>
      tricountApi.removeTransaction(entryId, transactionId),
    invalidates: [tricountKeys.all, ['accounts'], ['budget']],
    awaitRefresh: true,
  })
}

export function useUnlinkTricountEntry() {
  return useInvalidatingMutation({
    mutationFn: (entryId: number) => tricountApi.unlinkEntry(entryId),
    invalidates: [tricountKeys.all, ['accounts'], ['budget']],
    awaitRefresh: true,
  })
}

export function useIgnoreTricountEntry() {
  return useInvalidatingMutation({
    mutationFn: (entryId: number) => tricountApi.ignoreEntry(entryId),
    invalidates: [tricountKeys.all, ['accounts'], ['budget']],
    awaitRefresh: true,
  })
}

/** How many corrections one request makes: few enough to show progress and stay under a proxy timeout. */
const CORRECTIONS_PER_REQUEST = 25

interface CorrectionsRequest {
  connectionId: number
  entryIds: number[]
  /** Without a limit, the entries are corrected one by one and a refusal is thrown. */
  maxDiffEur?: number
  onProgress: (done: number) => void
}

async function correctEntries({ connectionId, entryIds, maxDiffEur, onProgress }: CorrectionsRequest) {
  const result: TricountBulkCorrection = { succeeded: [], failed: [] }
  if (maxDiffEur == null) {
    for (const entryId of entryIds) {
      result.succeeded.push(await tricountApi.applyBankAmount(connectionId, entryId))
    }
    return result
  }
  for (let start = 0; start < entryIds.length; start += CORRECTIONS_PER_REQUEST) {
    const ids = entryIds.slice(start, start + CORRECTIONS_PER_REQUEST)
    try {
      const part = await tricountApi.applyBankAmounts(connectionId, ids, maxDiffEur)
      result.succeeded.push(...part.succeeded)
      result.failed.push(...part.failed)
    } catch (err) {
      if (start === 0) throw err
      return { ...result, interruption: err }
    }
    onProgress(start + ids.length)
  }
  return result
}

export function useCorrectTricountEntries() {
  return useInvalidatingMutation({
    mutationFn: correctEntries,
    // A request that failed may have corrected some entries already.
    when: 'settled',
    invalidates: [tricountKeys.all, ['accounts'], ['budget']],
    awaitRefresh: true,
  })
}

export function useDeleteTricountConnection() {
  return useInvalidatingMutation({
    mutationFn: ({ id, deleteBudgetAccount }: { id: number; deleteBudgetAccount: boolean }) =>
      tricountApi.deleteConnection(id, deleteBudgetAccount),
    invalidates: [tricountKeys.all, ['accounts'], ['budget']],
    awaitRefresh: true,
  })
}
