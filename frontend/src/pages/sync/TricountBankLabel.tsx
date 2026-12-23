import { useMoney } from '@/hooks/use-money'
import type { BankRow } from './use-bank-label'

/** The charge and the cancellation behind a Swile complement. Nothing for another row. */
export function ComplementDetail({ row }: { row: BankRow }) {
  const money = useMoney()
  if (!row.complement) return null
  return (
    <p className="text-xs text-muted-foreground tabular-nums">
      {money.amount(row.complement.chargeAmount, row.currency)} −{' '}
      {money.amount(row.complement.refundAmount, row.currency)}
    </p>
  )
}
