import { useInvalidatingMutation } from '@/hooks/use-invalidating-mutation'
import { useAccounts } from '@/features/accounts/hooks'
import { api } from '@/lib/api-client'
import { isCashWallet } from '@/lib/cash-wallet'
import { tricountKeys } from './hooks'

const INVALIDATES = [tricountKeys.all, ['accounts'], ['account'], ['budget']]

/** The member's own cash wallet, and whether the answer is in. */
export function useCashWallet() {
  const { data, isSuccess } = useAccounts()
  return { wallet: data?.find(isCashWallet), isLoaded: isSuccess }
}

export function useActivateCashWallet() {
  return useInvalidatingMutation({
    mutationFn: () => api.post('/cash-wallet'),
    invalidates: INVALIDATES,
  })
}

export function usePayInCash() {
  return useInvalidatingMutation({
    mutationFn: (entryId: number) => api.post(`/tricount/entries/${entryId}/cash`),
    invalidates: INVALIDATES,
    awaitRefresh: true,
  })
}

export function useCountCash() {
  return useInvalidatingMutation({
    mutationFn: (amount: number) => api.post('/cash-wallet/count', { amount }),
    invalidates: INVALIDATES,
    awaitRefresh: true,
  })
}
