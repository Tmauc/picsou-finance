import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Link } from 'react-router'
import { AlertBanner } from '@/components/shared/AlertBanner'
import { CurrencyDisplay } from '@/components/shared/CurrencyDisplay'
import { ErrorState } from '@/components/shared/ErrorState'
import { NumericInput } from '@/components/shared/NumericInput'
import { Badge } from '@/components/ui/badge'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Label } from '@/components/ui/label'
import { Skeleton } from '@/components/ui/skeleton'
import { Switch } from '@/components/ui/switch'
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { useCoupleBalance } from '@/features/budget/hooks'
import { BudgetLensContext, type BudgetLens } from '@/features/budget/lens'
import { useStoredAmount } from '@/features/budget/stored-amount'
import { useMoney } from '@/hooks/use-money'
import { formatDate, formatNumber, formatPercent, parseAmount } from '@/lib/utils'
import type { CoupleBalance, CoupleCategory, CoupleTricount, CoupleWindow } from '@/types/api'
import { COMPACT_TAB, FALLBACK_COLOR } from './budget-meta'
import { CashflowForecastCard } from './CashflowForecastCard'
import { ColorDot } from './budget-utils'
import { splitNeed, type SplitMode, type SplitPart } from './couple-split'

const JOINT: BudgetLens = { scope: 'joint', includeOffNetWorth: true }

function Kpi({ label, hint, children }: { label: string; hint?: string; children: React.ReactNode }) {
  return (
    <Card className="py-3.5">
      <CardContent className="flex h-full flex-col justify-start gap-1.5">
        <span className="text-sm text-muted-foreground">{label}</span>
        <p className="text-xl font-bold tabular-nums">{children}</p>
        {hint && <p className="text-sm text-muted-foreground">{hint}</p>}
      </CardContent>
    </Card>
  )
}

function JointKpis({ data, current }: { data: CoupleBalance; current: CoupleWindow }) {
  const { t } = useTranslation()
  return (
    <div className="grid grid-cols-1 gap-3 @sm:grid-cols-2 @4xl:grid-cols-4">
      <Kpi label={t('budget.couple.balance')} hint={data.jointAccounts.map((a) => a.name).join(' · ')}>
        <CurrencyDisplay value={data.jointBalance} />
      </Kpi>
      <Kpi
        label={t('budget.couple.burnRate')}
        hint={t('budget.couple.averagedOver', { count: current.monthsCovered })}
      >
        <CurrencyDisplay value={current.burnRate} />
      </Kpi>
      <Kpi
        label={t('budget.couple.provision')}
        hint={t('budget.couple.provisionCount', { count: data.provisions.length })}
      >
        <CurrencyDisplay value={data.monthlyProvision} />
      </Kpi>
      <Kpi label={t('budget.couple.runway')} hint={t('budget.couple.runwayHint')}>
        {current.runwayMonths == null
          ? t('budget.couple.runwayNone')
          : t('budget.couple.months', {
              count: current.runwayMonths,
              value: formatNumber(current.runwayMonths),
            })}
      </Kpi>
    </div>
  )
}

/** Whether what the couple pays in covers what the joint account costs. */
function FundingCard({ current }: { current: CoupleWindow }) {
  const { t } = useTranslation()
  const money = useMoney()
  const delta = current.monthlyDelta
  const standing = delta > 0 ? 'surplus' : delta < 0 ? 'deficit' : 'balanced'
  return (
    <Card>
      <CardHeader>
        <CardTitle className="text-base">{t('budget.couple.funding')}</CardTitle>
      </CardHeader>
      <CardContent>
        {current.monthsCovered === 0 ? (
          <p className="text-sm text-muted-foreground">{t('budget.couple.fundingNoHistory')}</p>
        ) : (
          <dl className="grid grid-cols-1 gap-4 @2xl:grid-cols-3">
            <div>
              <dt className="text-sm text-muted-foreground">{t('budget.couple.fundingIn')}</dt>
              <dd><CurrencyDisplay value={current.monthlyFunding} className="text-xl font-bold" /></dd>
            </div>
            <div>
              <dt className="text-sm text-muted-foreground">{t('budget.couple.fundingNeed')}</dt>
              <dd><CurrencyDisplay value={current.monthlyNeed} className="text-xl font-bold" /></dd>
            </div>
            <div>
              <dt className="text-sm text-muted-foreground">{t(`budget.couple.${standing}`)}</dt>
              <dd><CurrencyDisplay value={delta} showSign colorBySign className="text-xl font-bold" /></dd>
              {delta < 0 && (
                <dd className="text-sm text-muted-foreground">
                  {t('budget.couple.topUp', { amount: money.amount(Math.ceil(Math.round(-delta * 100) / 2) / 100) })}
                </dd>
              )}
            </div>
          </dl>
        )}
      </CardContent>
    </Card>
  )
}

function IncomeField({ id, label, value, onChange }: {
  id: string
  label: string
  value: string
  onChange: (value: string) => void
}) {
  const { hidden } = useMoney()
  return (
    <div className="space-y-2">
      <Label htmlFor={id}>{label}</Label>
      {/* An input cannot be masked: privacy mode empties and locks it. */}
      <NumericInput
        id={id}
        value={hidden ? '' : value}
        disabled={hidden}
        placeholder={hidden ? '•••' : undefined}
        onChange={(e) => onChange(e.target.value)}
      />
    </div>
  )
}

