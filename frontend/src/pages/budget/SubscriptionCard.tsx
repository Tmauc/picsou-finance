import { useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ArrowDownLeft, ArrowUpRight, Check, DotsThree, PencilSimple, Trash, TrendUp, X } from '@phosphor-icons/react'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { ConfirmDialog } from '@/components/shared/ConfirmDialog'
import { CurrencyDisplay } from '@/components/shared/CurrencyDisplay'
import { MerchantAvatar } from '@/components/shared/MerchantAvatar'
import {
  useBudgetSettings,
  useConfirmRecurring,
  useDeleteRecurring,
  useIgnoreRecurring,
  useMerchantLogoUrl,
} from '@/features/budget/hooks'
import { formatApiError } from '@/lib/errors'
import { POSITIVE_AMOUNT_CLASS, signedAmountClass } from '@/lib/money'
import { cn, formatDate, formatPercent, getLocale } from '@/lib/utils'
import { formatBankLabel } from '@/lib/bank-label'
import { useMoney } from '@/hooks/use-money'
import type { RecurringSeries } from '@/types/api'
import { RenewalBadge } from './RenewalBadge'
import { daysToRenewal } from './recurring-summary'
import { CADENCE_LABEL_KEY, RUNTIME_STATUS_META, STATUS_LABEL_KEY } from './budget-meta'
import { RecurringForm } from './RecurringForm'

/**
 * One detected or declared recurring series, rendered in the calm 1.2.1 visual language:
 * monochrome directional tile, cleaned French/bank label, actionable status badges only,
 * tabular amount, and quiet confirm / ignore / edit / delete actions.
 */
