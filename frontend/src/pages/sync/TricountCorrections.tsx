import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { AlertBanner } from '@/components/shared/AlertBanner'
import { CurrencyDisplay } from '@/components/shared/CurrencyDisplay'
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
import { Progress } from '@/components/ui/progress'
import { toCents, type TricountCorrection } from '@/features/tricount/gaps'
import { useCorrectTricountEntries } from '@/features/tricount/hooks'
import { formatApiError } from '@/lib/errors'
import { formatDate, formatDecimal, parseAmount } from '@/lib/utils'
import type { TricountBulkCorrection } from '@/types/api'

const LIMITS = [0.5, 1, 2]

/** Corrects at once every gap shown that is not wider than a limit. */
export function BulkCorrectionBar({
  corrections,
  disabled,
  onReview,
}: {
  corrections: TricountCorrection[]
  disabled: boolean
  onReview: (selected: TricountCorrection[], maxDiffEur: number) => void
}) {
  const { t } = useTranslation()
  const [limit, setLimit] = useState(LIMITS[0])
  const [typed, setTyped] = useState('')
  const selected = corrections.filter((c) => toCents(Math.abs(c.change)) <= toCents(limit))
  const label = (value: number) =>
    t('sync.tricount.corrections.limitValue', { value: formatDecimal(value, 2) })

  return (
    <div className="flex flex-wrap items-center gap-2 rounded-xl border border-border/60 bg-muted/20 p-3">
      <div
        role="group"
        aria-label={t('sync.tricount.corrections.limitLabel')}
        className="flex flex-wrap items-center gap-2"
      >
        {LIMITS.map((value) => {
          const active = typed === '' && limit === value
          return (
            <Button
              key={value}
              type="button"
              size="sm"
              variant={active ? 'default' : 'outline'}
              aria-pressed={active}
              onClick={() => {
                setTyped('')
                setLimit(value)
              }}
            >
              {label(value)}
            </Button>
          )
        })}
        <NumericInput
          value={typed}
          onChange={(e) => {
            setTyped(e.target.value)
            setLimit(e.target.value === '' ? LIMITS[0] : parseAmount(e.target.value) || 0)
          }}
          aria-label={t('sync.tricount.corrections.otherLimit')}
          placeholder={t('sync.tricount.corrections.otherLimitPlaceholder')}
          className="w-28"
        />
      </div>
      <Button
        type="button"
        size="sm"
        className="h-auto min-h-8 whitespace-normal sm:ml-auto"
        disabled={disabled || selected.length === 0}
        onClick={() => onReview(selected, limit)}
      >
        {t('sync.tricount.corrections.bulkAction', { count: selected.length, limit: label(limit) })}
      </Button>
    </div>
  )
}

/** Shows what will change on the real Tricount, then changes it. */
export function CorrectionDialog({
  connectionId,
  corrections,
  maxDiffEur,
  onClose,
}: {
  connectionId: number
  corrections: TricountCorrection[]
  /** Set for a batch: the server refuses a gap that has become wider since. */
  maxDiffEur?: number
  onClose: () => void
}) {
  const { t } = useTranslation()
  const mutation = useCorrectTricountEntries()
  const [done, setDone] = useState(0)
  const [result, setResult] = useState<TricountBulkCorrection | null>(null)
  const [error, setError] = useState<string | null>(null)
  const running = mutation.isPending
  const count = corrections.length
  const copayerTotal =
    corrections.reduce((sum, c) => sum + toCents(c.copayerChange), 0) / 100
  const describe = (entryId: number) =>
    corrections.find((c) => c.entry.id === entryId)?.entry.description

  async function apply() {
    setError(null)
    setDone(0)
    try {
      const outcome = await mutation.mutateAsync({
        connectionId,
        entryIds: corrections.map((c) => c.entry.id),
        maxDiffEur,
        onProgress: setDone,
      })
      setResult(outcome)
      if (outcome.interruption) setError(formatApiError(outcome.interruption, t))
    } catch (err) {
      setError(formatApiError(err, t))
    }
  }

  return (
    <Dialog open onOpenChange={(open) => !open && !running && onClose()}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>{t('sync.tricount.corrections.title', { count })}</DialogTitle>
          <DialogDescription>{t('sync.tricount.corrections.description')}</DialogDescription>
        </DialogHeader>

        {result ? (
          <div role="status" className="space-y-2 text-sm">
            <p className="font-medium">
              {t('sync.tricount.corrections.corrected', { count: result.succeeded.length })},{' '}
              {t('sync.tricount.corrections.errors', { count: result.failed.length })}
            </p>
            {result.failed.length > 0 && (
              <ul className="max-h-72 space-y-1 overflow-y-auto">
                {result.failed.map((failure) => (
                  <li key={failure.entryId} className="break-words">
                    {t('common.labelColon', { label: describe(failure.entryId) })} {failure.error}
                  </li>
                ))}
              </ul>
            )}
          </div>
        ) : (
          <div className="space-y-3">
            {corrections.some((c) => c.change > 0) && (
              <AlertBanner variant="bordered">
                {t('sync.tricount.corrections.partialWarning')}
              </AlertBanner>
            )}
            <ul className="max-h-72 space-y-2 overflow-y-auto">
              {corrections.map(({ entry, newAmount, copayerChange }) => (
                <li
                  key={entry.id}
                  className="space-y-0.5 rounded-lg border border-border/60 bg-muted/20 px-3 py-2 text-sm"
                >
                  <p className="font-medium break-words">{entry.description}</p>
                  <p className="text-muted-foreground">{formatDate(entry.entryDate)}</p>
                  <p>
                    <CurrencyDisplay value={entry.totalAmount} currency={entry.currency} />
                    <span aria-hidden="true"> → </span>
                    <span className="sr-only"> {t('sync.tricount.corrections.becomes')} </span>
                    <span className="font-semibold">
                      <CurrencyDisplay value={newAmount} currency={entry.currency} />
                    </span>
                  </p>
                  <p>
                    {t('common.labelColon', { label: t('sync.tricount.corrections.copayerShare') })}{' '}
                    <CurrencyDisplay value={copayerChange} currency="EUR" showSign />
                  </p>
                </li>
              ))}
            </ul>
            <p className="text-sm">
              {t('common.labelColon', { label: t('sync.tricount.corrections.netImpact') })}{' '}
              <span className="font-semibold">
                <CurrencyDisplay value={copayerTotal} currency="EUR" showSign />
              </span>
            </p>
            {running && count > 1 && (
              <div role="status" className="space-y-1 text-sm">
                <p>{t('sync.tricount.corrections.progress', { done, total: count })}</p>
                <Progress
                  value={(done / count) * 100}
                  aria-label={t('sync.tricount.corrections.progress', { done, total: count })}
                />
              </div>
            )}
          </div>
        )}

        {error && (
          <AlertBanner variant="bordered" role="alert">
            {error}
          </AlertBanner>
        )}

        <DialogFooter>
          {result ? (
            <Button type="button" onClick={onClose}>
              {t('common.close')}
            </Button>
          ) : (
            <>
              <Button type="button" variant="outline" disabled={running} onClick={onClose}>
                {t('common.cancel')}
              </Button>
              <Button type="button" disabled={running} onClick={() => void apply()}>
                {t('sync.tricount.corrections.confirm', { count })}
              </Button>
            </>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
