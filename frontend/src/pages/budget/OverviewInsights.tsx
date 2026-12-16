import type { ReactNode } from 'react'
import { Info } from '@phosphor-icons/react'
import { useTranslation } from 'react-i18next'
import { CurrencyDisplay } from '@/components/shared/CurrencyDisplay'
import { MerchantAvatar } from '@/components/shared/MerchantAvatar'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import { useBudgetInsights, useBudgetSettings, useMerchantLogoUrl } from '@/features/budget/hooks'
import { useMoney } from '@/hooks/use-money'
import { signedAmountClass } from '@/lib/money'
import { cn, formatDate, formatPercent } from '@/lib/utils'
import type { BudgetInsights } from '@/types/api'
import { useBudgetPeriod } from './BudgetPeriodContext'

function InfoTip({ label, children }: { label: string; children: ReactNode }) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <button type="button" aria-label={label} className="text-muted-foreground hover:text-foreground">
          <Info className="size-3.5" aria-hidden="true" />
        </button>
      </TooltipTrigger>
      <TooltipContent className="max-w-xs">{children}</TooltipContent>
    </Tooltip>
  )
}

function SafeToSpendCard({ safe }: { safe: BudgetInsights['safeToSpend'] }) {
  const { t } = useTranslation()
  const money = useMoney()
  return (
    <Card className="py-3.5">
      <CardContent>
        <span className="text-sm text-muted-foreground">{t('budget.insights.safeToSpend')}</span>
        <p className={cn('mt-1.5 text-2xl font-bold', safe.safeToSpend < 0 && signedAmountClass(safe.safeToSpend))}>
          <CurrencyDisplay value={safe.safeToSpend} />
        </p>
        <p className="mt-1 text-sm">
          {t('budget.insights.perDay', {
            amount: money.amount(Math.max(safe.dailySafeToSpend, 0)),
            count: safe.daysRemainingInCycle,
            date: formatDate(safe.cycleEnd),
          })}
        </p>
        <p className="mt-1 text-sm text-muted-foreground">
          {t('budget.insights.safeDetail', {
            balance: money.amount(safe.liquidCheckingBalance),
            upcoming: money.amount(safe.upcomingRecurringExpenses),
          })}
        </p>
        {safe.heldBack > 0 && (
          <p className="mt-1 text-sm text-muted-foreground">
            {t('budget.insights.heldBack', { amount: money.amount(safe.heldBack) })}
          </p>
        )}
      </CardContent>
    </Card>
  )
}

/**
 * Before the pay day a cycle has spending and hardly any income: past twice the income, the exact
 * rate says nothing, so it goes to the tooltip.
 */
function rateLabel(rate: number): string {
  return rate < -1 ? `< ${formatPercent(-100, { fractionDigits: 0 })}` : formatPercent(rate * 100)
}

function SavingsRateCard({ savings }: { savings: BudgetInsights['savings'] }) {
  const { t } = useTranslation()
  const money = useMoney()
  const { liquidSavingsRate, patrimonialSavingsRate } = savings
  return (
    <Card className="py-3.5">
      <CardContent>
        <span className="text-sm text-muted-foreground">{t('budget.insights.savingsRate')}</span>
        {liquidSavingsRate == null ? (
          <p className="mt-1.5 text-sm text-muted-foreground">{t('budget.insights.noIncome')}</p>
        ) : (
          <p className="mt-1.5 flex items-center gap-1.5 text-2xl font-bold tabular-nums">
            {rateLabel(liquidSavingsRate)}
            {liquidSavingsRate < -1 && (
              <InfoTip label={t('budget.insights.savingsRateLabel')}>
                {t('budget.insights.savingsRateCapped', { rate: formatPercent(liquidSavingsRate * 100) })}
              </InfoTip>
            )}
          </p>
        )}
        {savings.exceptionalIncome > 0 && (
          <p className="mt-1 text-sm text-muted-foreground">
            {t('budget.insights.exceptionalIncome', {
              amount: money.amount(savings.exceptionalIncome),
            })}
          </p>
        )}
        {savings.hasMortgage && patrimonialSavingsRate != null && (
          <p className="mt-1 flex items-center gap-1.5 text-sm">
            {t('budget.insights.patrimonialRate', { rate: rateLabel(patrimonialSavingsRate) })}
            <InfoTip label={t('budget.insights.patrimonialLabel')}>
              {t('budget.insights.patrimonialHint', { amount: money.amount(savings.mortgagePrincipalAmortized) })}
            </InfoTip>
          </p>
        )}
      </CardContent>
    </Card>
  )
}

function TopMerchants({ merchants }: { merchants: BudgetInsights['topMerchants'] }) {
  const { t } = useTranslation()
  const { data: settings } = useBudgetSettings()
  const logoUrlFor = useMerchantLogoUrl()
  if (merchants.length === 0) return null
  return (
    <Card>
      <CardHeader>
        <CardTitle className="text-base">{t('budget.insights.topMerchants')}</CardTitle>
      </CardHeader>
      <CardContent>
        <ul className="divide-y divide-border/60">
          {merchants.map((merchant) => (
            <li key={merchant.name} className="flex items-center gap-3 py-2.5 text-sm first:pt-0 last:pb-0">
              {settings?.logoFetchEnabled && (
                <MerchantAvatar
                  label={merchant.name}
                  color={merchant.merchantColor}
                  monogram={merchant.merchantMonogram}
                  logoUrl={logoUrlFor(merchant.merchantBrandId)}
                  size="sm"
                  shape="rounded"
                />
              )}
              <div className="min-w-0 flex-1">
                <div className="flex justify-between gap-3">
                  <p className="truncate font-medium">{merchant.name}</p>
                  <CurrencyDisplay value={merchant.total} className="shrink-0 font-semibold" />
                </div>
                <div className="flex flex-wrap justify-between gap-x-3 text-muted-foreground">
                  <span>{t('budget.insights.visits', { count: merchant.visits })}</span>
                  {merchant.deltaPercent != null && (
                    <span className="tabular-nums">
                      {t('budget.insights.vsPrevious', {
                        delta: formatPercent(merchant.deltaPercent, { fractionDigits: 0, signed: true }),
                      })}
                    </span>
                  )}
                </div>
              </div>
            </li>
          ))}
        </ul>
      </CardContent>
    </Card>
  )
}

/**
 * Safe-to-spend, savings rates and top merchants. An extra on the recap: a failed or pending read
 * leaves it out rather than replacing the page. `current` is false on a past period, where the
 * money left today has no place.
 */
export function OverviewInsights({ current }: { current: boolean }) {
  const { period, anchor, customRange } = useBudgetPeriod()
  const { data } = useBudgetInsights(period, anchor, customRange)
  if (!data) return null
  return (
    <>
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
        {current && <SafeToSpendCard safe={data.safeToSpend} />}
        <SavingsRateCard savings={data.savings} />
      </div>
      <TopMerchants merchants={data.topMerchants} />
    </>
  )
}
