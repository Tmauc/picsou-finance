import { createContext, useContext } from 'react'
import type { BudgetScope } from '@/types/api'

export type { BudgetScope }

/** The perimeter the budget figures read: whose part counts, and which accounts. */
export interface BudgetLens {
  scope: BudgetScope
  includeOffNetWorth: boolean
}

export const DEFAULT_LENS: BudgetLens = { scope: 'me', includeOffNetWorth: true }

/** Set by the budget section; every other page keeps the member's own view. */
export const BudgetLensContext = createContext<BudgetLens>(DEFAULT_LENS)

export function useBudgetLens(): BudgetLens {
  return useContext(BudgetLensContext)
}

/** The query parameters of a lens, the server's defaults left out. */
export function lensParams(lens: BudgetLens): Record<string, string | boolean> {
  return {
    ...(lens.scope !== DEFAULT_LENS.scope ? { scope: lens.scope } : {}),
    ...(lens.includeOffNetWorth ? {} : { include_off_net_worth: false }),
  }
}
