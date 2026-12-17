import type { BudgetScope, Transaction } from '@/types/api'

type TransactionType = NonNullable<Transaction['txType']>

const TRANSACTION_TYPE_LABEL_KEYS = {
  DEPOSIT: 'accounts.deposit',
  WITHDRAWAL: 'accounts.withdrawal',
  BUY: 'accounts.buy',
  SELL: 'accounts.sell',
  DIVIDEND: 'accounts.dividend',
  FEE: 'accounts.fee',
} satisfies Record<TransactionType, string>

const CORUM_LIFE_OPERATION_TYPES = [
  'scheduledPayment',
  'subscription',
  'couponDetachment',
  'administrativeManagementCosts',
  'profitParticipation',
  'arbitrage',
]

/** The contract's payments: the only CORUM Life operations that count in the budget. */
const CORUM_LIFE_PAYMENT_TYPES = ['scheduledPayment', 'subscription']

/** The provider the backend writes on a synced CORUM account. */
const CORUM_PROVIDER = 'CORUM'

/**
 * CORUM Life contract operations are budget-neutral rows of a CORUM account or of a CORUM
 * operation type, synced coupons carrying a CORUM-LIFE-<CODE> ticker, or payments, which are
 * neither. Being budget-neutral alone is not enough: other rows are too, such as an
 * immediate-debit card's purchases (#667). A payment is recognised by CORUM's own type name, which
 * another source could also use, so only on a synced row of an account known to be CORUM's:
 * `accountProvider` is passed where the account is known (its own page), and elsewhere the row
 * keeps the description the sync wrote.
 */
export function isCorumLifeOperation(transaction: Transaction, accountProvider?: string | null): boolean {
  const onCorumAccount = accountProvider === CORUM_PROVIDER
  return (transaction.budgetNeutral === true && (onCorumAccount
      || (transaction.type != null && CORUM_LIFE_OPERATION_TYPES.includes(transaction.type))))
    // A manual BUY/SELL typed on a CORUM Life line keeps its own trade label.
    || (!transaction.isManual && (transaction.ticker?.startsWith('CORUM-LIFE-') ?? false))
    || (onCorumAccount && !transaction.isManual
      && transaction.type != null && CORUM_LIFE_PAYMENT_TYPES.includes(transaction.type))
}

/**
 * The label of a CORUM Life operation: its own translated type name, `unknown` for a type the
 * app has no wording for yet, and for a coupon the fund it detached from, so two coupons of one
 * date can be told apart.
 */
function corumLifeOperationLabel(transaction: Transaction, translate: (key: string) => string): string {
  const known = transaction.type != null && CORUM_LIFE_OPERATION_TYPES.includes(transaction.type)
  const label = translate(`accounts.corumLifeOperation.${known ? transaction.type : 'unknown'}`)
  const fund = transaction.type === 'couponDetachment' ? transaction.name?.trim() : null
  return fund ? `${label} ${fund}` : label
}

/** Builds a localized fallback only for manual instrument rows that have no display name. */
export function transactionDescription(
  transaction: Transaction,
  translate: (key: string) => string,
  accountProvider?: string | null,
): string {
  if (isCorumLifeOperation(transaction, accountProvider)) return corumLifeOperationLabel(transaction, translate)
  if (!transaction.isManual || !transaction.ticker?.trim() || transaction.name?.trim() || transaction.txType == null) {
    return transaction.description
  }

  return `${translate(TRANSACTION_TYPE_LABEL_KEYS[transaction.txType])} ${transaction.ticker}`
}

/**
 * Resolves the effective share percentage (< 100) to display on a transaction row,
 * matching `backend-rs/src/budget/lens.rs::Perimeter::share`:
 * - In `'joint'` or `'household'` scope, every row counts at 100%, so returns `null`.
 * - In `'me'` scope (or when omitted): prefers the backend-resolved `effectiveSharePercent`,
 *   falling back to `personalSharePercent`, and then to `accountSharePercent` if provided.
 *   An explicit `personalSharePercent` of 100 never falls back to a lower account share.
 * Returns `null` when the resolved share is >= 100 or unavailable.
 */
