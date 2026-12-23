import { renderHook } from '@testing-library/react'
import { describe, expect, it, vi } from 'vitest'
import { useCashWallet } from './cash'

vi.mock('@/features/accounts/hooks', () => ({
  // As `GET /api/accounts` answers: the flag is only there on the wallet.
  useAccounts: () => ({ data: [{ id: 1 }, { id: 2, isCashWallet: true }], isSuccess: true }),
}))

describe('useCashWallet', () => {
  it('finds the wallet by the flag the server sends', () => {
    expect(renderHook(() => useCashWallet()).result.current.wallet?.id).toBe(2)
  })
})
