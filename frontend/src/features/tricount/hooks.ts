import { useMutation, useQuery } from '@tanstack/react-query'
import { useInvalidatingMutation } from '@/hooks/use-invalidating-mutation'
import type { TricountCreateRequest, TricountEntryStatusFilter } from '@/types/api'
import { tricountApi } from './api'

export const tricountKeys = {
  all: ['tricount'] as const,
  connections: () => ['tricount', 'connections'] as const,
  review: (connectionId: number) => ['tricount', 'review', connectionId] as const,
  entries: (connectionId: number, status: TricountEntryStatusFilter, q: string) =>
    ['tricount', 'entries', connectionId, status, q] as const,
  candidates: (entryId: number, q: string) => ['tricount', 'candidates', entryId, q] as const,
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

export function useTricountReview(connectionId: number, enabled: boolean) {
  return useQuery({
    queryKey: tricountKeys.review(connectionId),
    queryFn: () => tricountApi.getReview(connectionId),
    enabled,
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
    enabled,
  })
}

export function useTricountEntryCandidates(entryId: number | null, q: string) {
  return useQuery({
    queryKey: tricountKeys.candidates(entryId ?? 0, q),
    queryFn: () => tricountApi.getEntryCandidates(entryId!, q),
    enabled: entryId != null,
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
    mutationFn: ({ entryId, transactionId }: { entryId: number; transactionId: number }) =>
      tricountApi.matchEntry(entryId, transactionId),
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
