import type { Account, AccountStatus } from '@/types/api'

export const ACCOUNT_STATUSES = ['ACTIVE', 'INACTIVE', 'CLOSED', 'ARCHIVED'] as const satisfies readonly AccountStatus[]

/** Still open at the bank, used or not: what totals, selectors and the main list show. */
export function isLiveAccount({ status }: Pick<Account, 'status'>): boolean {
  return status !== 'CLOSED' && status !== 'ARCHIVED'
}

/** In use: the only accounts worth a warning when their bank goes quiet. */
export function isActiveAccount({ status }: Pick<Account, 'status'>): boolean {
  return (status ?? 'ACTIVE') === 'ACTIVE'
}
