import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { Money } from '@phosphor-icons/react'
import { ConfirmDialog } from '@/components/shared/ConfirmDialog'
import { Button } from '@/components/ui/button'
import { useActivateCashWallet, useCashWallet, usePayInCash } from '@/features/tricount/cash'
import { isWithdrawalLabel } from '@/lib/cash-wallet'
import { formatApiError } from '@/lib/errors'
import type { TricountEntryDetail } from '@/types/api'

/** « Payé en liquide » / « Reçu en liquide »: on an entry to review or paid by a withdrawal. */
export function CashButton({ entry, disabled }: { entry: TricountEntryDetail; disabled: boolean }) {
  const { t } = useTranslation()
  const { wallet } = useCashWallet()
  const pay = usePayInCash()
  const linked = entry.matchedTransactions
  const offered =
    entry.matchStatus === 'NEEDS_REVIEW' ||
    (linked.some((tx) => isWithdrawalLabel(tx.description)) &&
      !linked.some((tx) => tx.accountId === wallet?.id))
  // Cash never completes a payment shared between expenses.
  if (!wallet || !offered || entry.sharedWith?.length) return null

  async function handleClick() {
    try {
      await pay.mutateAsync(entry.id)
      toast.success(t('sync.tricount.cash.recorded'))
    } catch (err) {
      toast.error(formatApiError(err, t))
    }
  }

  return (
    <Button
      type="button"
      variant="outline"
      size="sm"
      disabled={disabled || pay.isPending}
      onClick={() => void handleClick()}
    >
      <Money className="size-3.5" aria-hidden="true" />
      {t(entry.entryType === 'INCOME' ? 'sync.tricount.cash.received' : 'sync.tricount.cash.paid')}
    </Button>
  )
}

/** Offers to open the wallet while the member has none. */
export function CashWalletSetup() {
  const { t } = useTranslation()
  const { wallet, isLoaded } = useCashWallet()
  const activate = useActivateCashWallet()
  const [confirming, setConfirming] = useState(false)
  if (!isLoaded || wallet) return null

  async function handleConfirm() {
    try {
      await activate.mutateAsync()
      setConfirming(false)
      toast.success(t('sync.tricount.cash.activated'))
    } catch (err) {
      toast.error(formatApiError(err, t))
    }
  }

  return (
    <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-border/60 bg-muted/20 p-3">
      <p className="min-w-0 flex-1 basis-60 text-sm text-muted-foreground">
        {t('sync.tricount.cash.setupHint')}
      </p>
      <Button type="button" variant="outline" size="sm" onClick={() => setConfirming(true)}>
        <Money className="size-3.5" aria-hidden="true" />
        {t('sync.tricount.cash.activate')}
      </Button>
      <ConfirmDialog
        open={confirming}
        onOpenChange={setConfirming}
        title={t('sync.tricount.cash.activate')}
        description={t('sync.tricount.cash.activateDescription')}
        confirmLabel={t('sync.tricount.cash.activate')}
        loading={activate.isPending}
        onConfirm={() => void handleConfirm()}
      />
    </div>
  )
}
