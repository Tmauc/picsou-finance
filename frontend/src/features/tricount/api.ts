import { api } from '@/lib/api-client'
import type {
  TricountConnection,
  TricountCreateRequest,
  TricountEntriesResponse,
  TricountEntryStatusFilter,
  TricountPreviewResponse,
  TricountReviewCandidate,
  TricountReviewItem,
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
  syncConnection: (id: number) =>
    api.post<TricountSyncSummary>(`/tricount/connections/${id}/sync`).then((r) => r.data),
  getReview: (id: number) =>
    api.get<TricountReviewItem[]>(`/tricount/connections/${id}/review`).then((r) => r.data),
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
  getEntryCandidates: (entryId: number, q?: string) =>
    api
      .get<TricountReviewCandidate[]>(`/tricount/entries/${entryId}/candidates`, {
        params: q?.trim() ? { q: q.trim() } : undefined,
      })
      .then((r) => r.data),
  matchEntry: (entryId: number, transactionId: number) =>
    api.post(`/tricount/entries/${entryId}/match`, { transactionId }),
  unlinkEntry: (entryId: number) =>
    api.post(`/tricount/entries/${entryId}/unlink`),
  ignoreEntry: (entryId: number) =>
    api.post(`/tricount/entries/${entryId}/ignore`),
  deleteConnection: (id: number, deleteBudgetAccount = false) =>
    api.delete(`/tricount/connections/${id}`, {
      params: { deleteBudgetAccount },
    }),
}