function Part({ label, part }: { label: string; part: SplitPart }) {
  return (
    <div className="rounded-lg border border-border/60 p-3">
      <p className="text-sm text-muted-foreground">
        {label} · <span className="tabular-nums">{formatPercent(part.percent, { fractionDigits: 1 })}</span>
      </p>
      <CurrencyDisplay value={part.amount} className="text-xl font-bold" />
    </div>
  )
}

function ContributionSimulator({ data, current }: { data: CoupleBalance; current: CoupleWindow }) {
  const { t } = useTranslation()
  const [mode, setMode] = useState<SplitMode>('equal')
  const [withProvision, setWithProvision] = useState(true)
  const [myIncome, setMyIncome] = useState(data.monthlyIncome > 0 ? String(data.monthlyIncome) : '')
  const [partnerIncome, setPartnerIncome] = useStoredAmount('partner_income')
  const need = withProvision ? current.monthlyNeed : current.everydayRate
  const split = splitNeed(need, mode, parseAmount(myIncome), parseAmount(partnerIncome))

  return (
    <Card>
      <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-2">
        <CardTitle className="text-base">{t('budget.couple.simulator')}</CardTitle>
        <Tabs value={mode} onValueChange={(value) => setMode(value as SplitMode)}>
          <TabsList aria-label={t('budget.couple.simulator')}>
            <TabsTrigger value="equal" className="flex-none px-3">{t('budget.couple.equal')}</TabsTrigger>
            <TabsTrigger value="prorata" className="flex-none px-3">{t('budget.couple.prorata')}</TabsTrigger>
          </TabsList>
        </Tabs>
      </CardHeader>
      <CardContent className="space-y-4">
        {mode === 'prorata' && (
          <div className="grid grid-cols-1 items-end gap-4 sm:grid-cols-2">
            <IncomeField id="couple-my-income" label={t('budget.couple.myIncome')} value={myIncome} onChange={setMyIncome} />
            <IncomeField id="couple-partner-income" label={t('budget.couple.partnerIncome')} value={partnerIncome} onChange={setPartnerIncome} />
          </div>
        )}
        <label className="flex items-center gap-2 text-sm">
          <Switch size="sm" checked={withProvision} onCheckedChange={setWithProvision} />
          {t('budget.couple.includeProvision')}
        </label>
        <p className="text-sm text-muted-foreground">
          {t('common.labelColon', { label: t('budget.couple.need') })}{' '}
          <CurrencyDisplay value={need} className="font-medium text-foreground" />
        </p>
        {split ? (
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <Part label={t('budget.couple.me')} part={split.me} />
            <Part label={t('budget.couple.partner')} part={split.partner} />
          </div>
        ) : (
          <p className="text-sm text-muted-foreground">{t('budget.couple.incomesMissing')}</p>
        )}
      </CardContent>
    </Card>
  )
}

function TricountRow({ tricount }: { tricount: CoupleTricount }) {
  const { t } = useTranslation()
  const standing = tricount.balance > 0 ? 'owedToYou' : tricount.balance < 0 ? 'youOwe' : 'settled'
  return (
    <li className="flex flex-wrap items-center gap-x-3 gap-y-1 py-3 first:pt-0 last:pb-0">
      <div className="min-w-0 flex-1">
        <div className="flex flex-wrap items-center gap-2">
          <p className="truncate text-sm font-medium">{tricount.title}</p>
          {tricount.needsReview > 0 && (
            <Badge variant="secondary">{t('budget.couple.toReview', { count: tricount.needsReview })}</Badge>
          )}
        </div>
        {tricount.lastSyncedAt != null && (
          <p className="text-sm text-muted-foreground">
            {t('budget.couple.syncedOn', { date: formatDate(tricount.lastSyncedAt) })}
          </p>
        )}
      </div>
      <div className="text-right">
        <p className="text-sm text-muted-foreground">{t(`budget.couple.${standing}`)}</p>
        {tricount.balance !== 0 && (
          <CurrencyDisplay value={Math.abs(tricount.balance)} className="text-base font-semibold" />
        )}
      </div>
    </li>
  )
}

function CategoryBars({ categories }: { categories: CoupleCategory[] }) {
  const { t } = useTranslation()
  const largest = categories[0]?.monthlyAmount ?? 0
  if (categories.length === 0) {
    return <p className="text-sm text-muted-foreground">{t('budget.couple.noSpending')}</p>
  }
  return (
    <ul className="space-y-3">
      {categories.map((category) => (
        <li key={category.categoryId ?? 'none'} className="space-y-1">
          <div className="flex items-center gap-2 text-sm">
            <ColorDot color={category.color} />
            <span className="truncate">{category.name ?? t('budget.flow.node.uncategorized')}</span>
            <CurrencyDisplay value={category.monthlyAmount} className="ml-auto shrink-0 font-medium" />
          </div>
          <div className="h-2 w-full overflow-hidden rounded-full bg-muted" aria-hidden="true">
            <div
              className="h-full rounded-full"
              style={{
                width: `${Math.max((category.monthlyAmount / largest) * 100, 2)}%`,
                backgroundColor: category.color || FALLBACK_COLOR,
              }}
            />
          </div>
        </li>
      ))}
    </ul>
  )
}

