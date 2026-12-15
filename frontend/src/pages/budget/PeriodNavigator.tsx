import { CaretLeft, CaretRight, CaretDown } from '@phosphor-icons/react'
import { useTranslation } from 'react-i18next'
import { Button } from '@/components/ui/button'
import {
  DropdownMenu,
  DropdownMenuTrigger,
  DropdownMenuContent,
  DropdownMenuItem,
} from '@/components/ui/dropdown-menu'
import { useBudgetSettings } from '@/features/budget/hooks'
import { capitalizeFirst, getLocale } from '@/lib/utils'
import type { CashflowPeriod } from '@/types/api'
import { pad2, addDays, yearOf, yearAnchor, cycleAnchor } from './period-navigator-helpers'

/** Today as YYYY-MM-DD in local time. */
function getTodayIso(): string {
  const d = new Date()
  return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())}`
}

// ─── Component ────────────────────────────────────────────────────────────────

export function PeriodNavigator({
  period,
  from,
  to,
  onAnchorChange,
}: {
  period: CashflowPeriod
  from?: string
  to?: string
  onAnchorChange: (anchorIso: string) => void
}) {
  const { t } = useTranslation()
  const { data: settings } = useBudgetSettings()
  const cycleStartDay = settings?.cycleStartDay ?? 1

  if (period === 'ALL' || period === 'CUSTOM') {
    return null
  }

  const todayIso = getTodayIso()
  const currentYear = Number(todayIso.slice(0, 4))
  const locale = getLocale()
  const effective = from ?? todayIso

  // ─── Label ─────────────────────────────────────────────────────────────────
  const labelWith = (month: 'long' | 'short'): string => {
    if (period === 'CYCLE') {
      const [ey, em, ed] = effective.split('-').map(Number)
      return capitalizeFirst(
        new Intl.DateTimeFormat(locale, {
          month,
          year: 'numeric',
          timeZone: 'UTC',
        }).format(new Date(Date.UTC(ey, em - 1, ed))),
        locale,
      )
    }
    return effective.slice(0, 4)
  }
  const label = labelWith('long')

  // ─── Next disabled: at or beyond the current period (or not yet resolved) ──
  const nextDisabled = !to || to >= todayIso

  // ─── Navigation handlers ───────────────────────────────────────────────────
  function handlePrev() {
    if (period === 'CYCLE') {
      onAnchorChange(addDays(effective, -1))
    } else {
      onAnchorChange(yearAnchor(yearOf(effective) - 1, currentYear, todayIso))
    }
  }

  function handleNext() {
    if (period === 'CYCLE') {
      onAnchorChange(addDays(to ?? todayIso, 1))
    } else {
      onAnchorChange(yearAnchor(yearOf(effective) + 1, currentYear, todayIso))
    }
  }

  // ─── Jump items ────────────────────────────────────────────────────────────
  const todayYear = Number(todayIso.slice(0, 4))
  const todayMonth = Number(todayIso.slice(5, 7))

  const jumpItems =
    period === 'CYCLE'
      ? Array.from({ length: 24 }, (_, i) => {
          // Subtract i months from today's year-month.
          const totalMonths = todayYear * 12 + (todayMonth - 1) - i
          const y = Math.floor(totalMonths / 12)
          const m = (totalMonths % 12) + 1
          const itemLabel = capitalizeFirst(
            new Intl.DateTimeFormat(locale, {
              month: 'long',
              year: 'numeric',
              timeZone: 'UTC',
            }).format(new Date(Date.UTC(y, m - 1, 1))),
            locale,
          )
          return { key: `${y}-${pad2(m)}`, label: itemLabel, anchor: cycleAnchor(y, m, cycleStartDay) }
        })
        .filter(({ anchor }) => anchor <= todayIso)
      : Array.from({ length: 6 }, (_, i) => {
          const y = currentYear - i
          return { key: String(y), label: String(y), anchor: yearAnchor(y, currentYear, todayIso) }
        })

  return (
    <div className="flex items-center">
      {/* Prev */}
      <Button
        variant="ghost"
        size="icon-xs"
        aria-label={t('budget.period.prev')}
        onClick={handlePrev}
      >
        <CaretLeft />
      </Button>

      {/* Jump dropdown — the label doubles as the trigger */}
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button
            variant="ghost"
            aria-label={label}
            className="h-8 gap-1 px-1 text-xs font-medium xl:px-2 xl:text-sm"
          >
            <span className="xl:hidden">{labelWith('short')}</span>
            <span className="max-xl:hidden">{label}</span>
            <CaretDown className="size-3.5 max-xl:hidden" />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end" className="min-w-44 max-h-72 overflow-y-auto">
          {jumpItems.map((item) => (
            <DropdownMenuItem key={item.key} onSelect={() => onAnchorChange(item.anchor)}>
              {item.label}
            </DropdownMenuItem>
          ))}
        </DropdownMenuContent>
      </DropdownMenu>

      {/* Next */}
      <Button
        variant="ghost"
        size="icon-xs"
        aria-label={t('budget.period.next')}
        onClick={handleNext}
        disabled={nextDisabled}
      >
        <CaretRight />
      </Button>
    </div>
  )
}
