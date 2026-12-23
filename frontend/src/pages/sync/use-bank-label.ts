import { useTranslation } from 'react-i18next'
import { useMoney } from '@/hooks/use-money'
import type { TricountComplement } from '@/types/api'

export interface BankRow {
  description: string
  merchantLabel?: string | null
  amount: number
  currency: string
  complement?: TricountComplement | null
}

/** How a bank row is named: a Swile complement by what it cost, not by its charge's label. */
export function useBankLabel() {
  const { t } = useTranslation()
  const money = useMoney()
  return (row: BankRow) =>
    row.complement
      ? t('sync.tricount.links.swileComplement', {
          amount: money.amount(Math.abs(row.amount), row.currency),
        })
      : row.merchantLabel || row.description
}
