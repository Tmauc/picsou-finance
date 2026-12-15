import { useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { CaretLeft, CaretRight, X } from '@phosphor-icons/react'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { CurrencyDisplay } from '@/components/shared/CurrencyDisplay'
import { MerchantAvatar } from '@/components/shared/MerchantAvatar'
import { formatBankLabel } from '@/lib/bank-label'
import { signedAmountClass } from '@/lib/money'
import { capitalizeFirst, cn, formatNumber, formatPercent, getLocale } from '@/lib/utils'
import { useMoney } from '@/hooks/use-money'
import type { RecurringOccurrence, RecurringSeries } from '@/types/api'
import { CADENCE_LABEL_KEY, STATUS_LABEL_KEY } from './budget-meta'
import {
  buildMonthGrid,
  formatIsoDate,
  projectMonthEvents,
  summarizeMonthEvents,
  type CalendarEvent,
} from './recurring-calendar'

interface RecurringCalendarViewProps {
  series: RecurringSeries[]
  calendarItems: RecurringOccurrence[]
  showMerchantLogos: boolean
  logoUrlFor: (brandId: number | null | undefined) => string | null
  initialDate?: Date
}

/**
 * Interactive monthly grid for recurring charges and income, with prev/next/today
 * navigation, weighted & raw monthly totals, compact day event pills, and an inline
 * day detail drawer.
 */
export function RecurringCalendarView({
  series,
  calendarItems,
  showMerchantLogos,
  logoUrlFor,
  initialDate,
}: RecurringCalendarViewProps) {
  const { t, i18n } = useTranslation()
  const money = useMoney()
  const locale = i18n?.resolvedLanguage ?? i18n?.language ?? getLocale()

  const today = useMemo(() => initialDate ?? new Date(), [initialDate])
  const todayIso = useMemo(
    () => formatIsoDate(today.getFullYear(), today.getMonth(), today.getDate()),
    [today],
  )

  const [viewYear, setViewYear] = useState(() => today.getFullYear())
  const [viewMonth, setViewMonth] = useState(() => today.getMonth())
  const [selectedDay, setSelectedDay] = useState<string | null>(null)

  const cells = useMemo(() => buildMonthGrid(viewYear, viewMonth), [viewYear, viewMonth])
  const events = useMemo(
    () => projectMonthEvents(series, calendarItems, viewYear, viewMonth),
    [series, calendarItems, viewYear, viewMonth],
  )
  const totals = useMemo(() => summarizeMonthEvents(events), [events])

  const eventsByDate = useMemo(() => {
    const map = new Map<string, CalendarEvent[]>()
    for (const ev of events) {
      const list = map.get(ev.dueDate) ?? []
      list.push(ev)
      map.set(ev.dueDate, list)
    }
    return map
  }, [events])

  // Monday (2026-01-05) through Sunday (2026-01-11) localized short weekday names.
  const weekdays = useMemo(() => {
    const fmt = new Intl.DateTimeFormat(locale, { weekday: 'short', timeZone: 'UTC' })
    return Array.from({ length: 7 }, (_, i) =>
      capitalizeFirst(fmt.format(new Date(Date.UTC(2026, 0, 5 + i))).replace(/\.$/, ''), locale),
    )
  }, [locale])

  const monthTitle = useMemo(
    () =>
      capitalizeFirst(
        new Intl.DateTimeFormat(locale, {
          month: 'long',
          year: 'numeric',
          timeZone: 'UTC',
        }).format(new Date(Date.UTC(viewYear, viewMonth, 1))),
        locale,
      ),
    [locale, viewYear, viewMonth],
  )

  const isCurrentMonth = viewYear === today.getFullYear() && viewMonth === today.getMonth()

  function goPrevMonth() {
    setSelectedDay(null)
    if (viewMonth === 0) {
      setViewYear((y) => y - 1)
      setViewMonth(11)
    } else {
      setViewMonth((m) => m - 1)
    }
  }

  function goNextMonth() {
    setSelectedDay(null)
    if (viewMonth === 11) {
      setViewYear((y) => y + 1)
      setViewMonth(0)
    } else {
      setViewMonth((m) => m + 1)
    }
  }

  function goToday() {
    setSelectedDay(null)
    setViewYear(today.getFullYear())
    setViewMonth(today.getMonth())
  }

  const selectedEvents = selectedDay ? (eventsByDate.get(selectedDay) ?? []) : []

  const selectedDayTitle = useMemo(() => {
    if (!selectedDay) return ''
    const [y, m, d] = selectedDay.split('-').map(Number)
    return capitalizeFirst(
      new Intl.DateTimeFormat(locale, {
        weekday: 'long',
        day: 'numeric',
        month: 'long',
        year: 'numeric',
        timeZone: 'UTC',
      }).format(new Date(Date.UTC(y, m - 1, d))),
      locale,
    )
  }, [locale, selectedDay])

  return (
    <div className="space-y-4">
      {/* Month navigation + totals summary */}
      <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
        <div className="flex items-center gap-1.5">
          <Button
            type="button"
            variant="outline"
            size="icon-sm"
            aria-label={t('budget.recurring.calendar.prevMonth')}
            onClick={goPrevMonth}
          >
            <CaretLeft className="size-4" aria-hidden="true" />
          </Button>
          <span className="min-w-36 text-center text-sm font-semibold text-foreground">
            {monthTitle}
          </span>
          <Button
            type="button"
            variant="outline"
            size="icon-sm"
            aria-label={t('budget.recurring.calendar.nextMonth')}
            onClick={goNextMonth}
          >
            <CaretRight className="size-4" aria-hidden="true" />
          </Button>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            disabled={isCurrentMonth}
            onClick={goToday}
            className="ml-1"
          >
            {t('budget.recurring.calendar.today')}
          </Button>
        </div>

        <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs">
          <div className="flex items-baseline gap-1.5">
            <span className="text-muted-foreground">{t('budget.recurring.calendar.monthExpenses')}</span>
            <CurrencyDisplay
              value={-totals.expenses}
              className="text-sm font-semibold tabular-nums text-foreground"
            />
            {totals.hasShared && totals.rawExpenses > totals.expenses && (
              <span className="text-muted-foreground tabular-nums">
                ({t('budget.recurring.ofRawAmount', { amount: money.amount(totals.rawExpenses) })})
              </span>
            )}
          </div>
          {totals.income > 0 && (
            <div className="flex items-baseline gap-1.5">
              <span className="text-muted-foreground">{t('budget.recurring.calendar.monthIncome')}</span>
              <CurrencyDisplay
                value={totals.income}
                showSign
                colorBySign="inflow"
                className="text-sm font-semibold tabular-nums"
              />
              {totals.hasShared && totals.rawIncome > totals.income && (
                <span className="text-muted-foreground tabular-nums">
                  ({t('budget.recurring.ofRawAmount', { amount: money.amount(totals.rawIncome) })})
                </span>
              )}
            </div>
          )}
        </div>
      </div>

      {/* Weekday headers */}
      <div className="overflow-x-auto">
        <div className="min-w-[34rem]">
          <div className="grid grid-cols-7 gap-1 pb-1.5">
            {weekdays.map((dayName) => (
              <div
                key={dayName}
                className="px-1.5 text-center text-xs font-medium text-muted-foreground"
              >
                {dayName}
              </div>
            ))}
          </div>

          {/* Calendar day cells */}
          <div className="grid grid-cols-7 gap-1">
            {cells.map((cell) => {
              const dayEvents = cell.inCurrentMonth ? (eventsByDate.get(cell.isoDate) ?? []) : []
              const isToday = cell.isoDate === todayIso
              const isSelected = cell.isoDate === selectedDay
              const visibleEvents = dayEvents.slice(0, 2)
              const overflowCount = dayEvents.length - visibleEvents.length

              return (
                <button
                  key={cell.isoDate}
                  type="button"
                  disabled={!cell.inCurrentMonth}
                  aria-label={
                    dayEvents.length > 0
                      ? t('budget.recurring.calendar.dayWithEvents', {
                          date: cell.isoDate,
                          count: dayEvents.length,
                        })
                      : cell.isoDate
                  }
                  aria-pressed={isSelected}
                  onClick={() => {
                    if (!cell.inCurrentMonth) return
                    setSelectedDay((prev) => (prev === cell.isoDate ? null : cell.isoDate))
                  }}
                  className={cn(
                    'flex min-h-24 flex-col items-stretch rounded-lg border p-1.5 text-left transition-colors',
                    cell.inCurrentMonth
                      ? 'border-border/60 bg-card hover:bg-muted/35'
                      : 'border-transparent bg-muted/15 text-muted-foreground/45 cursor-default',
                    isToday && cell.inCurrentMonth && 'border-primary/70 bg-primary/5',
                    isSelected && 'border-primary ring-1 ring-primary',
                  )}
                >
                  <div className="flex items-center justify-between gap-1">
                    <span
                      className={cn(
                        'inline-flex size-6 items-center justify-center rounded-md text-xs font-semibold tabular-nums',
                        isToday && cell.inCurrentMonth
                          ? 'bg-primary text-primary-foreground'
                          : cell.inCurrentMonth
                            ? 'text-foreground'
                            : 'text-muted-foreground/50',
                      )}
                    >
                      {cell.dayNumber}
                    </span>
                    {overflowCount > 0 && (
                      <span className="rounded bg-muted px-1 py-0.5 text-[10px] font-medium tabular-nums text-muted-foreground">
                        +{overflowCount}
                      </span>
                    )}
                  </div>

                  {visibleEvents.length > 0 && (
                    <div className="mt-1 flex flex-col gap-1">
                      {visibleEvents.map((ev) => {
                        const { title } = formatBankLabel(ev.label, locale, (key, opts) => t(key, opts))
                        const isIncome = ev.expectedAmount > 0
                        return (
                          <div
                            key={ev.key}
                            title={`${title} · ${money.amount(ev.expectedAmount)}`}
                            className={cn(
                              'flex items-center gap-1 rounded px-1 py-0.5 text-[11px] leading-tight',
                              isIncome
                                ? 'bg-emerald-500/10 text-emerald-700 dark:text-emerald-400'
                                : 'bg-muted/70 text-foreground',
                            )}
                          >
                            {showMerchantLogos && (
                              <MerchantAvatar
                                label={title}
                                color={ev.merchantColor}
                                monogram={ev.merchantMonogram}
                                logoUrl={logoUrlFor(ev.merchantBrandId)}
                                size="sm"
                                shape="rounded"
                                className="size-4 text-[9px]"
                              />
                            )}
                            <span className="min-w-0 flex-1 truncate font-medium">{title}</span>
                            <span className="shrink-0 font-semibold tabular-nums">
                              <CurrencyDisplay
                                value={ev.expectedAmount}
                                showSign={isIncome}
                                colorBySign="inflow"
                                className="text-[11px]"
                              />
                            </span>
                          </div>
                        )
                      })}
                    </div>
                  )}
                </button>
              )
            })}
          </div>
        </div>
      </div>

      {/* Selected day detail panel */}
      {selectedDay && (
        <div
          className="rounded-lg border border-border/70 bg-muted/20 p-3.5"
          aria-live="polite"
        >
          <div className="flex items-center justify-between gap-2 pb-2.5">
            <p className="text-sm font-semibold text-foreground">{selectedDayTitle}</p>
            <Button
              type="button"
              variant="ghost"
              size="icon-sm"
              aria-label={t('common.close')}
              onClick={() => setSelectedDay(null)}
            >
              <X className="size-4" aria-hidden="true" />
            </Button>
          </div>
          {selectedEvents.length === 0 ? (
            <p className="text-sm text-muted-foreground">
              {t('budget.recurring.calendar.noEventsOnDay')}
            </p>
          ) : (
            <div className="divide-y divide-border/60">
              {selectedEvents.map((ev) => {
                const { title, detail } = formatBankLabel(ev.label, locale, (key, opts) => t(key, opts))
                const rewardSuffix =
                  ev.creditCardPayment && ev.rewardPoints != null
                    ? ` · ${money.quantity(formatNumber(ev.rewardPoints))} ${t('accounts.amex.miles')}`
                    : ''
                const isShared =
                  ev.sharePercent != null && ev.sharePercent < 100 && ev.rawAmount != null
                const shareLabel = isShared
                  ? formatPercent(ev.sharePercent!, {
                      fractionDigits: Number.isInteger(ev.sharePercent!) ? 0 : 1,
                    })
                  : null

                return (
                  <div
                    key={ev.key}
                    className="flex items-center gap-3 py-2.5 first:pt-0 last:pb-0 text-sm"
                  >
                    {showMerchantLogos && (
                      <MerchantAvatar
                        label={title}
                        color={ev.merchantColor}
                        monogram={ev.merchantMonogram}
                        logoUrl={logoUrlFor(ev.merchantBrandId)}
                        size="sm"
                        shape="rounded"
                      />
                    )}
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <p className="truncate font-medium text-foreground" title={ev.label}>
                          {`${title}${rewardSuffix}`}
                        </p>
                        {ev.cadence && (
                          <Badge variant="outline">{t(CADENCE_LABEL_KEY[ev.cadence])}</Badge>
                        )}
                        {ev.status && ev.status !== 'CONFIRMED' && (
                          <Badge variant="secondary">{t(STATUS_LABEL_KEY[ev.status])}</Badge>
                        )}
                        {shareLabel != null && (
                          <Badge variant="secondary" className="tabular-nums">
                            {shareLabel}
                          </Badge>
                        )}
                      </div>
                      {detail && (
                        <p className="truncate text-xs text-muted-foreground">{detail}</p>
                      )}
                    </div>
                    <div className="shrink-0 text-right">
                      <span
                        className={cn(
                          'block font-semibold tabular-nums text-foreground',
                          signedAmountClass(ev.expectedAmount, { negative: 'neutral' }),
                        )}
                      >
                        <CurrencyDisplay value={ev.expectedAmount} showSign />
                      </span>
                      {isShared && (
                        <span className="block text-xs text-muted-foreground tabular-nums">
                          {t('budget.recurring.ofRawAmount', {
                            amount: money.amount(Math.abs(ev.rawAmount!)),
                          })}
                        </span>
                      )}
                    </div>
                  </div>
                )
              })}
            </div>
          )}
        </div>
      )}
    </div>
  )
}