export function SubscriptionCard({ series }: { series: RecurringSeries }) {
  const money = useMoney()
  const { t, i18n } = useTranslation()
  const confirm = useConfirmRecurring()
  const ignore = useIgnoreRecurring()
  const remove = useDeleteRecurring()
  const [editOpen, setEditOpen] = useState(false)
  const { data: budgetSettings } = useBudgetSettings()
  const logoUrlFor = useMerchantLogoUrl()
  const showMerchantLogo = budgetSettings?.logoFetchEnabled ?? false
  const [deleteOpen, setDeleteOpen] = useState(false)
  const [deleteError, setDeleteError] = useState<string | null>(null)
  const busy = confirm.isPending || ignore.isPending || remove.isPending
  const locale = i18n?.resolvedLanguage ?? i18n?.language ?? getLocale()

  async function handleConfirmDelete() {
    setDeleteError(null)
    try {
      await remove.mutateAsync(series.id)
      setDeleteOpen(false)
    } catch (err) {
      setDeleteError(formatApiError(err, t))
    }
  }

  const { title, detail } = formatBankLabel(series.label, locale, (key, opts) => t(key, opts))
  const isIncome = series.expectedAmount > 0
  const showStatusBadge = series.status !== 'CONFIRMED'
  const statusVariant = series.status === 'SUGGESTED' ? 'secondary' : 'outline'
  const renewalDays = useMemo(
    () => (series.status === 'CONFIRMED' ? daysToRenewal(series, new Date()) : null),
    [series],
  )
  // The renewal badge already says when: "due soon" would only repeat it.
  const runtime = series.runtimeStatus !== 'SCHEDULED' && renewalDays == null ? RUNTIME_STATUS_META[series.runtimeStatus] : null
  const showPriceChange = series.priceChangedAt != null && series.previousAmount != null
  const isShared =
    series.sharePercent != null && series.sharePercent < 100 && series.rawAmount != null
  const shareLabel = isShared
    ? formatPercent(series.sharePercent!, {
        fractionDigits: Number.isInteger(series.sharePercent!) ? 0 : 1,
      })
    : null
  const confidencePct = series.confidence != null
    ? formatPercent(series.confidence * 100, { fractionDigits: 0 })
    : null

  const metaParts: string[] = [t(CADENCE_LABEL_KEY[series.cadence])]
  if (series.nextDueDate) {
    metaParts.push(
      t('budget.recurring.nextDueShort', {
        date: formatDate(series.nextDueDate, getLocale()),
      }),
    )
  }
  if (detail) {
    metaParts.push(detail)
  }

  return (
    <div className="flex flex-wrap items-center gap-x-3 gap-y-2 py-3.5 first:pt-0 last:pb-0">
      {showMerchantLogo ? (
        <MerchantAvatar
          label={title}
          color={series.merchantColor}
          monogram={series.merchantMonogram}
          logoUrl={logoUrlFor(series.merchantBrandId)}
          size="md"
          shape="rounded"
        />
      ) : (
        <div className="flex size-9 shrink-0 items-center justify-center rounded-lg bg-muted/60 text-foreground">
          {isIncome
            ? <ArrowDownLeft className={cn('size-4', POSITIVE_AMOUNT_CLASS)} aria-hidden="true" />
            : <ArrowUpRight className="size-4 text-muted-foreground" aria-hidden="true" />}
        </div>
      )}

      <div className="min-w-0 flex-1 basis-48">
        <div className="flex flex-wrap items-center gap-2">
          <p className="truncate text-sm font-medium text-foreground" title={series.label}>
            {title}
          </p>
          {showStatusBadge && (
            <Badge variant={statusVariant}>{t(STATUS_LABEL_KEY[series.status])}</Badge>
          )}
          {runtime && (
            <Badge variant="outline" className={runtime.className}>
              {t(runtime.labelKey)}
            </Badge>
          )}
          {renewalDays != null && <RenewalBadge days={renewalDays} />}
          {series.priceChangeAmount != null && series.annualizedImpact != null && (
            <Badge
              variant="destructive"
              className="tabular-nums"
              title={t('budget.recurring.priceRiseHint', {
                percent: formatPercent(series.priceChangePercent ?? 0),
              })}
            >
              <TrendUp aria-hidden="true" />
              {t('budget.recurring.priceRise', {
                amount: money.amount(series.priceChangeAmount),
                yearly: money.amount(series.annualizedImpact),
              })}
            </Badge>
          )}
          {series.variable && (
            <Badge variant="outline">{t('budget.recurring.variable')}</Badge>
          )}
          {shareLabel != null && (
            <Badge variant="secondary" className="tabular-nums">
              {shareLabel}
            </Badge>
          )}
        </div>

        <p className="mt-0.5 truncate text-sm text-muted-foreground">
          {metaParts.join(' · ')}
        </p>

        {series.autoConfirmed && (
          <p className="mt-0.5 text-sm text-muted-foreground">
            {confidencePct != null
              ? t('budget.recurring.autoConfirmedConfident', { percent: confidencePct })
              : t('budget.recurring.activity.autoConfirmed')}
          </p>
        )}

        {showPriceChange && (
          <p className="mt-1 inline-flex items-center gap-1.5 text-sm text-destructive [word-spacing:normal]">
            <TrendUp className="size-3.5 shrink-0" aria-hidden="true" />
            <span>
              {t('budget.recurring.priceFromTo', {
                from: money.amount(Math.abs(series.previousAmount!)),
                to: money.amount(Math.abs(series.expectedAmount)),
              })}
            </span>
          </p>
        )}
      </div>

      <div className="ml-auto flex shrink-0 items-center gap-3">
        <div className="text-right">
          <span
            className={cn(
              'block text-sm font-semibold tabular-nums text-foreground',
              signedAmountClass(series.expectedAmount, { negative: 'neutral' }),
            )}
          >
            <CurrencyDisplay value={series.expectedAmount} showSign />
          </span>
          {isShared && (
            <span className="block text-xs text-muted-foreground tabular-nums">
              {t('budget.recurring.ofRawAmount', {
                amount: money.amount(Math.abs(series.rawAmount!)),
              })}
            </span>
          )}
        </div>

        <div className="flex items-center justify-end gap-0.5">
          {series.status === 'SUGGESTED' && (
            <>
              <Button
                type="button"
                size="icon"
                variant="ghost"
                className="size-8"
                disabled={busy}
                aria-label={t('budget.a11y.confirm', { name: series.label })}
                onClick={() => confirm.mutate(series.id)}
              >
                <Check className="size-4 text-emerald-700 dark:text-emerald-400" aria-hidden="true" />
              </Button>
              <Button
                type="button"
                size="icon"
                variant="ghost"
                className="size-8 text-muted-foreground hover:text-foreground"
                disabled={busy}
                aria-label={t('budget.a11y.ignore', { name: series.label })}
                onClick={() => ignore.mutate(series.id)}
              >
                <X className="size-4" aria-hidden="true" />
              </Button>
            </>
          )}
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <Button
                type="button"
                size="icon-sm"
                variant="ghost"
                className="text-muted-foreground hover:text-foreground"
                disabled={busy}
                aria-label={t('common.actionsFor', { name: title })}
              >
                <DotsThree className="size-4" aria-hidden="true" />
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              <DropdownMenuItem onSelect={() => setEditOpen(true)} disabled={busy}>
                <PencilSimple className="size-4" aria-hidden="true" />
                {t('common.edit')}
              </DropdownMenuItem>
              <DropdownMenuSeparator />
              {series.status === 'IGNORED' && (
                <>
                  <DropdownMenuItem onSelect={() => confirm.mutate(series.id)} disabled={busy}>
                    <Check className="size-4" aria-hidden="true" />
                    {t('common.confirm')}
                  </DropdownMenuItem>
                  <DropdownMenuSeparator />
                </>
              )}
              {series.status === 'CONFIRMED' && (
                <>
                  <DropdownMenuItem onSelect={() => ignore.mutate(series.id)} disabled={busy}>
                    <X className="size-4" aria-hidden="true" />
                    {t('budget.recurring.ignoreAction')}
                  </DropdownMenuItem>
                  <DropdownMenuSeparator />
                </>
              )}
              <DropdownMenuItem
                variant="destructive"
                onSelect={() => {
                  setDeleteError(null)
                  setDeleteOpen(true)
                }}
              >
                <Trash className="size-4" aria-hidden="true" />
                {t('common.delete')}
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      </div>

      {/* Mounted only while open, so the form reads the series as it is now each time. */}
      {editOpen && <RecurringForm open editing={series} onOpenChange={setEditOpen} />}

      <ConfirmDialog
        open={deleteOpen}
        onOpenChange={(open) => {
          if (!open && remove.isPending) return
          setDeleteOpen(open)
          if (!open) setDeleteError(null)
        }}
        title={t('budget.recurring.deleteTitle')}
        description={t('budget.recurring.deleteDescription', { name: title })}
        variant="destructive"
        loading={remove.isPending}
        error={deleteError ?? undefined}
        onConfirm={() => void handleConfirmDelete()}
      />
    </div>
  )
}
