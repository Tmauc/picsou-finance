import { useState } from 'react'

const PREFIX = 'picsou_budget_amount_'

/** Amounts the member types once and keeps on this device. The server never sees them. */
export type StoredAmountKey =
  | 'partner_income'
  | 'forecast_threshold'
  | `property_tax_${number}`
  | `property_charges_${number}`

function read(key: StoredAmountKey, fallback: string): string {
  try {
    return window.localStorage.getItem(PREFIX + key) ?? fallback
  } catch {
    return fallback
  }
}

/** A text field's value kept in localStorage; `fallback` until the member types one. */
export function useStoredAmount(key: StoredAmountKey, fallback = ''): [string, (value: string) => void] {
  const [value, setValue] = useState(() => read(key, fallback))
  return [
    value,
    (next) => {
      setValue(next)
      try {
        window.localStorage.setItem(PREFIX + key, next)
      } catch {
        // Storage denied: the amount lives until the page is left.
      }
    },
  ]
}

/** Part of signing out: the next person on this browser must not read them. */
export function clearStoredAmounts(): void {
  try {
    for (const key of Object.keys(window.localStorage)) {
      if (key.startsWith(PREFIX)) window.localStorage.removeItem(key)
    }
  } catch {
    // Storage denied: nothing was kept.
  }
}
