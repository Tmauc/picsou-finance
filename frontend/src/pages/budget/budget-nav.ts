/**
 * The Budget module is a nested-route section (design "option C", the 1.1.0
 * redesign): one {@link BudgetLayout} with an `<Outlet/>` and these destinations.
 * `to` is relative to `/budget`; the overview is the index route (`to: ''`).
 *
 * Review is kept reachable here for now but is conceptually a *contextual* surface
 * (a nudge on the overview) rather than a permanent destination — see budget.md.
 */
export type BudgetSection =
  | 'overview'
  | 'spending'
  | 'subscriptions'
  | 'envelopes'
  | 'couple'
  | 'review'
  | 'transactions'
  | 'settings'

export interface BudgetNavItem {
  section: BudgetSection
  /** Path relative to `/budget`. Empty string = the index (overview) route. */
  to: string
  labelKey: string
  /** NavLink `end` — only the index route needs exact matching. */
  end?: boolean
  /** Whether this item carries the "to review" count badge. */
  badge?: boolean
  /** Whether the Me / Joint / Household selector applies to this surface. */
  scoped?: boolean
  /** Whether its figures follow the period selector. */
  periodic?: boolean
  /** Collapsed in the "More" menu, so the bar keeps to one line. */
  secondary?: boolean
}

export const BUDGET_NAV: BudgetNavItem[] = [
  { section: 'overview', to: '', end: true, labelKey: 'budget.tab.overview', scoped: true, periodic: true },
  { section: 'spending', to: 'spending', labelKey: 'budget.tab.cashflow', scoped: true, periodic: true },
  { section: 'subscriptions', to: 'subscriptions', labelKey: 'budget.tab.recurring', scoped: true },
  { section: 'envelopes', to: 'envelopes', labelKey: 'budget.tab.envelopes', scoped: true, periodic: true },
  { section: 'couple', to: 'couple', labelKey: 'budget.tab.couple' },
  { section: 'review', to: 'review', labelKey: 'budget.tab.categorize', badge: true },
  { section: 'transactions', to: 'transactions', labelKey: 'budget.tab.transactions', secondary: true },
  { section: 'settings', to: 'settings', labelKey: 'budget.tab.manage', secondary: true },
]
