import type { Category, CategoryKind } from '@/types/api'

export interface CategoryOption {
  category: Category
  /** Set on a sub-category. */
  parentName: string | null
  /** True when the parent's own row sits above this one, so its name need not be repeated. */
  nested: boolean
}

export interface CategoryGroup {
  kind: CategoryKind
  options: CategoryOption[]
}

const KIND_ORDER: CategoryKind[] = ['INCOME', 'EXPENSE', 'TRANSFER']

/** Lowercase without accents, so `sante` finds « Santé ». */
function fold(value: string): string {
  return value.normalize('NFD').replace(/[̀-ͯ]/g, '').toLowerCase()
}

/**
 * The categories grouped by kind, each sub-category right under its parent, restricted to those
 * whose name or parent's name holds every word of `query`.
 */
export function groupCategories(categories: Category[], query = ''): CategoryGroup[] {
  const byId = new Map(categories.map((c) => [c.id, c]))
  const words = fold(query).split(/\s+/).filter(Boolean)
  const parentOf = (c: Category) => (c.parentId == null ? undefined : byId.get(c.parentId))
  const matches = (c: Category) => {
    const text = fold(`${c.name} ${parentOf(c)?.name ?? ''}`)
    return words.every((word) => text.includes(word))
  }

  return KIND_ORDER.flatMap((kind) => {
    const options = categories
      // A sub-category whose parent is not in the list (archived, already budgeted) stands alone.
      .filter((c) => c.kind === kind && !parentOf(c))
      .flatMap((root) => {
        const showRoot = matches(root)
        const children = categories.filter((c) => c.parentId === root.id && matches(c))
        return [
          ...(showRoot ? [{ category: root, parentName: null, nested: false }] : []),
          ...children.map((category) => ({ category, parentName: root.name, nested: showRoot })),
        ]
      })
    return options.length > 0 ? [{ kind, options }] : []
  })
}