/** What the Tricounts cost at 100%, whoever paid. */
function TricountSpending({ current }: { current: CoupleWindow }) {
  const { t } = useTranslation()
  return (
    <div className="mt-4 space-y-3 border-t border-border/60 pt-4">
      <div>
        <p className="text-sm text-muted-foreground">{t('budget.couple.tricountSpending')}</p>
        <CurrencyDisplay value={current.tricountMonthlyAvg} className="text-xl font-bold" />
        <p className="text-sm text-muted-foreground">
          {t('budget.couple.averagedOver', { count: current.tricountMonthsCovered })}
        </p>
      </div>
      <CategoryBars categories={current.tricountCategories} />
    </div>
  )
}

function TricountCard({ tricounts, current }: { tricounts: CoupleTricount[]; current: CoupleWindow }) {
  const { t } = useTranslation()
  return (
    <Card>
      <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-2">
        <CardTitle className="text-base">{t('budget.couple.tricount')}</CardTitle>
        <Link to="/sync?tab=tricount" className="text-sm font-medium text-primary underline-offset-4 hover:underline">
          {t('budget.couple.openTricount')}
        </Link>
      </CardHeader>
      <CardContent>
        {tricounts.length === 0 ? (
          <p className="text-sm text-muted-foreground">{t('budget.couple.noTricount')}</p>
        ) : (
          <ul className="divide-y divide-border/60">
            {tricounts.map((tricount) => <TricountRow key={tricount.connectionId} tricount={tricount} />)}
          </ul>
        )}
        {tricounts.length > 0 && current.tricountMonthsCovered > 0 && <TricountSpending current={current} />}
      </CardContent>
    </Card>
  )
}

const SOURCES = { all: 'combinedCategories', joint: 'categories', tricount: 'tricountCategories' } as const
type Source = keyof typeof SOURCES

function SharedSpending({ current, withTricount }: { current: CoupleWindow; withTricount: boolean }) {
  const { t } = useTranslation()
  const [picked, setPicked] = useState<Source>('all')
  const source = withTricount ? picked : 'joint'
  return (
    <Card>
      <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-2">
        <CardTitle className="text-base">{t('budget.couple.categories')}</CardTitle>
        {withTricount && (
          <Tabs value={source} onValueChange={(value) => setPicked(value as Source)}>
            <TabsList aria-label={t('budget.couple.categories')}>
              {(Object.keys(SOURCES) as Source[]).map((key) => (
                <TabsTrigger key={key} value={key} className={COMPACT_TAB}>
                  {t(`budget.couple.source.${key}`)}
                </TabsTrigger>
              ))}
            </TabsList>
          </Tabs>
        )}
      </CardHeader>
      <CardContent>
        <CategoryBars categories={current[SOURCES[source]]} />
      </CardContent>
    </Card>
  )
}

/** `/budget/couple` — what the joint account costs, and what each partner should pay in. */
export function CoupleBalancePage() {
  const { t } = useTranslation()
  const { data, isLoading, isError, refetch } = useCoupleBalance()
  const [months, setMonths] = useState(3)

  if (isError) return <ErrorState message={t('budget.couple.error')} onRetry={() => void refetch()} />
  if (isLoading || !data) return <Skeleton className="h-64 w-full rounded-xl" />
  const current = data.windows.find((w) => w.months === months) ?? data.windows[0]
  const hasJoint = data.jointAccounts.length > 0
  const hasTricount = data.tricounts.length > 0

  return (
    <div className="@container space-y-4">
      {(hasJoint || hasTricount) && (
        <div className="flex justify-end">
          <Tabs value={String(months)} onValueChange={(value) => setMonths(Number(value))}>
            <TabsList aria-label={t('budget.couple.window')}>
              {data.windows.map((w) => (
                <TabsTrigger key={w.months} value={String(w.months)} className="flex-none px-3">
                  {t('budget.couple.months', { count: w.months, value: w.months })}
                </TabsTrigger>
              ))}
            </TabsList>
          </Tabs>
        </div>
      )}
      {!hasJoint ? (
        <AlertBanner variant="neutral">
          {t('budget.couple.noJointAccount')}{' '}
          <Link to="/accounts" className="font-medium text-foreground underline underline-offset-4">
            {t('budget.couple.openAccounts')}
          </Link>
        </AlertBanner>
      ) : (
        <>
          <JointKpis data={data} current={current} />
          <FundingCard current={current} />
          <ContributionSimulator data={data} current={current} />
          <BudgetLensContext.Provider value={JOINT}>
            <CashflowForecastCard />
          </BudgetLensContext.Provider>
        </>
      )}
      <TricountCard tricounts={data.tricounts} current={current} />
      {hasJoint && <SharedSpending current={current} withTricount={hasTricount} />}
    </div>
  )
}
