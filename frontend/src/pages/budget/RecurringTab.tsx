import { useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { CalendarCheck, CaretDown, CaretRight, Plus, ArrowsClockwise, Repeat } from '@phosphor-icons/react'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { CurrencyDisplay } from '@/components/shared/CurrencyDisplay'
import { EmptyState } from '@/components/shared/EmptyState'
import { ErrorState } from '@/components/shared/ErrorState'
import { MerchantAvatar } from '@/components/shared/MerchantAvatar'
import { Skeleton } from '@/components/ui/skeleton'
import {
  useBudgetSettings,
  useDetectRecurring,
  useMerchantLogoUrl,
  useRecurring,
  useRecurringCalendar,
} from '@/features/budget/hooks'
import { signedAmountClass } from '@/lib/money'
import { useMoney } from '@/hooks/use-money'
import { cn, formatNumber, formatPercent, getLocale, capitalizeFirst } from '@/lib/utils'
import { formatBankLabel } from '@/lib/bank-label'
import { SmoothedChargesCard } from './SmoothedChargesCard'
import { SubscriptionCard } from './SubscriptionCard'
import { RecurringForm } from './RecurringForm'
import { ActivityFeed } from './ActivityFeed'
import { RecurringCalendarView } from './RecurringCalendarView'
import { matchesFilter, RECURRING_FILTERS, recurringSummary, type RecurringFilter } from './recurring-summary'

/** Group upcoming occurrences by `yyyy-MM` for a compact agenda. */
function useGroupedCalendar(horizonDays: number) {
  const { data, isLoading, isError, refetch } = useRecurringCalendar(horizonDays)
  const groups = new Map<string, typeof data>()
  for (const occ of data ?? []) {
    const ym = occ.dueDate.slice(0, 7)
    const arr = groups.get(ym) ?? []
    arr.push(occ)
    groups.set(ym, arr)
  }
  return { data: data ?? [], groups, isLoading, isError, refetch, total: data?.length ?? 0 }
}

export function RecurringTab() {
  const { t, i18n } = useTranslation()
  const money = useMoney()
  const locale = i18n?.resolvedLanguage ?? i18n?.language ?? getLocale()
  const { data: series, isLoading, isError: seriesError, refetch: refetchSeries } = useRecurring()
  const { data: budgetSettings } = useBudgetSettings()
  const logoUrlFor = useMerchantLogoUrl()
  const showMerchantLogos = budgetSettings?.logoFetchEnabled ?? false
  const detect = useDetectRecurring()
  const {
    data: calendarItems,
    groups,
    isLoading: calLoading,
    isError: calError,
    refetch: refetchCal,
    total,
  } = useGroupedCalendar(90)
  const [formOpen, setFormOpen] = useState(false)
  const [filter, setFilter] = useState<RecurringFilter>('all')
  const [ignoredOpen, setIgnoredOpen] = useState(false)
  const [upcomingView, setUpcomingView] = useState<'list' | 'calendar'>('list')

  const { activeSeries, ignoredSeries } = useMemo(() => {
    const all = series ?? []
    return {
      activeSeries: all.filter((s) => s.status !== 'IGNORED'),
      ignoredSeries: all.filter((s) => s.status === 'IGNORED'),
    }
  }, [series])

  // Only the filters that hold something: alone, "all" is no choice.
  const filters = RECURRING_FILTERS.filter((f) => activeSeries.some((s) => matchesFilter(s, f)))
  const activeFilter = filters.includes(filter) ? filter : 'all'

  const summary = useMemo(
    () => recurringSummary(series ?? [], calendarItems, new Date()),
    [series, calendarItems],
  )

  return (
    <div className="@container space-y-4">
      {summary.smoothed.total > 0 && <SmoothedChargesCard charges={summary.smoothed} />}

      {/* Compact top-aligned KPI summary strip matching OverviewTab. The tab's root is the
          container: at 768 px the sidebar left a three-column grid 131 px a card, which cut
          "+3 200,00 €". It splits once each card gets about 180 px, and "par mois" wraps under
          an amount that fills its line. */}
      {summary.hasSummary && (
        <div className="grid grid-cols-1 gap-3 @[36rem]:grid-cols-3">
          <Card className="py-3.5">
            <CardContent className="flex h-full flex-col justify-start gap-1.5">
              <span className="text-sm text-muted-foreground">{t('budget.recurring.kpi.expenses')}</span>
              <div className="flex flex-wrap items-baseline gap-x-1.5 tabular-nums">
                <CurrencyDisplay value={-summary.monthlyExpenses} className="text-xl font-bold text-foreground" />
                <span className="text-xs text-muted-foreground">{t('budget.recurring.kpi.perMonth')}</span>
              </div>
              <p className="text-sm text-muted-foreground">
                {t('budget.recurring.kpi.activeCount', { count: summary.expenseCount })}
              </p>
            </CardContent>
          </Card>

          <Card className="py-3.5">
            <CardContent className="flex h-full flex-col justify-start gap-1.5">
              <span className="text-sm text-muted-foreground">{t('budget.recurring.kpi.income')}</span>
              <div className="flex flex-wrap items-baseline gap-x-1.5 tabular-nums">
                <CurrencyDisplay
                  value={summary.monthlyIncome}
                  showSign
                  colorBySign="inflow"
                  className="text-xl font-bold"
                />
                <span className="text-xs text-muted-foreground">{t('budget.recurring.kpi.perMonth')}</span>
              </div>
              <p className="text-sm text-muted-foreground">
                {t('budget.recurring.kpi.activeCount', { count: summary.incomeCount })}
              </p>
            </CardContent>
          </Card>

          <Card className="py-3.5">
            <CardContent className="flex h-full flex-col justify-start gap-1.5">
              <span className="text-sm text-muted-foreground">{t('budget.recurring.kpi.upcoming30d')}</span>
              <CurrencyDisplay
                value={summary.next30Net}
                showSign
                colorBySign
                className="text-xl font-bold tabular-nums"
              />
              <p className="text-sm text-muted-foreground">
                {t('budget.recurring.kpi.dueCount', { count: summary.next30Count })}
              </p>
            </CardContent>
          </Card>
        </div>
      )}

      {/* Primary card: active & suggested recurring series, with integrated actions */}
      <Card>
        <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-2">
          <CardTitle className="text-base">{t('budget.recurring.series')}</CardTitle>
          <div className="flex items-center gap-2">
            <Button
              size="sm"
              variant="outline"
              onClick={() => detect.mutate()}
              disabled={detect.isPending}
            >
              <ArrowsClockwise className={`size-4 ${detect.isPending ? 'animate-spin' : ''}`} />
              {t('budget.recurring.detect')}
            </Button>
            <Button size="sm" onClick={() => setFormOpen(true)}>
              <Plus className="size-4" />
              {t('budget.recurring.add')}
            </Button>
          </div>
        </CardHeader>
        <CardContent>
          {isLoading && <Skeleton className="h-24 w-full rounded-xl" />}
          {!isLoading && seriesError && (
            <ErrorState message={t('budget.recurring.error')} onRetry={() => void refetchSeries()} />
          )}
          {!isLoading && !seriesError && activeSeries.length === 0 && (
            <EmptyState
              className="py-8"
              icon={<Repeat className="size-8" />}
              title={t('budget.recurring.noSeries')}
              description={t('budget.recurring.noUpcomingHint')}
            />
          )}
          {!isLoading && !seriesError && filters.length > 1 && (
            <Tabs value={activeFilter} onValueChange={(v) => setFilter(v as RecurringFilter)} className="mb-4">
              <TabsList aria-label={t('budget.recurring.filter.label')}>
                {filters.map((f) => (
                  <TabsTrigger key={f} value={f} className="min-w-0 flex-none whitespace-nowrap px-2 sm:px-3">
                    {t(`budget.recurring.filter.${f}`)}
                  </TabsTrigger>
                ))}
              </TabsList>
            </Tabs>
          )}
          {!isLoading && !seriesError && activeSeries.length > 0 && (
            <div className="divide-y divide-border/60">
              {activeSeries
                .filter((s) => matchesFilter(s, activeFilter))
                .map((s) => <SubscriptionCard key={s.id} series={s} />)}
            </div>
          )}
          {!isLoading && !seriesError && ignoredSeries.length > 0 && (
            <div className={cn(activeSeries.length > 0 && 'mt-4 border-t border-border/60 pt-3')}>
              <Button
                type="button"
                variant="ghost"
                size="sm"
                aria-expanded={ignoredOpen}
                onClick={() => setIgnoredOpen((prev) => !prev)}
                className="text-muted-foreground hover:text-foreground"
              >
                {ignoredOpen ? (
                  <CaretDown className="size-4" aria-hidden="true" />
                ) : (
                  <CaretRight className="size-4" aria-hidden="true" />
                )}
                {t('budget.recurring.ignoredSection', { count: ignoredSeries.length })}
              </Button>
              {ignoredOpen && (
                <div className="mt-2 divide-y divide-border/60 opacity-80">
                  {ignoredSeries.map((s) => <SubscriptionCard key={s.id} series={s} />)}
                </div>
              )}
            </div>
          )}
        </CardContent>
      </Card>

      {/* Upcoming schedule */}
      <Card>
        <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-2">
          <CardTitle className="text-base">{t('budget.recurring.upcoming')}</CardTitle>
          <Tabs
            value={upcomingView}
            onValueChange={(v) => setUpcomingView(v as 'list' | 'calendar')}
          >
            <TabsList>
              <TabsTrigger value="list" className="min-w-0 flex-none whitespace-nowrap px-3">
                {t('budget.recurring.viewList')}
              </TabsTrigger>
              <TabsTrigger value="calendar" className="min-w-0 flex-none whitespace-nowrap px-3">
                {t('budget.recurring.viewCalendar')}
              </TabsTrigger>
            </TabsList>
          </Tabs>
        </CardHeader>
        <CardContent>
          {calLoading && <Skeleton className="h-24 w-full rounded-xl" />}
          {!calLoading && calError && (
            <ErrorState message={t('budget.recurring.error')} onRetry={() => void refetchCal()} />
          )}
          {!calLoading && !calError && upcomingView === 'list' && total === 0 && (
            <EmptyState
              className="py-8"
              icon={<CalendarCheck className="size-8" />}
              title={t('budget.recurring.noUpcoming')}
              description={t('budget.recurring.noUpcomingHint')}
            />
          )}
          {!calLoading && !calError && upcomingView === 'calendar' && total === 0 && activeSeries.length === 0 && (
            <EmptyState
              className="py-8"
              icon={<CalendarCheck className="size-8" />}
              title={t('budget.recurring.noUpcoming')}
              description={t('budget.recurring.noUpcomingHint')}
            />
          )}
          {!calLoading && !calError && upcomingView === 'calendar' && (total > 0 || activeSeries.length > 0) && (
            <RecurringCalendarView
              series={activeSeries}
              calendarItems={calendarItems}
              showMerchantLogos={showMerchantLogos}
              logoUrlFor={logoUrlFor}
            />
          )}
          {!calLoading && !calError && upcomingView === 'list' && total > 0 && (
            <div className="space-y-5">
              {[...groups.entries()].map(([ym, occs]) => (
                <div key={ym}>
                  <p className="mb-2.5 text-sm font-semibold text-foreground">
                    {capitalizeFirst(
                      new Intl.DateTimeFormat(getLocale(), { month: 'long', year: 'numeric' }).format(
                        new Date(`${ym}-01T00:00:00`),
                      ),
                      getLocale(),
                    )}
                  </p>
                  <div className="divide-y divide-border/60">
                    {(occs ?? []).map((occ) => {
                      const { title, detail } = formatBankLabel(occ.label, locale, (key, opts) => t(key, opts))
                      const rewardSuffix =
                        occ.creditCardPayment && occ.rewardPoints != null
                          ? ` · ${money.quantity(formatNumber(occ.rewardPoints))} ${t('accounts.amex.miles')}`
                          : ''
                      const fullLabel = `${occ.label}${rewardSuffix}`
                      const visibleTitle = `${title}${rewardSuffix}`
                      const occIsShared =
                        occ.sharePercent != null && occ.sharePercent < 100 && occ.rawAmount != null
                      const occShareLabel = occIsShared
                        ? formatPercent(occ.sharePercent!, {
                            fractionDigits: Number.isInteger(occ.sharePercent!) ? 0 : 1,
                          })
                        : null
                      return (
                        <div
                          key={`${occ.seriesId}-${occ.dueDate}`}
                          className="flex items-center gap-3 py-2.5 first:pt-0 last:pb-0 text-sm"
                        >
                          <span className="flex size-8 shrink-0 items-center justify-center rounded-lg bg-muted/60 text-xs font-semibold text-foreground tabular-nums">
                            {new Date(`${occ.dueDate}T00:00:00`).getDate()}
                          </span>
                          {showMerchantLogos && (
                            <MerchantAvatar
                              label={title}
                              color={occ.merchantColor}
                              monogram={occ.merchantMonogram}
                              logoUrl={logoUrlFor(occ.merchantBrandId)}
                              size="sm"
                              shape="rounded"
                            />
                          )}
                          <div className="min-w-0 flex-1">
                            <div className="flex flex-wrap items-center gap-1.5">
                              <p
                                className="truncate font-medium text-foreground"
                                title={fullLabel}
                                aria-label={fullLabel}
                              >
                                {visibleTitle}
                              </p>
                              {occShareLabel != null && (
                                <Badge variant="secondary" className="tabular-nums">
                                  {occShareLabel}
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
                                signedAmountClass(occ.expectedAmount, { negative: 'neutral' }),
                              )}
                            >
                              <CurrencyDisplay value={occ.expectedAmount} showSign />
                            </span>
                            {occIsShared && (
                              <span className="block text-xs text-muted-foreground tabular-nums">
                                {t('budget.recurring.ofRawAmount', {
                                  amount: money.amount(Math.abs(occ.rawAmount!)),
                                })}
                              </span>
                            )}
                          </div>
                        </div>
                      )
                    })}
                  </div>
                </div>
              ))}
            </div>
          )}
        </CardContent>
      </Card>

      {/* Recent automatic detections & price changes (placed unobtrusively below main content) */}
      <ActivityFeed />

      <RecurringForm key={formOpen ? 'open' : 'closed'} open={formOpen} onOpenChange={setFormOpen} />
    </div>
  )
}
