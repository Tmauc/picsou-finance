import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { renderHook } from '@testing-library/react'
import type { ReactNode } from 'react'
import { describe, expect, it, vi } from 'vitest'
import { tricountApi } from './api'
import { useCorrectTricountEntries } from './hooks'

vi.mock('./api', () => ({ tricountApi: { applyBankAmounts: vi.fn() } }))

describe('useCorrectTricountEntries', () => {
  it('sends a long batch in parts, and keeps what was done when one fails', async () => {
    const client = new QueryClient()
    const { result } = renderHook(() => useCorrectTricountEntries(), {
      wrapper: ({ children }: { children: ReactNode }) => (
        <QueryClientProvider client={client}>{children}</QueryClientProvider>
      ),
    })
    const down = new Error('down')
    const send = vi.mocked(tricountApi.applyBankAmounts)
    send
      .mockResolvedValueOnce({ succeeded: [], failed: [{ entryId: 1, error: 'no' }] })
      .mockRejectedValueOnce(down)
    const onProgress = vi.fn()
    const entryIds = Array.from({ length: 60 }, (_, i) => i + 1)
    const request = { connectionId: 7, entryIds, maxDiffEur: 1, onProgress }

    const outcome = await result.current.mutateAsync(request)

    expect(outcome).toEqual({
      succeeded: [],
      failed: [{ entryId: 1, error: 'no' }],
      interruption: down,
    })
    expect(send.mock.calls.map(([, ids]) => ids.length)).toEqual([25, 25])
    expect(onProgress.mock.calls).toEqual([[25]])

    // Nothing done at all is an error like any other.
    send.mockRejectedValueOnce(down)
    await expect(result.current.mutateAsync(request)).rejects.toBe(down)
  })
})
