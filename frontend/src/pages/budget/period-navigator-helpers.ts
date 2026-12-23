import { capitalizeFirst } from '@/lib/utils'

export function pad2(n: number): string {
  return String(n).padStart(2, '0')
}

/** Add/subtract n days from a YYYY-MM-DD string. Uses UTC arithmetic to avoid DST drift. */
export function addDays(iso: string, n: number): string {
  const [y, m, d] = iso.split('-').map(Number)
  const date = new Date(Date.UTC(y, m - 1, d + n))
  return `${date.getUTCFullYear()}-${pad2(date.getUTCMonth() + 1)}-${pad2(date.getUTCDate())}`
}

/** Extract the 4-digit year from a YYYY-MM-DD string. */
export function yearOf(iso: string): number {
  return Number(iso.slice(0, 4))
}

/**
 * Safe YTD anchor for year y.
 * Past years  → December 31 of that year (the full year is over).
 * Current/future → todayIso (can't navigate beyond today).
 */
export function yearAnchor(y: number, currentYear: number, todayIso: string): string {
  return y < currentYear ? `${y}-12-31` : todayIso
}

/** Cycle start-of-period anchor for year y, month m (1-based), start day. */
export function cycleAnchor(y: number, m: number, cycleStartDay: number): string {
  return `${y}-${pad2(m)}-${pad2(cycleStartDay)}`
}

/** The pay cycle containing `iso`; same bounds as the backend's `cycle_for`. */
export function cycleOf(iso: string, cycleStartDay: number): { from: string; to: string } {
  const [y, m, d] = iso.split('-').map(Number)
  const first = new Date(Date.UTC(y, d >= cycleStartDay ? m - 1 : m - 2, cycleStartDay))
  const next = new Date(Date.UTC(first.getUTCFullYear(), first.getUTCMonth() + 1, cycleStartDay))
  return { from: first.toISOString().slice(0, 10), to: addDays(next.toISOString().slice(0, 10), -1) }
}

/** A cycle is named after the month it ends in. */
export function cycleName(to: string, locale: string, month: 'long' | 'short' = 'long'): string {
  const format = new Intl.DateTimeFormat(locale, { month, year: 'numeric', timeZone: 'UTC' })
  return capitalizeFirst(format.format(new Date(to)), locale)
}

/** The cycle's name, followed by its dates unless it is the calendar month. */
export function cycleLabel(
  cycle: { from: string; to: string },
  cycleStartDay: number,
  locale: string,
): string {
  const name = cycleName(cycle.to, locale)
  if (cycleStartDay === 1) return name
  const day = new Intl.DateTimeFormat(locale, { day: 'numeric', month: 'short', timeZone: 'UTC' })
  return `${name} · ${day.format(new Date(cycle.from))} → ${day.format(new Date(cycle.to))}`
}
