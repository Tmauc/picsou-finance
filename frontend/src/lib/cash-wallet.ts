import type { Account } from '@/types/api'

/** The « Liquide » account that cash withdrawals feed, marked by the backend. */
export function isCashWallet(account: Pick<Account, 'externalAccountId'>): boolean {
  return account.externalAccountId?.startsWith('picsou:cash:') ?? false
}

/** A bank label of cash taken out, as the backend reads it. */
export function isWithdrawalLabel(label: string): boolean {
  return (
    /(^atm\b|\b(retrait|dab)\b)/i.test(label) &&
    !/\b(vir|virements?|frais|commission|solde)\b/i.test(label)
  )
}
