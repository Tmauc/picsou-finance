import type { RecurringCadence, RecurringOccurrence, RecurringSeries, RecurringStatus } from '@/types/api'

export interface CalendarEvent {
  key: string
  seriesId: number
  label: string
  dueDate: string
  expectedAmount: number
  rawAmount?: number
  sharePercent?: number
  cadence?: RecurringCadence
  status?: RecurringStatus
  creditCardPayment?: boolean
  rewardPoints?: number
  merchantBrandId?: number | null
  merchantColor?: string | null
  merchantMonogram?: string | null
}

export interface CalendarDayCell {
  isoDate: string
  dayNumber: number
  inCurrentMonth: boolean
}

export interface MonthTotals {
  expenses: number
  income: number
  net: number
  rawExpenses: number
  rawIncome: number
  hasShared: boolean
  count: number
}

function pad2(n: number): string {
  return String(n).padStart(2, '0')
}

export function formatIsoDate(year: number, monthIndex: number, day: number): string {
  return `${year}-${pad2(monthIndex + 1)}-${pad2(day)}`
}

export function parseIsoDate(iso: string): { year: number; monthIndex: number; day: number } | null {
  const m = /^(\d{4})-(\d{2})-(\d{2})/.exec(iso)
  if (!m) return null
  return {
    year: Number(m[1]),
    monthIndex: Number(m[2]) - 1,
    day: Number(m[3]),
  }
}

function daysInMonth(year: number, monthIndex: number): number {
  return new Date(Date.UTC(year, monthIndex + 1, 0)).getUTCDate()
}

function stepDate(
  anchorYear: number,
  anchorMonthIndex: number,
  anchorDay: number,
  cadence: RecurringCadence,
  steps: number,
): string {
  if (cadence === 'WEEKLY' || cadence === 'BIWEEKLY') {
    const deltaDays = steps * (cadence === 'WEEKLY' ? 7 : 14)
    const dt = new Date(Date.UTC(anchorYear, anchorMonthIndex, anchorDay + deltaDays))
    return formatIsoDate(dt.getUTCFullYear(), dt.getUTCMonth(), dt.getUTCDate())
  }
  const monthStep = cadence === 'MONTHLY' ? 1 : cadence === 'QUARTERLY' ? 3 : 12
  const totalMonths = anchorYear * 12 + anchorMonthIndex + steps * monthStep
  const targetYear = Math.floor(totalMonths / 12)
  const targetMonthIndex = ((totalMonths % 12) + 12) % 12
  const clampedDay = Math.min(anchorDay, daysInMonth(targetYear, targetMonthIndex))
  return formatIsoDate(targetYear, targetMonthIndex, clampedDay)
}

/**
 * Projects every active (non-ignored) recurring series and backend upcoming occurrence
 * (including credit card payments) onto the requested `year`/`monthIndex` (0-based).
 */
