import { createContext, useCallback, useContext, useMemo, useState } from 'react'
import type { ReactNode } from 'react'
import type { CustomDateRange } from '@/features/budget/hooks'
import type { CashflowPeriod } from '@/types/api'

const ANCHOR_KEY = 'picsou_budget_anchor'
const PERIOD_KEY = 'picsou_budget_period'
const CUSTOM_FROM_KEY = 'picsou_budget_custom_from'
const CUSTOM_TO_KEY = 'picsou_budget_custom_to'

const VALID_PERIODS: ReadonlySet<string> = new Set<CashflowPeriod>(['CYCLE', 'YTD', 'ALL', 'CUSTOM'])
const ISO_DATE_RE = /^\d{4}-\d{2}-\d{2}$/

function defaultCustomFrom(): string {
  const d = new Date()
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-01`
}

function defaultCustomTo(): string {
  const d = new Date()
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`
}

/**
 * Read a persisted value from sessionStorage. Wrapped in try/catch so it
 * degrades gracefully in SSR or when storage access is denied (e.g. private
 * browsing with strict settings).
 */
function readStorage(key: string): string | undefined {
  try {
    return typeof window !== 'undefined'
      ? (window.sessionStorage.getItem(key) ?? undefined)
      : undefined
  } catch {
    return undefined
  }
}

function writeStorage(key: string, value: string | undefined): void {
  try {
    if (typeof window === 'undefined') return
    if (value === undefined) {
      window.sessionStorage.removeItem(key)
    } else {
      window.sessionStorage.setItem(key, value)
    }
  } catch {
    // Ignore write failures (storage quota, private browsing, SSR).
  }
}

function readPeriod(): CashflowPeriod {
  const stored = readStorage(PERIOD_KEY)
  return stored && VALID_PERIODS.has(stored) ? (stored as CashflowPeriod) : 'CYCLE'
}

function readIsoDate(key: string, fallback: () => string): string {
  const stored = readStorage(key)
  return stored && ISO_DATE_RE.test(stored) ? stored : fallback()
}

// ─── Context ──────────────────────────────────────────────────────────────────

export interface BudgetPeriodContextValue {
  period: CashflowPeriod
  setPeriod: (period: CashflowPeriod) => void
  anchor: string | undefined
  setAnchor: (anchor: string | undefined) => void
  customFrom: string
  setCustomFrom: (from: string) => void
  customTo: string
  setCustomTo: (to: string) => void
  customRange: CustomDateRange | undefined
}

const BudgetPeriodContext = createContext<BudgetPeriodContextValue | null>(null)

// ─── Provider ─────────────────────────────────────────────────────────────────

/**
 * Mount once in BudgetLayout (outside the keyed div that remounts on tab
 * change). The full period selection (mode, anchor, custom date range) survives
 * sub-route navigation within /budget/* (such as drilling into a category and
 * returning), and is persisted to sessionStorage so it also survives leaving
 * /budget entirely and returning.
 */
export function BudgetPeriodProvider({ children }: { children: ReactNode }) {
  // Lazy initializers: read sessionStorage once at mount, not on every render.
  const [period, setPeriodState] = useState<CashflowPeriod>(() => readPeriod())
  const [anchor, setAnchorState] = useState<string | undefined>(() => readStorage(ANCHOR_KEY))
  const [customFrom, setCustomFromState] = useState<string>(() => readIsoDate(CUSTOM_FROM_KEY, defaultCustomFrom))
  const [customTo, setCustomToState] = useState<string>(() => readIsoDate(CUSTOM_TO_KEY, defaultCustomTo))

  const setPeriod = useCallback((value: CashflowPeriod) => {
    writeStorage(PERIOD_KEY, value)
    setPeriodState(value)
  }, [])

  const setAnchor = useCallback((value: string | undefined) => {
    writeStorage(ANCHOR_KEY, value)
    setAnchorState(value)
  }, [])

  const setCustomFrom = useCallback((value: string) => {
    writeStorage(CUSTOM_FROM_KEY, ISO_DATE_RE.test(value) ? value : undefined)
    setCustomFromState(value)
  }, [])

  const setCustomTo = useCallback((value: string) => {
    writeStorage(CUSTOM_TO_KEY, ISO_DATE_RE.test(value) ? value : undefined)
    setCustomToState(value)
  }, [])

  const customRange = useMemo<CustomDateRange | undefined>(
    () => (period === 'CUSTOM' ? { from: customFrom, to: customTo } : undefined),
    [period, customFrom, customTo],
  )

  const value = useMemo<BudgetPeriodContextValue>(
    () => ({
      period,
      setPeriod,
      anchor,
      setAnchor,
      customFrom,
      setCustomFrom,
      customTo,
      setCustomTo,
      customRange,
    }),
    [period, setPeriod, anchor, setAnchor, customFrom, setCustomFrom, customTo, setCustomTo, customRange],
  )

  return (
    <BudgetPeriodContext.Provider value={value}>
      {children}
    </BudgetPeriodContext.Provider>
  )
}

// ─── Hook ─────────────────────────────────────────────────────────────────────

/**
 * Access the shared budget period state (mode, anchor, custom range).
 * Must be used inside BudgetPeriodProvider.
 *
 * Co-exporting a hook alongside the provider is the standard React Context pattern.
 * react-refresh flags this as a non-component export; the suppression is intentional
 * and scoped to this one export (not a React Compiler rule — no runtime impact).
 */
// eslint-disable-next-line react-refresh/only-export-components
export function useBudgetPeriod(): BudgetPeriodContextValue {
  const ctx = useContext(BudgetPeriodContext)
  if (!ctx) throw new Error('useBudgetPeriod must be used inside BudgetPeriodProvider')
  return ctx
}
