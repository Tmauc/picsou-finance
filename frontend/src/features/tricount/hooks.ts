import { keepPreviousData, useMutation, useQuery } from '@tanstack/react-query'
import { useInvalidatingMutation } from '@/hooks/use-invalidating-mutation'
import type { TricountCreateRequest, TricountEntryStatusFilter } from '@/types/api'
import { tricountApi } from './api'

export const tricountKeys = {
  all: ['tricount'] as const,
  connections: () => ['tricount', 'connections'] as const,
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

export function useDeleteTricountConnection() {
  return useInvalidatingMutation({
    mutationFn: ({ id, deleteBudgetAccount }: { id: number; deleteBudgetAccount: boolean }) =>
      tricountApi.deleteConnection(id, deleteBudgetAccount),
    invalidates: [tricountKeys.all, ['accounts'], ['budget']],
    awaitRefresh: true,
  })
}