export function resolveDisplayedSharePercent(
  tx: Pick<Transaction, 'personalSharePercent' | 'effectiveSharePercent'>,
  scope?: BudgetScope,
  accountSharePercent?: number | null,
): number | null {
  if (scope === 'joint' || scope === 'household') {
    return null
  }
  const raw =
    tx.effectiveSharePercent != null
      ? tx.effectiveSharePercent
      : tx.personalSharePercent != null
        ? tx.personalSharePercent
        : accountSharePercent
  if (raw == null) return null
  const share = Number(raw)
  if (!Number.isFinite(share) || share >= 100) {
    return null
  }
  return share
}

/**
 * Applies a share percentage to a signed amount with HALF_UP rounding to cents
 * (midpoint away from zero), matching `backend-rs/src/budget/repo.rs::weigh_eur`.
 */
export function weighTransactionAmount(amount: number, sharePercent: number): number {
  if (amount === 0 || sharePercent === 0) return 0
  if (sharePercent === 100) return amount
  const scaled = Number((Math.abs(amount) * sharePercent).toFixed(6))
  const cents = Math.round(scaled)
  return Math.sign(amount) * (cents / 100)
}

export interface TransactionRowAmountDisplay {
  /** Primary signed amount displayed on the row. */
  displayAmount: number
  /** Share percentage (< 100) for the badge, or `null` when no share badge should be shown. */
  sharePercent: number | null
  /** Signed original total for the "of raw amount" caption, or `null` when not shared. */
  rawAmount: number | null
}

/**
 * Resolves the primary amount, share percentage badge, and raw total caption for a transaction
 * row in `TransactionRow`:
 * - Standard weighted rows (`effectiveSharePercent` / `personalSharePercent` / account share
 *   `< 100` in `'me'` scope): weights `tx.amount` via `weighTransactionAmount` and shows `tx.amount`
 *   as the raw total.
 * - Pre-split co-payer rows (`sharedTotalAmount` + `sharedSharePercent < 100` in `'me'` scope,
 *   e.g. Tricount `IMPORTED_CO_PAYER`): `tx.amount` is ALREADY the member's personal share, so it
 *   is displayed as-is (NEVER weighted again) alongside `sharedSharePercent` and `sharedTotalAmount`.
 * - `'joint'` / `'household'` scopes or unshared rows: displays `tx.amount` with no badge/caption.
 */
export function resolveTransactionRowDisplay(
  tx: Pick<
    Transaction,
    'amount' | 'personalSharePercent' | 'effectiveSharePercent' | 'sharedTotalAmount' | 'sharedSharePercent'
  >,
  scope?: BudgetScope,
  accountSharePercent?: number | null,
): TransactionRowAmountDisplay {
  const effectiveShare = resolveDisplayedSharePercent(tx, scope, accountSharePercent)
  if (effectiveShare != null) {
    return {
      displayAmount: weighTransactionAmount(tx.amount, effectiveShare),
      sharePercent: effectiveShare,
      rawAmount: tx.amount,
    }
  }

  if (
    scope !== 'joint' &&
    scope !== 'household' &&
    tx.sharedTotalAmount != null &&
    tx.sharedSharePercent != null
  ) {
    const share = Number(tx.sharedSharePercent)
    const total = Number(tx.sharedTotalAmount)
    if (Number.isFinite(share) && share >= 0 && share < 100 && Number.isFinite(total) && total !== 0) {
      return {
        displayAmount: tx.amount,
        sharePercent: share,
        rawAmount: total,
      }
    }
  }

  return {
    displayAmount: tx.amount,
    sharePercent: null,
    rawAmount: null,
  }
}
