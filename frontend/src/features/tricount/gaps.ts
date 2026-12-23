import type { TricountEntryDetail } from '@/types/api'

export const toCents = (value: number) => Math.round(value * 100)

/** What transactions add up to, in cents; undefined when one is in another currency. */
export function centsIn(currency: string, transactions: { amount: number; currency: string }[]) {
  if (transactions.some((tx) => tx.currency !== currency)) return undefined
  return transactions.reduce((sum, tx) => sum + toCents(Math.abs(tx.amount)), 0)
}

/** An expense whose amount can become the one of its bank transactions, in its own currency. */
export interface TricountCorrection {
  entry: TricountEntryDetail
  newAmount: number
  /** Bank less Tricount, in euros. */
  change: number
  /** What the co-payer's part gains, in euros. The couple balance moves by as much. */
  copayerChange: number
}

/** Undefined for what the server would refuse: an income, or a payment in another currency. */
export function correctionOf(entry: TricountEntryDetail): TricountCorrection | undefined {
  const cents = centsIn(entry.currency, entry.matchedTransactions)
  if (!entry.gap || entry.entryType !== 'NORMAL' || !cents) return undefined
  // A shared payment is no single expense's amount.
  if (entry.sharedWith?.length) return undefined
  return {
    entry,
    newAmount: cents / 100,
    change: -entry.gap.amount,
    copayerChange: -entry.gap.balanceImpact,
  }
}

export type GapSort = 'largest' | 'smallest' | 'newest' | 'oldest'
export const GAP_SORTS: GapSort[] = ['largest', 'smallest', 'newest', 'oldest']

const gapSize = (entry: TricountEntryDetail) => Math.abs(entry.gap?.amount ?? 0)

const COMPARE: Record<GapSort, (a: TricountEntryDetail, b: TricountEntryDetail) => number> = {
  largest: (a, b) => gapSize(b) - gapSize(a),
  smallest: (a, b) => gapSize(a) - gapSize(b),
  newest: (a, b) => b.entryDate.localeCompare(a.entryDate),
  oldest: (a, b) => a.entryDate.localeCompare(b.entryDate),
}

export function sortGaps(entries: TricountEntryDetail[], sort: GapSort) {
  return [...entries].sort(COMPARE[sort])
}