export function projectMonthEvents(
  series: RecurringSeries[],
  calendarItems: RecurringOccurrence[],
  year: number,
  monthIndex: number,
): CalendarEvent[] {
  const monthStart = formatIsoDate(year, monthIndex, 1)
  const monthEnd = formatIsoDate(year, monthIndex, daysInMonth(year, monthIndex))

  const seriesById = new Map<number, RecurringSeries>()
  for (const s of series) {
    seriesById.set(s.id, s)
  }

  const byKey = new Map<string, CalendarEvent>()

  for (const occ of calendarItems) {
    if (occ.dueDate < monthStart || occ.dueDate > monthEnd) continue
    const parent = seriesById.get(occ.seriesId)
    if (parent && parent.status === 'IGNORED') continue
    const key = `${occ.seriesId}-${occ.dueDate}`
    byKey.set(key, {
      key,
      seriesId: occ.seriesId,
      label: occ.label,
      dueDate: occ.dueDate,
      expectedAmount: occ.expectedAmount,
      rawAmount: occ.rawAmount,
      sharePercent: occ.sharePercent,
      cadence: parent?.cadence,
      status: parent?.status,
      creditCardPayment: occ.creditCardPayment,
      rewardPoints: occ.rewardPoints,
      merchantBrandId: occ.merchantBrandId ?? parent?.merchantBrandId,
      merchantColor: occ.merchantColor ?? parent?.merchantColor,
      merchantMonogram: occ.merchantMonogram ?? parent?.merchantMonogram,
    })
  }

  for (const s of series) {
    if (s.status === 'IGNORED' || !s.nextDueDate) continue
    const anchor = parseIsoDate(s.nextDueDate)
    if (!anchor) continue

    // Compute starting step index near the target month to avoid large loops.
    let step: number
    if (s.cadence === 'WEEKLY' || s.cadence === 'BIWEEKLY') {
      const anchorMs = Date.UTC(anchor.year, anchor.monthIndex, anchor.day)
      const startMs = Date.UTC(year, monthIndex, 1)
      const periodDays = s.cadence === 'WEEKLY' ? 7 : 14
      const diffDays = Math.floor((startMs - anchorMs) / 86_400_000)
      step = Math.floor(diffDays / periodDays) - 1
    } else {
      const monthStep = s.cadence === 'MONTHLY' ? 1 : s.cadence === 'QUARTERLY' ? 3 : 12
      const diffMonths = (year - anchor.year) * 12 + (monthIndex - anchor.monthIndex)
      step = Math.floor(diffMonths / monthStep) - 1
    }

    for (let guard = 0; guard < 12; guard++) {
      const dueDate = stepDate(anchor.year, anchor.monthIndex, anchor.day, s.cadence, step)
      step += 1
      if (dueDate < monthStart) continue
      if (dueDate > monthEnd) break
      const key = `${s.id}-${dueDate}`
      if (byKey.has(key)) continue
      byKey.set(key, {
        key,
        seriesId: s.id,
        label: s.label,
        dueDate,
        expectedAmount: s.expectedAmount,
        rawAmount: s.rawAmount,
        sharePercent: s.sharePercent,
        cadence: s.cadence,
        status: s.status,
        creditCardPayment: false,
        merchantBrandId: s.merchantBrandId,
        merchantColor: s.merchantColor,
        merchantMonogram: s.merchantMonogram,
      })
    }
  }

  return [...byKey.values()].sort((a, b) => {
    if (a.dueDate !== b.dueDate) return a.dueDate.localeCompare(b.dueDate)
    return a.expectedAmount - b.expectedAmount
  })
}

/** Builds a Monday-first calendar grid covering the full weeks of `year`/`monthIndex`. */
export function buildMonthGrid(year: number, monthIndex: number): CalendarDayCell[] {
  const firstDay = new Date(Date.UTC(year, monthIndex, 1))
  // Convert Sunday=0..Saturday=6 into Monday=0..Sunday=6
  const leading = (firstDay.getUTCDay() + 6) % 7
  const totalDays = daysInMonth(year, monthIndex)
  const totalCells = Math.ceil((leading + totalDays) / 7) * 7

  const cells: CalendarDayCell[] = []
  for (let i = 0; i < totalCells; i++) {
    const dt = new Date(Date.UTC(year, monthIndex, 1 - leading + i))
    const cellYear = dt.getUTCFullYear()
    const cellMonth = dt.getUTCMonth()
    const dayNumber = dt.getUTCDate()
    cells.push({
      isoDate: formatIsoDate(cellYear, cellMonth, dayNumber),
      dayNumber,
      inCurrentMonth: cellYear === year && cellMonth === monthIndex,
    })
  }
  return cells
}

/** Summarizes weighted & raw monthly totals for the events displayed in a calendar month. */
export function summarizeMonthEvents(events: CalendarEvent[]): MonthTotals {
  let expenses = 0
  let income = 0
  let rawExpenses = 0
  let rawIncome = 0
  let hasShared = false

  for (const ev of events) {
    const isShared = ev.sharePercent != null && ev.sharePercent < 100 && ev.rawAmount != null
    if (isShared) hasShared = true
    const raw = isShared ? ev.rawAmount! : ev.expectedAmount
    if (ev.expectedAmount < 0) {
      expenses += Math.abs(ev.expectedAmount)
      rawExpenses += Math.abs(raw)
    } else if (ev.expectedAmount > 0) {
      income += ev.expectedAmount
      rawIncome += raw
    }
  }

  return {
    expenses,
    income,
    net: income - expenses,
    rawExpenses,
    rawIncome,
    hasShared,
    count: events.length,
  }
}
