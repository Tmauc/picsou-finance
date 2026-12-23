import { useState } from 'react'
import type { TFunction } from 'i18next'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import {
  ArrowCounterClockwise,
  ArrowsClockwise,
  CaretDown,
  CaretRight,
  Check,
  LinkBreak,
  Link as LinkIcon,
  ListBullets,
  MagnifyingGlass,
  PencilSimple,
  Plus,
  Prohibit,
  Trash,
  X,
} from '@phosphor-icons/react'
import { AlertBanner } from '@/components/shared/AlertBanner'
import { CurrencyDisplay } from '@/components/shared/CurrencyDisplay'
import { ErrorState } from '@/components/shared/ErrorState'
import { ScrollStrip } from '@/components/shared/ScrollStrip'
import { NativeSelect } from '@/components/shared/NativeSelect'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import { ComplementDetail } from './TricountBankLabel'
import { CashButton, CashWalletSetup } from './TricountCash'
import { useBankLabel } from './use-bank-label'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Separator } from '@/components/ui/separator'
import { Skeleton } from '@/components/ui/skeleton'
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs'
import {
  centsIn,
  correctionOf,
  GAP_SORTS,
  sortGaps,
  toCents,
  type GapSort,
  type TricountCorrection,
} from '@/features/tricount/gaps'
import {
  useCreateTricountConnection,
  useHouseholdTricounts,
  useJoinHouseholdTricount,
  useDeleteTricountConnection,
  useIgnoreTricountEntry,
  useMatchTricountEntry,
  useRemoveTricountTransaction,
  useSyncTricountConnection,
  useTricountConnections,
  useTricountEntries,
  useTricountEntryCandidates,
  useTricountPreview,
  useTricountSettlementBreakdown,
  useUnlinkTricountEntry,
} from '@/features/tricount/hooks'
import { useMoney } from '@/hooks/use-money'
import { formatApiError } from '@/lib/errors'
import { formatDate, formatPercent } from '@/lib/utils'
import { BulkCorrectionBar, CorrectionDialog } from './TricountCorrections'
import type {
  TricountAmountGap,
  TricountConnection,
  TricountEntriesResponse,
  TricountEntryDetail,
  TricountEntryStatusFilter,
  TricountGapTotals,
  TricountComplement,
  TricountMatchStatus,
  TricountHouseholdAvailable,
  TricountPreviewResponse,
  TricountReviewCandidate,
  TricountSettlementBreakdownItem,
  TricountSharedEntry,
} from '@/types/api'

function formatSharePercent(pct: number): string {
  const rounded = Math.round(pct * 10) / 10
  return formatPercent(rounded, {
    fractionDigits: Number.isInteger(rounded) ? 0 : 1,
  })
}

function matchBadgeKey(status: TricountMatchStatus): string {
  switch (status) {
    case 'MATCHED_EXACT':
      return 'sync.tricount.entries.matchType.exact'
    case 'MATCHED_FUZZY':
      return 'sync.tricount.entries.matchType.fuzzy'
    case 'MATCHED_MANUAL':
      return 'sync.tricount.entries.matchType.manual'
    default:
      return 'sync.tricount.entries.matchType.manual'
  }
}

function breakdownItemBadgeLabel(
  item: TricountSettlementBreakdownItem,
  t: TFunction,
): string {
  const percent = formatSharePercent(item.sharePercent)
  if (item.entryType === 'INCOME') {
    return item.direction === 'CREDITED_TO_YOU'
      ? t('sync.tricount.breakdown.badgeIncomeCredited', { percent, payer: item.payerName })
      : t('sync.tricount.breakdown.badgeIncomeDeducted', { percent })
  }
  return item.direction === 'CREDITED_TO_YOU'
    ? t('sync.tricount.breakdown.badgeReimbursed', { percent })
    : t('sync.tricount.breakdown.badgeCopayerPaid', { percent, payer: item.payerName })
}

