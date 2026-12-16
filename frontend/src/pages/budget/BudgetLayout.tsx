import { useTranslation } from 'react-i18next'
import { Link, NavLink, Outlet, useLocation } from 'react-router'
import { CaretDown, Check } from '@phosphor-icons/react'
import { PageHeader } from '@/components/shared/PageHeader'
import { ScrollStrip } from '@/components/shared/ScrollStrip'
import { Badge } from '@/components/ui/badge'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { cn } from '@/lib/utils'
import { prefetchRoute } from '@/app/route-prefetch'
import { useBudgetAnomalies, useUncategorized } from '@/features/budget/hooks'
import { BUDGET_NAV } from './budget-nav'
import { BudgetPeriodProvider } from './BudgetPeriodContext'
import { BudgetToolbar } from './BudgetToolbar'

const PRIMARY = BUDGET_NAV.filter((item) => !item.secondary)
const SECONDARY = BUDGET_NAV.filter((item) => item.secondary)

const tabClass = (active: boolean) =>
  cn(
    'inline-flex h-8 flex-auto items-center justify-center gap-2 rounded-md px-2.5 xl:px-3 text-sm font-medium whitespace-nowrap transition-[background-color,color]',
    active ? 'bg-primary text-primary-foreground' : 'text-muted-foreground hover:text-foreground',
  )

function prefetchOn(to: string) {
  const prefetch = () => prefetchRoute(to ? `/budget/${to}` : '/budget')
  return { onMouseEnter: prefetch, onFocus: prefetch, onTouchStart: prefetch }
}

/**
 * Shell for the whole Budget section. Uses nested routes (`/budget`, `/budget/spending`, …)
 * so each surface is deep-linkable, lazily code-split and back-button friendly.
 */
export function BudgetLayout() {
  const { t } = useTranslation()
  const location = useLocation()
  const { data: uncategorized } = useUncategorized()
  const { data: anomalies } = useBudgetAnomalies()
  const section = location.pathname.split('/')[2] ?? ''
  const current = BUDGET_NAV.find((item) => item.to === section)
  const toReview = (uncategorized?.length ?? 0) + (anomalies?.length ?? 0)

  return (
    <div className="space-y-6">
      <PageHeader title={t('budget.title')} />

      <ScrollStrip activeKey={section}>
        <nav
          aria-label={t('budget.title')}
          className="flex w-max min-w-full items-center gap-1 rounded-lg border border-border/60 bg-background/80 p-1"
        >
          {PRIMARY.map(({ section: id, to, end, labelKey, badge }) => (
            <NavLink
              key={id}
              to={to}
              end={end}
              {...prefetchOn(to)}
              className={({ isActive }) => tabClass(isActive)}
            >
              {({ isActive }) => (
                <>
                  <span>{t(labelKey)}</span>
                  {badge && toReview > 0 && (
                    <Badge
                      variant={isActive ? 'secondary' : 'outline'}
                      className={cn(
                        'h-5 px-1.5 text-xs tabular-nums',
                        isActive && 'border-transparent bg-primary-foreground/20 text-primary-foreground',
                      )}
                    >
                      {toReview}
                    </Badge>
                  )}
                </>
              )}
            </NavLink>
          ))}
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <button
                type="button"
                aria-current={current?.secondary ? 'page' : undefined}
                className={cn(tabClass(!!current?.secondary), 'gap-1.5')}
              >
                <span>{t(current?.secondary ? current.labelKey : 'budget.tab.more')}</span>
                <CaretDown className="size-3.5 opacity-75" aria-hidden="true" />
              </button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="min-w-44">
              {SECONDARY.map(({ section: id, to, labelKey }) => (
                <DropdownMenuItem key={id} asChild className="justify-between gap-2">
                  <Link to={to} {...prefetchOn(to)}>
                    <span>{t(labelKey)}</span>
                    {section === to && <Check className="size-4 text-primary" aria-hidden="true" />}
                  </Link>
                </DropdownMenuItem>
              ))}
            </DropdownMenuContent>
          </DropdownMenu>
        </nav>
      </ScrollStrip>

      {/* Provider mounts outside the keyed div so the active period filter (mode, anchor,
          custom range) survives tab switches and category drill-downs. The keyed div still
          remounts per path (entrance animation, local page state reset) while
          BudgetPeriodProvider stays alive for the whole /budget section. */}
      <BudgetPeriodProvider>
        {current?.scoped && <BudgetToolbar periodic={!!current.periodic} />}
        <div key={location.pathname} className="animate-in fade-in-0 slide-in-from-bottom-1 duration-300">
          <Outlet />
        </div>
      </BudgetPeriodProvider>
    </div>
  )
}
