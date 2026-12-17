import type { CategorySpend } from '@/types/api'

const round2 = (n: number): number => Math.round(n * 100) / 100

/** `localStorage` key storing the collapsed parent category IDs on `/budget/spending`. */
export const SPENDING_COLLAPSED_STORAGE_KEY = 'picsou.spending.collapsedCategories'

/** Safely read collapsed parent category IDs from `localStorage`. */
export function loadCollapsedCategories(): Set<number> {
  try {
    const raw = window.localStorage.getItem(SPENDING_COLLAPSED_STORAGE_KEY)
    if (!raw) return new Set()
    const parsed: unknown = JSON.parse(raw)
    if (!Array.isArray(parsed)) return new Set()
    return new Set(parsed.filter((v): v is number => typeof v === 'number' && Number.isInteger(v)))
  } catch {
    return new Set()
  }
}

/** Safely persist collapsed parent category IDs to `localStorage`. */
export function saveCollapsedCategories(ids: ReadonlySet<number>): void {
  try {
    const sorted = [...ids].sort((a, b) => a - b)
    window.localStorage.setItem(SPENDING_COLLAPSED_STORAGE_KEY, JSON.stringify(sorted))
  } catch {
    // Ignore storage errors (private mode, quota exceeded, or unavailable storage).
  }
}

/** A sub-row inside a parent group: either a sub-category or the parent's direct transactions. */
export interface GroupSubRow {
  row: CategorySpend
  /** True for transactions assigned directly to the parent category rather than a sub-category. */
  direct: boolean
}

/** A parent and every row that rolls up into it (sub-categories + optional direct parent spend). */
export interface ParentGroup {
  parentId: number
  parentName: string | null
  parentColor: string | null
  /** Active sub-categories and optional direct parent row, ranked largest-spend first. */
  rows: GroupSubRow[]
  amount: number
  count: number
}

export type DisplayItem =
  | { kind: 'leaf'; amount: number; row: CategorySpend }
  | { kind: 'group'; amount: number; group: ParentGroup }

/**
 * Fold the flat, per-category breakdown into a ranked list of display items: standalone leaves and
 * parent groups (each gathering its active sub-categories and any direct transactions assigned to
 * the parent itself).
 *
 * - A parent category never appears twice at root level: when it has active sub-categories in the
 *   period, its direct transactions fold into the group total/count and appear as a `direct`
 *   sub-row inside the group.
 * - A category with no active sub-categories in the period remains a simple standalone row with no
 *   spurious "General" sub-row.
 * - Both root items and sub-rows within each group are sorted by descending amount.
 */
export function buildSpendingDisplay(categories: CategorySpend[]): DisplayItem[] {
  const groups = new Map<number, ParentGroup>()

  for (const row of categories) {
    if (row.parentId == null) continue
    let group = groups.get(row.parentId)
    if (!group) {
      group = {
        parentId: row.parentId,
        parentName: row.parentName,
        parentColor: row.parentColor,
        rows: [],
        amount: 0,
        count: 0,
      }
      groups.set(row.parentId, group)
    }
    group.rows.push({ row, direct: false })
    group.amount = round2(group.amount + row.amount)
    group.count += row.count
  }

  const standalone: CategorySpend[] = []
  for (const row of categories) {
    if (row.parentId != null) continue
    const group = row.categoryId != null ? groups.get(row.categoryId) : undefined
    if (group) {
      const existingDirect = group.rows.find((entry) => entry.direct)
      if (existingDirect) {
        existingDirect.row = {
          ...existingDirect.row,
          amount: round2(existingDirect.row.amount + row.amount),
          count: existingDirect.row.count + row.count,
          share: existingDirect.row.share + row.share,
        }
      } else {
        group.rows.push({ row, direct: true })
      }
      group.amount = round2(group.amount + row.amount)
      group.count += row.count
      if (group.parentName == null && row.name != null) group.parentName = row.name
      if (group.parentColor == null && row.color != null) group.parentColor = row.color
    } else {
      standalone.push(row)
    }
  }

  for (const group of groups.values()) {
    group.rows.sort((a, b) => b.row.amount - a.row.amount)
  }

  return [
    ...standalone.map((row): DisplayItem => ({ kind: 'leaf', amount: row.amount, row })),
    ...[...groups.values()].map((group): DisplayItem => ({ kind: 'group', amount: group.amount, group })),
  ].sort((a, b) => b.amount - a.amount)
}