function SettlementBreakdownDialog({
  connectionId,
  entry,
  onClose,
}: {
  connectionId: number
  entry: TricountEntryDetail | null
  onClose: () => void
}) {
  const { t } = useTranslation()
  const { data, isLoading, isError, refetch } = useTricountSettlementBreakdown(
    connectionId,
    entry?.id ?? null,
  )

  const hasCarryover = data != null && Math.abs(data.carryoverDelta) >= 0.005

  return (
    <Dialog
      open={entry != null}
      onOpenChange={(open) => {
        if (!open) onClose()
      }}
    >
      <DialogContent size="lg">
        <DialogHeader>
          <DialogTitle>{t('sync.tricount.breakdown.title')}</DialogTitle>
          {data ? (
            <DialogDescription>
              {data.periodStart
                ? t('sync.tricount.breakdown.periodRange', {
                    start: formatDate(data.periodStart),
                    end: formatDate(data.periodEnd),
                  })
                : t('sync.tricount.breakdown.periodUntil', {
                    end: formatDate(data.periodEnd),
                  })}{' '}
              · {data.settlement.payerName} ·{' '}
              <CurrencyDisplay
                value={data.settlement.signedAmount}
                currency={data.settlement.currency}
                showSign
                colorBySign
                className="font-semibold"
              />
            </DialogDescription>
          ) : entry ? (
            <DialogDescription>
              {entry.description} · {formatDate(entry.entryDate)}
            </DialogDescription>
          ) : null}
        </DialogHeader>

        {isLoading && (
          <div className="space-y-3">
            <Skeleton className="h-20 w-full rounded-xl" />
            <Skeleton className="h-36 w-full rounded-xl" />
          </div>
        )}
        {!isLoading && isError && (
          <ErrorState
            message={t('sync.tricount.breakdown.error')}
            onRetry={() => void refetch()}
          />
        )}

        {!isLoading && !isError && data && (
          <div className="space-y-4">
            {/* Linked neutralized bank wire */}
            {data.settlement.matchedTransaction ? (
              <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border/60 bg-muted/20 px-3 py-2.5">
                <div className="min-w-0 flex-1 space-y-0.5">
                  <div className="flex flex-wrap items-center gap-1.5">
                    <span className="text-xs font-medium text-muted-foreground">
                      {t('sync.tricount.breakdown.linkedTransfer')}
                    </span>
                    {data.settlement.matchedTransaction.personalSharePercent === 0 && (
                      <Badge variant="secondary">
                        {t('sync.tricount.breakdown.neutralizedBadge')}
                      </Badge>
                    )}
                  </div>
                  <p className="truncate text-sm font-medium text-foreground">
                    {data.settlement.matchedTransaction.merchantLabel ||
                      data.settlement.matchedTransaction.description}
                  </p>
                  <p className="text-xs text-muted-foreground">
                    {formatDate(data.settlement.matchedTransaction.date)} ·{' '}
                    {data.settlement.matchedTransaction.accountName}
                  </p>
                </div>
                <CurrencyDisplay
                  value={data.settlement.matchedTransaction.amount}
                  currency={data.settlement.matchedTransaction.currency}
                  showSign
                  className="text-sm font-semibold text-foreground tabular-nums"
                />
              </div>
            ) : (
              <p className="text-xs text-muted-foreground">
                {t('sync.tricount.breakdown.noLinkedTransfer')}
              </p>
            )}

            {/* 3-4 figure math summary strip */}
            <div
              className={
                hasCarryover
                  ? 'grid grid-cols-1 gap-2 sm:grid-cols-2 lg:grid-cols-4'
                  : 'grid grid-cols-1 gap-2 sm:grid-cols-3'
              }
            >
              <div className="rounded-lg border border-border/60 bg-muted/20 px-3 py-2">
                <p className="text-xs text-muted-foreground">
                  {t('sync.tricount.breakdown.creditedToYou')}
                </p>
                <CurrencyDisplay
                  value={data.totalCreditedToYou}
                  currency={data.settlement.currency}
                  showSign
                  colorBySign
                  className="text-base font-semibold"
                />
              </div>
              <div className="rounded-lg border border-border/60 bg-muted/20 px-3 py-2">
                <p className="text-xs text-muted-foreground">
                  {t('sync.tricount.breakdown.paidByCopayer')}
                </p>
                <CurrencyDisplay
                  value={-data.totalPaidByCopayer}
                  currency={data.settlement.currency}
                  showSign
                  colorBySign
                  className="text-base font-semibold"
                />
              </div>
              <div className="rounded-lg border border-border/60 bg-muted/20 px-3 py-2">
                <p className="text-xs text-muted-foreground">
                  {t('sync.tricount.breakdown.periodNet')}
                </p>
                <CurrencyDisplay
                  value={data.periodNet}
                  currency={data.settlement.currency}
                  showSign
                  colorBySign
                  className="text-base font-semibold"
                />
              </div>
              {hasCarryover && (
                <div className="rounded-lg border border-border/60 bg-muted/20 px-3 py-2">
                  <p className="text-xs text-muted-foreground">
                    {t('sync.tricount.breakdown.carryoverDelta')}
                  </p>
                  <CurrencyDisplay
                    value={data.carryoverDelta}
                    currency={data.settlement.currency}
                    showSign
                    className="text-base font-semibold text-foreground"
                  />
                </div>
              )}
            </div>

            {/* Period itemized entries */}
            <div className="space-y-2">
              <p className="text-xs font-medium text-muted-foreground">
                {t('sync.tricount.breakdown.itemsTitle', { count: data.items.length })}
              </p>
              {data.items.length === 0 ? (
                <p className="py-2 text-sm text-muted-foreground">
                  {t('sync.tricount.breakdown.emptyItems')}
                </p>
              ) : (
                <div className="max-h-80 space-y-2 overflow-y-auto pr-1">
                  {data.items.map((item) => (
                    <div
                      key={item.entryId}
                      className="space-y-1.5 rounded-lg border border-border/60 bg-background px-3 py-2.5"
                    >
                      <div className="flex flex-wrap items-start justify-between gap-2">
                        <div className="min-w-0 flex-1 space-y-0.5">
                          <p className="text-sm font-medium break-words text-foreground">
                            {item.description}
                          </p>
                          <p className="text-xs text-muted-foreground">
                            {formatDate(item.entryDate)} ·{' '}
                            {t('common.labelColon', {
                              label: t('sync.tricount.breakdown.totalAmount'),
                            })}{' '}
                            <CurrencyDisplay
                              value={item.totalAmount}
                              currency={item.currency}
                              className="font-medium text-foreground tabular-nums"
                            />
                          </p>
                        </div>
                        <CurrencyDisplay
                          value={item.signedImpact}
                          currency={data.settlement.currency}
                          showSign
                          colorBySign
                          className="shrink-0 text-sm font-semibold tabular-nums"
                        />
                      </div>

                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <Badge
                          variant={item.direction === 'CREDITED_TO_YOU' ? 'secondary' : 'outline'}
                          className="h-auto max-w-full shrink whitespace-normal"
                        >
                          {breakdownItemBadgeLabel(item, t)}
                        </Badge>
                        {item.matchedTransaction && (
                          <span className="truncate text-xs text-muted-foreground">
                            {item.matchedTransaction.accountName} ·{' '}
                            {item.matchedTransaction.merchantLabel ||
                              item.matchedTransaction.description}{' '}
                            ({formatDate(item.matchedTransaction.date)})
                          </span>
                        )}
                      </div>
                    </div>
                  ))}
                </div>
              )}
            </div>
          </div>
        )}

        <DialogFooter>
          <Button type="button" variant="outline" onClick={onClose}>
            {t('common.close')}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

/** A transaction of the entry, linked already or picked from the candidates. */
interface ChosenTransaction {
  id: number
  description: string
  merchantLabel?: string | null
  date: string
  accountName: string
  amount: number
  currency: string
  complement?: TricountComplement | null
  /** The other expenses this transaction pays. */
  sharedWith?: TricountSharedEntry[]
}

function chosenFromCandidate(cand: TricountReviewCandidate): ChosenTransaction {
  return { ...cand, id: cand.transactionId, sharedWith: cand.linkedTo }
}

/** What other expenses take of these transactions, in cents; undefined in another currency. */
function takenCents(currency: string, transactions: { sharedWith?: TricountSharedEntry[] }[]) {
  const others = new Map(
    transactions.flatMap((tx) => tx.sharedWith ?? []).map((other) => [other.entryId, other]),
  )
  return centsIn(
    currency,
    [...others.values()].map((other) => ({ amount: other.totalAmount, currency: other.currency })),
  )
}

/** « Amazon, 16,50 € », one per expense paid by the same payment. */
function useSharedList() {
  const money = useMoney()
  return (entries: TricountSharedEntry[]) =>
    entries.map((e) => `${e.description}, ${money.amount(e.totalAmount, e.currency)}`).join(' · ')
}

/** A gap under five cents is a rounding, as for the server. */
const GAP_CENTS = 5

function LinkDialog({
  entry,
  onClose,
  onSave,
  busy,
}: {
  entry: TricountEntryDetail
  onClose: () => void
  onSave: (entryId: number, transactionIds: number[]) => Promise<void>
  busy: boolean
}) {
  const { t } = useTranslation()
  const bankLabel = useBankLabel()
  const [search, setSearch] = useState('')
  const [chosen, setChosen] = useState<ChosenTransaction[]>(() => entry.matchedTransactions)
  const money = useMoney()
  const sharedList = useSharedList()
  const chosenCents = centsIn(entry.currency, chosen)
  const othersCents = takenCents(entry.currency, chosen)
  const remaining =
    chosenCents == null || othersCents == null
      ? undefined
      : (toCents(entry.totalAmount) - (chosenCents - othersCents)) / 100
  const { data, isLoading, isError, refetch } = useTricountEntryCandidates(
    entry.id,
    search,
    chosenCents == null ? undefined : chosenCents / 100,
  )
  const candidates = data?.filter((cand) => !chosen.some((tx) => tx.id === cand.transactionId))
  const unchanged =
    chosen.length === entry.matchedTransactions.length &&
    // A charge linked alone, then chosen again with its cancellation, is a change.
    chosen.every((tx) =>
      entry.matchedTransactions.some(
        (linked) => linked.id === tx.id && !linked.complement === !tx.complement,
      ),
    )

  function completes(cand: TricountReviewCandidate) {
    if (chosen.length === 0 || remaining == null || cand.currency !== entry.currency) return false
    const left = takenCents(entry.currency, [...chosen, chosenFromCandidate(cand)])
    if (left == null || othersCents == null) return false
    const brings = toCents(Math.abs(cand.amount)) - (left - othersCents)
    return Math.abs(toCents(remaining) - brings) < GAP_CENTS
  }

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose()
      }}
    >
      <DialogContent size="md">
        <DialogHeader>
          <DialogTitle>{t('sync.tricount.entries.remapTitle')}</DialogTitle>
          <DialogDescription>
            {entry.description} · {formatDate(entry.entryDate)} ·{' '}
            <CurrencyDisplay value={entry.totalAmount} currency={entry.currency} />
          </DialogDescription>
        </DialogHeader>

        <div className="space-y-3">
          <section className="space-y-2" aria-label={t('sync.tricount.links.chosen')}>
            <div className="flex flex-wrap items-center justify-between gap-2">
              <p className="text-sm font-medium">{t('sync.tricount.links.chosen')}</p>
              {remaining != null && (
                <p className="text-sm tabular-nums" aria-live="polite">
                  {t('common.labelColon', {
                    label: t(
                      remaining < 0
                        ? 'sync.tricount.links.exceeds'
                        : 'sync.tricount.links.remaining',
                    ),
                  })}{' '}
                  <CurrencyDisplay
                    value={Math.abs(remaining)}
                    currency={entry.currency}
                    className="font-semibold"
                  />
                </p>
              )}
            </div>
            {chosen.length === 0 && (
              <p className="text-sm text-muted-foreground">{t('sync.tricount.links.none')}</p>
            )}
            {chosen.map((tx) => (
              <div
                key={tx.id}
                className="flex items-center justify-between gap-2 rounded-lg border border-border/60 bg-background px-3 py-2"
              >
                <div className="min-w-0 flex-1">
                  <p className={tx.complement ? 'text-sm font-medium text-foreground break-words' : 'truncate text-sm font-medium text-foreground'}>{bankLabel(tx)}</p>
                  <ComplementDetail row={tx} />
                  <p className="text-xs text-muted-foreground">
                    {formatDate(tx.date)} · {tx.accountName}
                  </p>
                </div>
                <CurrencyDisplay
                  value={tx.amount}
                  currency={tx.currency}
                  showSign
                  className="text-sm font-semibold tabular-nums"
                />
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-sm"
                  disabled={busy}
                  aria-label={t('sync.tricount.links.remove', { label: bankLabel(tx) })}
                  onClick={() => setChosen(chosen.filter((other) => other.id !== tx.id))}
                >
                  <X className="size-3.5" aria-hidden="true" />
                </Button>
              </div>
            ))}
          </section>

          <div className="space-y-1.5">
            <Label htmlFor="tricount-remap-search">{t('sync.tricount.entries.remapSearchLabel')}</Label>
            <Input
              id="tricount-remap-search"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder={t('sync.tricount.entries.remapSearchPlaceholder')}
            />
          </div>

          {isLoading && <Skeleton className="h-24 w-full rounded-xl" />}
          {!isLoading && isError && (
            <ErrorState message={t('sync.tricount.review.error')} onRetry={() => void refetch()} />
          )}
          {!isLoading && !isError && candidates && candidates.length === 0 && (
            <p className="text-sm text-muted-foreground">
              {t('sync.tricount.entries.remapEmpty')}
            </p>
          )}
          {!isLoading && !isError && candidates && candidates.length > 0 && (
            <div className="max-h-72 space-y-2 overflow-y-auto pr-1">
              {candidates.map((cand) => (
                <div
                  key={cand.transactionId}
                  className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border/60 bg-muted/20 px-3 py-2"
                >
                  <div className="min-w-0 flex-1">
                    <p className={cand.complement ? 'text-sm font-medium text-foreground break-words' : 'truncate text-sm font-medium text-foreground'}>
                      {bankLabel(cand)}
                    </p>
                    <ComplementDetail row={cand} />
                    <p className="text-xs text-muted-foreground">
                      {formatDate(cand.date)} · {cand.accountName} ·{' '}
                      {t('common.labelColon', { label: t('sync.tricount.review.resultingShare') })}{' '}
                      <CurrencyDisplay
                        value={cand.resultingPersonalAmount}
                        currency={cand.currency}
                        showSign
                        className="font-medium text-foreground tabular-nums"
                      />{' '}
                      ({formatSharePercent(cand.resultingPersonalSharePercent)})
                    </p>
                    {cand.linkedTo && cand.linkedTo.length > 0 && (
                      <p className="text-xs break-words text-muted-foreground">
                        {t('sync.tricount.links.linkedTo', { list: sharedList(cand.linkedTo) })}
                        {cand.remainingAmount != null && (
                          <span className="block tabular-nums">
                            {t('sync.tricount.links.leftOver', {
                              amount: money.amount(cand.remainingAmount, 'EUR'),
                            })}
                          </span>
                        )}
                      </p>
                    )}
                    {completes(cand) && (
                      <Badge variant="secondary" className="mt-1">
                        {t('sync.tricount.links.exactComplement')}
                      </Badge>
                    )}
                  </div>
                  <div className="flex shrink-0 items-center gap-2">
                    <CurrencyDisplay
                      value={cand.amount}
                      currency={cand.currency}
                      showSign
                      className="text-sm font-semibold tabular-nums"
                    />
                    <Button
                      type="button"
                      variant="outline"
                      size="sm"
                      disabled={busy}
                      onClick={() => setChosen([...chosen, chosenFromCandidate(cand)])}
                    >
                      <Plus className="size-3.5" aria-hidden="true" />
                      {t('sync.tricount.links.add')}
                    </Button>
                  </div>
                </div>
              ))}
            </div>
          )}
        </div>

        <DialogFooter>
          <Button type="button" variant="outline" onClick={onClose}>
            {t('common.cancel')}
          </Button>
          <Button
            type="button"
            disabled={busy || chosen.length === 0 || unchanged}
            onClick={() => void onSave(entry.id, chosen.map((tx) => tx.id))}
          >
            <LinkIcon className="size-3.5" aria-hidden="true" />
            {t('sync.tricount.links.save', { count: chosen.length })}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

type GapFilter = 'all' | 'tricountAboveBank' | 'bankAboveTricount'

function inGapFilter(entry: TricountEntryDetail, filter: GapFilter) {
  if (filter === 'all' || !entry.gap) return true
  return filter === 'tricountAboveBank' ? entry.gap.amount > 0 : entry.gap.amount < 0
}

function GapFilterPills({
  summary,
  value,
  onChange,
}: {
  summary: TricountEntriesResponse['gapSummary']
  value: GapFilter
  onChange: (next: GapFilter) => void
}) {
  const { t } = useTranslation()
  const options: { id: GapFilter; totals: TricountGapTotals }[] = [
    { id: 'all', totals: summary },
    { id: 'tricountAboveBank', totals: summary.tricountAboveBank },
    { id: 'bankAboveTricount', totals: summary.bankAboveTricount },
  ]
  return (
    <div role="group" aria-label={t('sync.tricount.gaps.filterLabel')} className="flex flex-wrap gap-2">
      {options.map(({ id, totals }) => (
        <Button
          key={id}
          type="button"
          size="sm"
          variant={value === id ? 'default' : 'outline'}
          aria-pressed={value === id}
          className="h-auto min-h-8 whitespace-normal"
          onClick={() => onChange(id)}
        >
          {t(`sync.tricount.gaps.filters.${id}`, { count: totals.count })}
        </Button>
      ))}
    </div>
  )
}

/** The gap over the entries of a filter, and what it does to the couple balance. */
function GapSummary({ summary, filter }: { summary: TricountGapTotals; filter: GapFilter }) {
  const { t } = useTranslation()
  return (
    <div className="space-y-2 rounded-xl border border-border/60 bg-muted/20 p-3">
      <dl className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        <div>
          <dt className="text-sm text-muted-foreground">{t('sync.tricount.gaps.total')}</dt>
          <dd className="text-lg font-semibold">
            <CurrencyDisplay value={summary.amount} currency="EUR" showSign />
          </dd>
        </div>
        <div>
          <dt className="text-sm text-muted-foreground">{t('sync.tricount.gaps.impact')}</dt>
          <dd className="text-lg font-semibold">
            <CurrencyDisplay value={summary.balanceImpact} currency="EUR" showSign />{' '}
            {summary.balanceImpact !== 0 && (
              <span className="text-sm font-normal text-muted-foreground">
                {t(
                  summary.balanceImpact > 0
                    ? 'sync.tricount.gaps.inYourFavour'
                    : 'sync.tricount.gaps.inCopayerFavour',
                )}
              </span>
            )}
          </dd>
        </div>
      </dl>
      <p className="text-sm text-muted-foreground">{t(`sync.tricount.gaps.hints.${filter}`)}</p>
    </div>
  )
}

function GapLine({ entry, gap }: { entry: TricountEntryDetail; gap: TricountAmountGap }) {
  const { t } = useTranslation()
  const money = useMoney()
  const signed = (value: number) => `${value > 0 ? '+' : ''}${money.amount(value, 'EUR')}`
  return (
    <p className="text-sm tabular-nums">
      {t('sync.tricount.gaps.line', {
        tricount:
          gap.tricountAmount != null
            ? money.amount(gap.tricountAmount, 'EUR')
            : money.amount(entry.totalAmount, entry.currency),
        bank: money.amount(gap.bankAmount, 'EUR'),
      })}{' '}
      →{' '}
      <span className="font-semibold">
        {t('sync.tricount.gaps.lineGap', {
          gap: signed(gap.amount),
          impact: signed(gap.balanceImpact),
        })}
      </span>
    </p>
  )
}

function EntriesInspector({
  conn,
  statusFilter,
  onStatusFilterChange,
}: {
  conn: TricountConnection
  statusFilter: TricountEntryStatusFilter
  onStatusFilterChange: (next: TricountEntryStatusFilter) => void
}) {
  const { t } = useTranslation()
  const bankLabel = useBankLabel()
  const sharedList = useSharedList()
  const [searchQuery, setSearchQuery] = useState('')
  const [editedEntry, setEditedEntry] = useState<TricountEntryDetail | null>(null)
  const [gapFilter, setGapFilter] = useState<GapFilter>('all')
  const [gapSort, setGapSort] = useState<GapSort>('largest')
  const [correcting, setCorrecting] = useState<{
    corrections: TricountCorrection[]
    maxDiffEur?: number
  } | null>(null)
  const [breakdownEntry, setBreakdownEntry] = useState<TricountEntryDetail | null>(null)

  const { data, isPending, isPlaceholderData, isError, refetch } = useTricountEntries(
    conn.id,
    statusFilter,
    searchQuery,
    true,
  )
  const isLoading = isPending || isPlaceholderData
  const matchMutation = useMatchTricountEntry()
  const unlinkMutation = useUnlinkTricountEntry()
  const ignoreMutation = useIgnoreTricountEntry()
  const removeMutation = useRemoveTricountTransaction()
  const busy =
    matchMutation.isPending ||
    unlinkMutation.isPending ||
    ignoreMutation.isPending ||
    removeMutation.isPending

  const counts = data?.counts ?? {
    all:
      conn.needsReviewCount +
      conn.matchedCount +
      conn.coPayerImportedCount +
      conn.settlementCount +
      conn.ignoredCount,
    needsReview: conn.needsReviewCount,
    matched: conn.matchedCount,
    coPayerImported: conn.coPayerImportedCount,
    settlement: conn.settlementCount,
    ignored: conn.ignoredCount,
    gaps: 0,
  }
  const listed = data?.entries ?? []
  const entries =
    statusFilter === 'GAP'
      ? sortGaps(listed.filter((entry) => inGapFilter(entry, gapFilter)), gapSort)
      : listed

  async function handleLink(entryId: number, transactionIds: number[]) {
    try {
      await matchMutation.mutateAsync({ entryId, transactionIds })
      setEditedEntry(null)
      toast.success(t('sync.tricount.review.linked'))
    } catch (err) {
      toast.error(formatApiError(err, t))
    }
  }

  async function handleRemove(entryId: number, transactionId: number) {
    try {
      await removeMutation.mutateAsync({ entryId, transactionId })
      toast.success(t('sync.tricount.links.removed'))
    } catch (err) {
      toast.error(formatApiError(err, t))
    }
  }

  async function handleUnlink(entryId: number, isRestore = false) {
    try {
      await unlinkMutation.mutateAsync(entryId)
      toast.success(
        isRestore ? t('sync.tricount.entries.restored') : t('sync.tricount.entries.unlinked'),
      )
    } catch (err) {
      toast.error(formatApiError(err, t))
    }
  }

  async function handleIgnore(entryId: number) {
    try {
      await ignoreMutation.mutateAsync(entryId)
      toast.success(t('sync.tricount.review.ignored'))
    } catch (err) {
      toast.error(formatApiError(err, t))
    }
  }

  return (
    <div className="space-y-3 pt-2">
      <CashWalletSetup />
      {/* Filter tabs + search */}
      <div className="space-y-2.5">
        <ScrollStrip activeKey={statusFilter}>
          <Tabs
            value={statusFilter}
            onValueChange={(v) => onStatusFilterChange(v as TricountEntryStatusFilter)}
          >
            <TabsList className="w-max flex-nowrap">
              <TabsTrigger value="NEEDS_REVIEW" className="min-w-0 flex-none whitespace-nowrap px-2.5">
                {t('sync.tricount.entries.tabNeedsReview', { count: counts.needsReview })}
              </TabsTrigger>
              <TabsTrigger value="MATCHED" className="min-w-0 flex-none whitespace-nowrap px-2.5">
                {t('sync.tricount.entries.tabMatched', { count: counts.matched })}
              </TabsTrigger>
              <TabsTrigger value="GAP" className="min-w-0 flex-none whitespace-nowrap px-2.5">
                {t('sync.tricount.entries.tabGaps', { count: counts.gaps })}
              </TabsTrigger>
              <TabsTrigger
                value="IMPORTED_CO_PAYER"
                className="min-w-0 flex-none whitespace-nowrap px-2.5"
              >
                {t('sync.tricount.entries.tabCoPayer', { count: counts.coPayerImported })}
              </TabsTrigger>
              <TabsTrigger value="SETTLEMENT" className="min-w-0 flex-none whitespace-nowrap px-2.5">
                {t('sync.tricount.entries.tabSettlement', { count: counts.settlement })}
              </TabsTrigger>
              <TabsTrigger value="IGNORED" className="min-w-0 flex-none whitespace-nowrap px-2.5">
                {t('sync.tricount.entries.tabIgnored', { count: counts.ignored })}
              </TabsTrigger>
            </TabsList>
          </Tabs>
        </ScrollStrip>

        <div className="relative w-full">
          <MagnifyingGlass
            className="pointer-events-none absolute left-2.5 top-1/2 size-4 -translate-y-1/2 text-muted-foreground"
            aria-hidden="true"
          />
          <Input
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
            aria-label={t('sync.tricount.entries.searchLabel')}
            placeholder={t('sync.tricount.entries.searchPlaceholder')}
            className="pl-8"
          />
        </div>
      </div>

      {isLoading && <Skeleton className="h-24 w-full rounded-xl" />}
      {!isLoading && isError && (
        <ErrorState message={t('sync.tricount.review.error')} onRetry={() => void refetch()} />
      )}
      {!isLoading && !isError && data && statusFilter === 'GAP' && counts.gaps > 0 && (
        <>
          <GapFilterPills summary={data.gapSummary} value={gapFilter} onChange={setGapFilter} />
          <GapSummary
            summary={gapFilter === 'all' ? data.gapSummary : data.gapSummary[gapFilter]}
            filter={gapFilter}
          />
          <BulkCorrectionBar
            corrections={entries.flatMap((entry) => correctionOf(entry) ?? [])}
            disabled={busy}
            onReview={(corrections, maxDiffEur) => setCorrecting({ corrections, maxDiffEur })}
          />
          <NativeSelect
            value={gapSort}
            onChange={(e) => setGapSort(e.target.value as GapSort)}
            aria-label={t('sync.tricount.gaps.sortLabel')}
            className="w-full sm:w-56"
          >
            {GAP_SORTS.map((sort) => (
              <option key={sort} value={sort}>
                {t(`sync.tricount.gaps.sorts.${sort}`)}
              </option>
            ))}
          </NativeSelect>
        </>
      )}
      {!isLoading && !isError && entries.length === 0 && (
        <p className="py-3 text-sm text-muted-foreground">
          {t(
            statusFilter === 'GAP' && counts.gaps === 0
              ? 'sync.tricount.gaps.empty'
              : 'sync.tricount.entries.empty',
          )}
        </p>
      )}

      {!isLoading && !isError && entries.length > 0 && (
        <div className="space-y-2.5">
          {entries.map((entry) => {
            const isMatched =
              entry.matchStatus === 'MATCHED_EXACT' ||
              entry.matchStatus === 'MATCHED_FUZZY' ||
              entry.matchStatus === 'MATCHED_MANUAL'
            const isPending = entry.matchStatus === 'NEEDS_REVIEW'
            const isIgnored = entry.matchStatus === 'IGNORED'
            const isSettlement = entry.matchStatus === 'SETTLEMENT'
            const isOutgoingSettlement =
              isSettlement &&
              entry.payerName.trim().toLowerCase() === conn.selfAlias.trim().toLowerCase()
            const displayAmount = isSettlement
              ? isOutgoingSettlement
                ? -entry.totalAmount
                : entry.totalAmount
              : entry.entryType === 'INCOME'
                ? entry.totalAmount
                : -entry.totalAmount

            if (isMatched) {
              const linked = entry.matchedTransactions
              const bankCents = centsIn(entry.currency, linked)
              const isIncomplete = entry.gap != null && entry.gap.amount > 0
              const correction = statusFilter === 'GAP' ? correctionOf(entry) : undefined
              return (
                <div
                  key={entry.id}
                  className="space-y-2.5 rounded-xl border border-border/60 bg-muted/20 p-3"
                >
                  <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
                    {/* Left: Tricount entry */}
                    <div className="space-y-1 rounded-lg border border-border/50 bg-background p-2.5">
                      <div className="flex flex-wrap items-center justify-between gap-1.5">
                        <span className="text-xs font-medium text-muted-foreground">
                          {t('sync.tricount.entries.tricountSide')}
                        </span>
                        <Badge variant="secondary">{t(matchBadgeKey(entry.matchStatus))}</Badge>
                      </div>
                      <p className="text-sm font-medium break-words text-foreground">
                        {entry.description}
                      </p>
                      <div className="flex flex-wrap items-center justify-between gap-2 text-xs text-muted-foreground">
                        <span>
                          {formatDate(entry.entryDate)} · {entry.payerName}
                        </span>
                        <span className="inline-flex items-center gap-1.5 tabular-nums">
                          <span>{t('common.labelColon', { label: t('sync.tricount.review.yourShare') })}</span>
                          <CurrencyDisplay
                            value={entry.selfShare}
                            currency={entry.currency}
                            className="font-medium text-foreground tabular-nums"
                          />
                          <span>/</span>
                          <CurrencyDisplay
                            value={entry.totalAmount}
                            currency={entry.currency}
                            className="font-medium text-foreground tabular-nums"
                          />
                        </span>
                      </div>
                    </div>

                    {/* Right: Linked bank transaction */}
                    <div className="space-y-1 rounded-lg border border-border/50 bg-background p-2.5">
                      <div className="flex flex-wrap items-center justify-between gap-1.5">
                        <span className="text-xs font-medium text-muted-foreground">
                          {t('sync.tricount.entries.bankSide')}
                        </span>
                        {linked[0]?.personalSharePercent != null && (
                          <Badge variant="outline" className="tabular-nums">
                            {formatSharePercent(linked[0].personalSharePercent)}
                          </Badge>
                        )}
                      </div>
                      {linked.map((tx) => (
                        <div key={tx.id} className="space-y-1">
                          <p className="text-sm font-medium break-words text-foreground">
                            {bankLabel(tx)}
                          </p>
                          <ComplementDetail row={tx} />
                          <div className="flex flex-wrap items-center justify-between gap-2 text-xs text-muted-foreground">
                            <span>
                              {formatDate(tx.date)} · {tx.accountName}
                            </span>
                            <span className="ml-auto inline-flex items-center gap-1">
                              <CurrencyDisplay
                                value={tx.amount}
                                currency={tx.currency}
                                showSign
                                className="text-sm font-semibold text-foreground tabular-nums"
                              />
                              {linked.length > 1 && (
                                <Button
                                  type="button"
                                  variant="ghost"
                                  size="icon-sm"
                                  disabled={busy}
                                  aria-label={t('sync.tricount.links.remove', {
                                    label: bankLabel(tx),
                                  })}
                                  onClick={() => void handleRemove(entry.id, tx.id)}
                                >
                                  <X className="size-3.5" aria-hidden="true" />
                                </Button>
                              )}
                            </span>
                          </div>
                        </div>
                      ))}
                      {linked.length > 1 && bankCents != null && (
                        <p className="flex flex-wrap justify-between gap-2 border-t border-border/50 pt-1.5 text-sm">
                          <span className="text-muted-foreground">
                            {t('sync.tricount.links.bankTotal')}
                          </span>
                          <CurrencyDisplay
                            value={bankCents / 100}
                            currency={entry.currency}
                            className="font-semibold tabular-nums"
                          />
                        </p>
                      )}
                      {entry.sharedWith && entry.sharedWith.length > 0 && (
                        <p className="border-t border-border/50 pt-1.5 text-xs break-words text-muted-foreground">
                          {t('sync.tricount.links.sharedWith', {
                            list: sharedList(entry.sharedWith),
                          })}
                        </p>
                      )}
                      {linked.length === 0 && (
                        <p className="text-xs text-muted-foreground">
                          {t('sync.tricount.entries.missingLinkedTx')}
                        </p>
                      )}
                    </div>
                  </div>

                  {statusFilter === 'GAP' && entry.gap && <GapLine entry={entry} gap={entry.gap} />}

                  <div className="flex flex-wrap items-center justify-end gap-2">
                    {correction && (
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        disabled={busy}
                        onClick={() => setCorrecting({ corrections: [correction] })}
                      >
                        <Check className="size-3.5" aria-hidden="true" />
                        {t('sync.tricount.corrections.action')}
                      </Button>
                    )}
                    <CashButton entry={entry} disabled={busy} />
                    <Button
                      type="button"
                      variant="outline"
                      size="sm"
                      disabled={busy}
                      onClick={() => setEditedEntry(entry)}
                    >
                      {isIncomplete ? (
                        <Plus className="size-3.5" aria-hidden="true" />
                      ) : (
                        <PencilSimple className="size-3.5" aria-hidden="true" />
                      )}
                      {t(
                        isIncomplete
                          ? 'sync.tricount.links.complementAction'
                          : 'sync.tricount.entries.remapAction',
                      )}
                    </Button>
                    <Button
                      type="button"
                      variant="outline"
                      size="sm"
                      disabled={busy}
                      onClick={() => void handleUnlink(entry.id, false)}
                    >
                      <LinkBreak className="size-3.5" aria-hidden="true" />
                      {t('sync.tricount.entries.unlinkAction')}
                    </Button>
                  </div>
                </div>
              )
            }

            const linkedTx = entry.matchedTransactions[0]
            return (
              <div
                key={entry.id}
                className="space-y-2.5 rounded-xl border border-border/60 bg-muted/20 p-3"
              >
                {/* To review, the buttons take their own line: the name keeps the width. */}
                <div
                  className={
                    isPending
                      ? 'flex flex-col gap-2'
                      : 'flex flex-col gap-2 sm:flex-row sm:items-start sm:justify-between sm:gap-4'
                  }
                >
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <p className="text-sm font-medium break-words text-foreground">
                        {entry.description}
                      </p>
                      {isSettlement && linkedTx?.personalSharePercent === 0 && (
                        <Badge variant="secondary">
                          {t('sync.tricount.breakdown.neutralizedBadge')}
                        </Badge>
                      )}
                    </div>
                    <p className="text-xs text-muted-foreground">
                      {formatDate(entry.entryDate)} · {entry.payerName}
                      {!isSettlement && (
                        <>
                          {' '}·{' '}
                          {t('common.labelColon', { label: t('sync.tricount.review.yourShare') })}{' '}
                          <CurrencyDisplay
                            value={entry.selfShare}
                            currency={entry.currency}
                            className="font-medium text-foreground tabular-nums"
                          />
                        </>
                      )}
                    </p>
                    {linkedTx && (
                      <p className="mt-0.5 text-xs break-words text-muted-foreground">
                        {linkedTx.accountName} · {linkedTx.merchantLabel || linkedTx.description}{' '}
                        ({formatDate(linkedTx.date)})
                      </p>
                    )}
                  </div>
                  <div className="flex shrink-0 flex-wrap items-center justify-end gap-2">
                    <CurrencyDisplay
                      value={displayAmount}
                      currency={entry.currency}
                      showSign
                      colorBySign={isSettlement}
                      className="text-sm font-semibold tabular-nums"
                    />
                    {isSettlement && (
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        onClick={() => setBreakdownEntry(entry)}
                      >
                        <ListBullets className="size-3.5" aria-hidden="true" />
                        {t('sync.tricount.breakdown.viewAction')}
                      </Button>
                    )}
                    {isPending && <CashButton entry={entry} disabled={busy} />}
                    {isPending && (
                      <>
                        <Button
                          type="button"
                          variant="outline"
                          size="sm"
                          disabled={busy}
                          onClick={() => setEditedEntry(entry)}
                        >
                          <MagnifyingGlass className="size-3.5" aria-hidden="true" />
                          {t('sync.tricount.entries.searchMatchAction')}
                        </Button>
                        <Button
                          type="button"
                          variant="outline"
                          size="sm"
                          disabled={busy}
                          onClick={() => void handleIgnore(entry.id)}
                        >
                          <Prohibit className="size-3.5" aria-hidden="true" />
                          {t('sync.tricount.review.ignore')}
                        </Button>
                      </>
                    )}
                    {isIgnored && (
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        disabled={busy}
                        onClick={() => void handleUnlink(entry.id, true)}
                      >
                        <ArrowCounterClockwise className="size-3.5" aria-hidden="true" />
                        {t('sync.tricount.entries.restoreAction')}
                      </Button>
                    )}
                  </div>
                </div>

                {isPending && (
                  entry.candidates.length === 0 ? (
                    <p className="text-xs text-muted-foreground">
                      {t('sync.tricount.review.noCandidates')}
                    </p>
                  ) : (
                    <div className="space-y-1.5">
                      <p className="text-xs font-medium text-muted-foreground">
                        {t('sync.tricount.review.candidatesTitle')}
                      </p>
                      {entry.candidates.map((cand) => (
                        <div
                          key={cand.transactionId}
                          className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border/50 bg-background px-3 py-2"
                        >
                          <div className="min-w-0 flex-1">
                            <p className={cand.complement ? 'text-sm font-medium break-words' : 'truncate text-sm font-medium'}>
                              {bankLabel(cand)}
                            </p>
                            <ComplementDetail row={cand} />
                            <p className="text-xs text-muted-foreground">
                              {formatDate(cand.date)} · {cand.accountName} ·{' '}
                              {t('common.labelColon', {
                                label: t('sync.tricount.review.resultingShare'),
                              })}{' '}
                              <CurrencyDisplay
                                value={cand.resultingPersonalAmount}
                                currency={cand.currency}
                                showSign
                                className="font-medium text-foreground tabular-nums"
                              />{' '}
                              ({formatSharePercent(cand.resultingPersonalSharePercent)})
                            </p>
                          </div>
                          <div className="flex shrink-0 items-center gap-2">
                            <CurrencyDisplay
                              value={cand.amount}
                              currency={cand.currency}
                              showSign
                              className="text-sm font-semibold tabular-nums"
                            />
                            <Button
                              type="button"
                              size="sm"
                              disabled={busy}
                              onClick={() => void handleLink(entry.id, [cand.transactionId])}
                            >
                              <LinkIcon className="size-3.5" aria-hidden="true" />
                              {t('sync.tricount.review.link')}
                            </Button>
                          </div>
                        </div>
                      ))}
                    </div>
                  )
                )}
              </div>
            )
          })}
        </div>
      )}

      {correcting && (
        <CorrectionDialog
          connectionId={conn.id}
          corrections={correcting.corrections}
          maxDiffEur={correcting.maxDiffEur}
          onClose={() => setCorrecting(null)}
        />
      )}
      {editedEntry && (
        <LinkDialog
          entry={editedEntry}
          onClose={() => setEditedEntry(null)}
          onSave={handleLink}
          busy={busy}
        />
      )}
      <SettlementBreakdownDialog
        connectionId={conn.id}
        entry={breakdownEntry}
        onClose={() => setBreakdownEntry(null)}
      />
    </div>
  )
}

function ConnectionCard({ conn }: { conn: TricountConnection }) {
  const { t } = useTranslation()
  const syncMutation = useSyncTricountConnection()
  const deleteMutation = useDeleteTricountConnection()
  const [inspectorOpen, setInspectorOpen] = useState(false)
  const [statusFilter, setStatusFilter] = useState<TricountEntryStatusFilter>(() =>
    conn.needsReviewCount > 0 ? 'NEEDS_REVIEW' : 'MATCHED',
  )
  const [deleteOpen, setDeleteOpen] = useState(false)
  const [deleteBudgetAccount, setDeleteBudgetAccount] = useState(true)
  const [deleteError, setDeleteError] = useState<string | null>(null)

  const totalEntries =
    conn.matchedCount +
    conn.coPayerImportedCount +
    conn.needsReviewCount +
    conn.settlementCount +
    conn.ignoredCount

  function openInspectorOn(tab: TricountEntryStatusFilter) {
    setStatusFilter(tab)
    setInspectorOpen(true)
  }

  async function handleSync() {
    try {
      const summary = await syncMutation.mutateAsync(conn.id)
      toast.success(
        t('sync.tricount.syncSuccess', {
          matched: summary.matchedExact + summary.matchedFuzzy,
          imported: summary.coPayerImported,
        }),
      )
    } catch (err) {
      toast.error(formatApiError(err, t))
    }
  }

  async function handleDelete() {
    setDeleteError(null)
    try {
      await deleteMutation.mutateAsync({ id: conn.id, deleteBudgetAccount })
      setDeleteOpen(false)
      toast.success(t('sync.tricount.deleted'))
    } catch (err) {
      setDeleteError(formatApiError(err, t))
    }
  }

  return (
    <Card>
      <CardHeader className="flex flex-row flex-wrap items-start justify-between gap-3 space-y-0">
        <div className="min-w-0 space-y-1">
          <CardTitle className="text-base">{conn.title}</CardTitle>
          <CardDescription>
            {t('common.labelColon', { label: t('sync.tricount.memberLabel') })} {conn.selfAlias} · {conn.currency}
            {conn.lastSyncedAt && (
              <> · {t('common.labelColon', { label: t('accounts.lastSync') })} {formatDate(conn.lastSyncedAt)}</>
            )}
          </CardDescription>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={syncMutation.isPending}
            onClick={() => void handleSync()}
          >
            <ArrowsClockwise className="size-4" aria-hidden="true" />
            {syncMutation.isPending ? t('common.loading') : t('sync.tricount.syncNow')}
          </Button>
          <Button
            type="button"
            variant="outline"
            size="sm"
            onClick={() => { setDeleteError(null); setDeleteOpen(true) }}
            aria-label={t('common.delete')}
          >
            <Trash className="size-4 text-destructive" aria-hidden="true" />
          </Button>
        </div>
      </CardHeader>

      <CardContent className="space-y-3">
        <div className="flex flex-wrap gap-2">
          <button
            type="button"
            onClick={() => openInspectorOn('MATCHED')}
            className="inline-flex"
          >
            <Badge variant="secondary" className="cursor-pointer tabular-nums hover:bg-secondary/80">
              {t('sync.tricount.stats.matched', { count: conn.matchedCount })}
            </Badge>
          </button>
          <button
            type="button"
            onClick={() => openInspectorOn('IMPORTED_CO_PAYER')}
            className="inline-flex"
          >
            <Badge variant="secondary" className="cursor-pointer tabular-nums hover:bg-secondary/80">
              {t('sync.tricount.stats.coPayerImported', { count: conn.coPayerImportedCount })}
            </Badge>
          </button>
          {conn.needsReviewCount > 0 && (
            <button
              type="button"
              onClick={() => openInspectorOn('NEEDS_REVIEW')}
              className="inline-flex"
            >
              <Badge variant="outline" className="cursor-pointer tabular-nums hover:bg-muted">
                {t('sync.tricount.stats.needsReview', { count: conn.needsReviewCount })}
              </Badge>
            </button>
          )}
          {conn.settlementCount > 0 && (
            <button
              type="button"
              onClick={() => openInspectorOn('SETTLEMENT')}
              className="inline-flex"
            >
              <Badge variant="secondary" className="cursor-pointer tabular-nums hover:bg-secondary/80">
                {t('sync.tricount.stats.settlements', { count: conn.settlementCount })}
              </Badge>
            </button>
          )}
        </div>

        {totalEntries > 0 && (
          <div className="space-y-3 pt-1">
            <Button
              type="button"
              variant="outline"
              size="sm"
              aria-expanded={inspectorOpen}
              onClick={() => setInspectorOpen((prev) => !prev)}
            >
              {inspectorOpen ? (
                <CaretDown className="size-4" aria-hidden="true" />
              ) : (
                <CaretRight className="size-4" aria-hidden="true" />
              )}
              {t('sync.tricount.entries.toggle', { count: totalEntries })}
            </Button>

            {inspectorOpen && (
              <EntriesInspector
                conn={conn}
                statusFilter={statusFilter}
                onStatusFilterChange={setStatusFilter}
              />
            )}
          </div>
        )}
      </CardContent>

      <Dialog open={deleteOpen} onOpenChange={setDeleteOpen}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{t('sync.tricount.deleteTitle')}</DialogTitle>
            <DialogDescription>
              {t('sync.tricount.deleteDescription', { title: conn.title })}
            </DialogDescription>
          </DialogHeader>
          <div className="flex items-center gap-2 pt-2">
            <input
              id={`delete-budget-acct-${conn.id}`}
              type="checkbox"
              checked={deleteBudgetAccount}
              onChange={(e) => setDeleteBudgetAccount(e.target.checked)}
              className="h-5 w-5 rounded accent-primary"
            />
            <Label htmlFor={`delete-budget-acct-${conn.id}`}>
              {t('sync.tricount.deleteBudgetAccount')}
            </Label>
          </div>
          {deleteError && (
            <AlertBanner variant="bordered" role="alert">
              {deleteError}
            </AlertBanner>
          )}
          <DialogFooter>
            <Button
              type="button"
              variant="outline"
              onClick={() => setDeleteOpen(false)}
              disabled={deleteMutation.isPending}
            >
              {t('common.cancel')}
            </Button>
            <Button
              type="button"
              variant="destructive"
              onClick={() => void handleDelete()}
              disabled={deleteMutation.isPending}
            >
              {t('common.delete')}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </Card>
  )
}

function HouseholdTricountRow({ tricount }: { tricount: TricountHouseholdAvailable }) {
  const { t } = useTranslation()
  const joinMutation = useJoinHouseholdTricount()
  const [selfAlias, setSelfAlias] = useState(tricount.participants[0] ?? '')
  const aliasId = `tricount-household-${tricount.sourceConnectionId}`

  function handleJoin() {
    joinMutation.mutate(
      { sourceConnectionId: tricount.sourceConnectionId, selfAlias },
      {
        onSuccess: (summary) =>
          toast.success(t('sync.tricount.connected', { title: summary.connection.title })),
      },
    )
  }

  return (
    <div className="space-y-3">
      <div className="flex flex-col gap-3 sm:flex-row sm:items-end">
        <div className="min-w-0 flex-1">
          <p className="truncate text-sm font-semibold">{tricount.title}</p>
          <p className="text-xs text-muted-foreground">{tricount.currency}</p>
        </div>
        {tricount.participants.length > 0 ? (
          <>
            <div className="space-y-2 sm:w-56">
              <Label htmlFor={aliasId}>{t('sync.tricount.whoAreYou')}</Label>
              <NativeSelect
                id={aliasId}
                value={selfAlias}
                onChange={(e) => setSelfAlias(e.target.value)}
              >
                {tricount.participants.map((name) => (
                  <option key={name} value={name}>
                    {name}
                  </option>
                ))}
              </NativeSelect>
            </div>
            <Button
              type="button"
              aria-label={t('sync.tricount.household.joinNamed', { title: tricount.title })}
              disabled={joinMutation.isPending}
              onClick={handleJoin}
            >
              {joinMutation.isPending ? t('common.loading') : t('sync.tricount.household.join')}
            </Button>
          </>
        ) : (
          <p className="text-sm text-muted-foreground">{t('sync.tricount.household.full')}</p>
        )}
      </div>
      {joinMutation.error && (
        <AlertBanner role="alert">{formatApiError(joinMutation.error, t)}</AlertBanner>
      )}
    </div>
  )
}

/** What a partner already connected, offered without asking for its link. Nothing when there is none. */
function HouseholdTricounts() {
  const { t } = useTranslation()
  const { data: available } = useHouseholdTricounts()
  if (!available?.length) return null

  return (
    <Card>
      <CardHeader>
        <CardTitle>{t('sync.tricount.household.title')}</CardTitle>
        <CardDescription>{t('sync.tricount.household.description')}</CardDescription>
      </CardHeader>
      <CardContent className="space-y-4">
        {available.map((tricount) => (
          <HouseholdTricountRow key={tricount.sourceConnectionId} tricount={tricount} />
        ))}
      </CardContent>
    </Card>
  )
}

export function TricountTab() {
  const { t } = useTranslation()
  const { data: connections, isLoading, isError, refetch } = useTricountConnections()
  const previewMutation = useTricountPreview()
  const createMutation = useCreateTricountConnection()

  const [urlOrKey, setUrlOrKey] = useState('')
  const [preview, setPreview] = useState<TricountPreviewResponse | null>(null)
  const [selfAlias, setSelfAlias] = useState('')
  const [autoNeutralizeSettlements, setAutoNeutralizeSettlements] = useState(true)
  const [formError, setFormError] = useState<string | null>(null)

  async function handleVerify(e: React.FormEvent) {
    e.preventDefault()
    if (!urlOrKey.trim()) return
    setFormError(null)
    try {
      const result = await previewMutation.mutateAsync(urlOrKey.trim())
      setPreview(result)
      setSelfAlias(result.members[0] ?? '')
    } catch (err) {
      setPreview(null)
      setFormError(formatApiError(err, t))
    }
  }

  async function handleConnect() {
    if (!preview || !selfAlias.trim()) return
    setFormError(null)
    try {
      const summary = await createMutation.mutateAsync({
        urlOrKey: preview.publicKey,
        selfAlias: selfAlias.trim(),
        autoNeutralizeSettlements,
      })
      toast.success(
        t('sync.tricount.connected', {
          title: summary.connection.title,
        }),
      )
      setUrlOrKey('')
      setPreview(null)
      setSelfAlias('')
    } catch (err) {
      setFormError(formatApiError(err, t))
    }
  }

  return (
    <div className="space-y-6">
      <HouseholdTricounts />

      <Card>
        <CardHeader>
          <CardTitle>{t('sync.tricount.title')}</CardTitle>
          <CardDescription>{t('sync.tricount.description')}</CardDescription>
        </CardHeader>
        <CardContent className="space-y-4">
          <form onSubmit={(e) => void handleVerify(e)} className="space-y-3">
            <div className="space-y-2">
              <Label htmlFor="tricount-url-or-key">{t('sync.tricount.linkLabel')}</Label>
              <div className="flex flex-col gap-2 sm:flex-row">
                <Input
                  id="tricount-url-or-key"
                  value={urlOrKey}
                  onChange={(e) => {
                    setUrlOrKey(e.target.value)
                    setPreview(null)
                    setFormError(null)
                  }}
                  placeholder={t('sync.tricount.linkPlaceholder')}
                  className="flex-1"
                />
                <Button
                  type="submit"
                  variant="outline"
                  disabled={!urlOrKey.trim() || previewMutation.isPending}
                >
                  {previewMutation.isPending ? t('common.loading') : t('sync.tricount.verify')}
                </Button>
              </div>
              <p className="text-sm text-muted-foreground">{t('sync.tricount.linkHint')}</p>
            </div>
          </form>

          {formError && <AlertBanner role="alert">{formError}</AlertBanner>}

          {preview && (
            <>
              <Separator />
              <div className="space-y-4">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div>
                    <p className="text-sm font-semibold">{preview.title}</p>
                    <p className="text-xs text-muted-foreground">
                      {preview.currency} · {t('sync.tricount.entriesCount', { count: preview.entryCount })}
                    </p>
                  </div>
                  <Badge variant="secondary">
                    <Check className="size-3.5" aria-hidden="true" />
                    {t('sync.tricount.verified')}
                  </Badge>
                </div>

                <div className="space-y-2">
                  <Label htmlFor="tricount-self-alias">{t('sync.tricount.whoAreYou')}</Label>
                  {preview.members.length > 0 ? (
                    <NativeSelect
                      id="tricount-self-alias"
                      value={selfAlias}
                      onChange={(e) => setSelfAlias(e.target.value)}
                    >
                      {preview.members.map((member) => (
                        <option key={member} value={member}>
                          {member}
                        </option>
                      ))}
                    </NativeSelect>
                  ) : (
                    <Input
                      id="tricount-self-alias"
                      value={selfAlias}
                      onChange={(e) => setSelfAlias(e.target.value)}
                    />
                  )}
                </div>

                <div className="flex min-h-10 items-center gap-2">
                  <input
                    id="tricount-auto-neutralize"
                    type="checkbox"
                    checked={autoNeutralizeSettlements}
                    onChange={(e) => setAutoNeutralizeSettlements(e.target.checked)}
                    className="h-5 w-5 rounded accent-primary"
                  />
                  <Label htmlFor="tricount-auto-neutralize">
                    {t('sync.tricount.autoNeutralizeSettlements')}
                  </Label>
                </div>

                <div className="flex justify-end">
                  <Button
                    type="button"
                    disabled={!selfAlias.trim() || createMutation.isPending}
                    onClick={() => void handleConnect()}
                  >
                    {createMutation.isPending
                      ? t('common.loading')
                      : t('sync.tricount.connectAndSync')}
                  </Button>
                </div>
              </div>
            </>
          )}
        </CardContent>
      </Card>

      {isError && (
        <ErrorState message={t('sync.tricount.loadError')} onRetry={() => refetch()} />
      )}

      {isLoading && !isError && <Skeleton className="h-32 w-full rounded-xl" />}

      {!isLoading && !isError && connections && connections.length > 0 && (
        <div className="space-y-4">
          {connections.map((conn) => (
            <ConnectionCard key={conn.id} conn={conn} />
          ))}
        </div>
      )}
    </div>
  )
}
