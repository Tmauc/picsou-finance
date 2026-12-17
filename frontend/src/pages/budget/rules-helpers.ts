import type { CategorizationRule } from '@/types/api'

/** `localStorage` key persisting whether the rules card in Budget -> Manage is collapsed. */
export const RULES_COLLAPSED_STORAGE_KEY = 'picsou.budget.rulesCollapsed'

export type RuleSortOrder = 'priority' | 'most_used' | 'least_used'

/** Safely read the collapsed preference from `localStorage`. Defaults to expanded (`false`). */
export function loadRulesCollapsed(): boolean {
  try {
    return window.localStorage.getItem(RULES_COLLAPSED_STORAGE_KEY) === 'true'
  } catch {
    return false
  }
}

/** Safely persist the collapsed preference to `localStorage`. */
export function saveRulesCollapsed(collapsed: boolean): void {
  try {
    window.localStorage.setItem(RULES_COLLAPSED_STORAGE_KEY, collapsed ? 'true' : 'false')
  } catch {
    // Ignore storage errors (private mode, quota exceeded, or unavailable storage).
  }
}

/**
 * Return a sorted copy of `rules` according to `order`.
 * Ties fall back to priority descending, then id ascending (matching backend ordering).
 */
export function sortRules(
  rules: readonly CategorizationRule[],
  order: RuleSortOrder,
): CategorizationRule[] {
  const copy = [...rules]
  if (order === 'priority') {
    return copy.sort((a, b) => b.priority - a.priority || a.id - b.id)
  }
  if (order === 'most_used') {
    return copy.sort(
      (a, b) =>
        (b.matchedCount ?? 0) - (a.matchedCount ?? 0) ||
        b.priority - a.priority ||
        a.id - b.id,
    )
  }
  return copy.sort(
    (a, b) =>
      (a.matchedCount ?? 0) - (b.matchedCount ?? 0) ||
      b.priority - a.priority ||
      a.id - b.id,
  )
}
