import { api } from '@/lib/api-client'
import type {
  TricountBulkCorrection,
  TricountConnection,
  TricountCorrectionResult,
  TricountCreateRequest,
  TricountEntriesResponse,
  TricountEntryStatusFilter,
  TricountHouseholdAvailable,
  TricountJoinHouseholdRequest,
  TricountPreviewResponse,
  TricountReviewCandidate,
  TricountSettlementBreakdown,
  TricountSyncSummary,
} from '@/types/api'

export const tricountApi = {
  preview: (urlOrKey: string) =>
    api.post<TricountPreviewResponse>('/tricount/preview', { urlOrKey }).then((r) => r.data),
  listConnections: () =>
    api.get<TricountConnection[]>('/tricount/connections').then((r) => r.data),
  createConnection: (data: TricountCreateRequest) =>
    api.post<TricountSyncSummary>('/tricount/connections', data).then((r) => r.data),
  listHouseholdAvailable: () =>
    api.get<TricountHouseholdAvailable[]>('/tricount/household-available').then((r) => r.data),
  joinHousehold: (data: TricountJoinHouseholdRequest) =>
    api.post<TricountSyncSummary>('/tricount/join-household', data).then((r) => r.data),
  syncConnection: (id: number) =>
    api.post<TricountSyncSummary>(`/tricount/connections/${id}/sync`).then((r) => r.data),
  listEntries: (id: number, status: TricountEntryStatusFilter, q?: string) =>
    api
      .get<TricountEntriesResponse>(`/tricount/connections/${id}/entries`, {
        params: { status, ...(q?.trim() ? { q: q.trim() } : {}) },
      })
      .then((r) => r.data),
  getSettlementBreakdown: (connectionId: number, entryId: number) =>
    api
      .get<TricountSettlementBreakdown>(
        `/tricount/${connectionId}/entries/${entryId}/breakdown`,
      )
      .then((r) => r.data),
  /** `covered`: what the transactions already chosen add up to, in the entry's currency. */
  getEntryCandidates: (entryId: number, q: string, covered?: number) =>
    api
      .get<TricountReviewCandidate[]>(`/tricount/entries/${entryId}/candidates`, {
        params: { covered, ...(q.trim() ? { q: q.trim() } : {}) },
      })
      .then((r) => r.data),
  matchEntry: (entryId: number, transactionIds: number[]) =>
    api.post(`/tricount/entries/${entryId}/match`, { transactionIds }),
  removeTransaction: (entryId: number, transactionId: number) =>
    api.delete(`/tricount/entries/${entryId}/transactions/${transactionId}`),
  unlinkEntry: (entryId: number) =>
    api.post(`/tricount/entries/${entryId}/unlink`),
  ignoreEntry: (entryId: number) =>
    api.post(`/tricount/entries/${entryId}/ignore`),
  applyBankAmount: (connectionId: number, entryId: number) =>
    api
      .post<TricountCorrectionResult>(
        `/tricount/${connectionId}/entries/${entryId}/apply-bank-amount`,
      )
      .then((r) => r.data),
  applyBankAmounts: (connectionId: number, entryIds: number[], maxDiffEur: number) =>
    api
      .post<TricountBulkCorrection>(`/tricount/${connectionId}/discrepancies/apply-bulk`, {
        entryIds,
        maxDiffEur,
      })
      .then((r) => r.data),
  deleteConnection: (id: number, deleteBudgetAccount = false) =>
    api.delete(`/tricount/connections/${id}`, {
      params: { deleteBudgetAccount },
    }),
}
