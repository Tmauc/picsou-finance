import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { NumericInput } from '@/components/shared/NumericInput'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Label } from '@/components/ui/label'
import { useCountCash } from '@/features/tricount/cash'
import { formatApiError } from '@/lib/errors'
import { parseAmount } from '@/lib/utils'

/** « Il me reste X € »: the cash wallet takes the amount counted in the pocket. */
export function CashCountButton() {
  const { t } = useTranslation()
  const count = useCountCash()
  const [open, setOpen] = useState(false)
  const [amount, setAmount] = useState('')
  const value = parseAmount(amount)
  const valid = amount.trim() !== '' && Number.isFinite(value) && value >= 0

  async function handleSubmit(event: React.FormEvent) {
    event.preventDefault()
    if (!valid) return
    try {
      await count.mutateAsync(value)
      setOpen(false)
      setAmount('')
      toast.success(t('accounts.cashCount.done'))
    } catch (err) {
      toast.error(formatApiError(err, t))
    }
  }

  return (
    <>
      <Button size="sm" variant="outline" onClick={() => setOpen(true)}>
        {t('accounts.cashCount.action')}
      </Button>
      <Dialog open={open} onOpenChange={setOpen}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{t('accounts.cashCount.action')}</DialogTitle>
            <DialogDescription>{t('accounts.cashCount.description')}</DialogDescription>
          </DialogHeader>
          <form onSubmit={handleSubmit} className="space-y-4">
            <div className="space-y-1">
              <Label htmlFor="cash-count">{t('accounts.cashCount.amount')}</Label>
              <NumericInput id="cash-count" value={amount} onChange={(e) => setAmount(e.target.value)} />
            </div>
            <DialogFooter>
              <Button type="button" variant="outline" onClick={() => setOpen(false)}>
                {t('common.cancel')}
              </Button>
              <Button type="submit" disabled={!valid || count.isPending}>
                {t('common.save')}
              </Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>
    </>
  )
}
