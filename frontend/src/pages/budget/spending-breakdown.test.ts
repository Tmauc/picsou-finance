import { describe, expect, it } from 'vitest'
import type { CategorySpend } from '@/types/api'
import { buildSpendingDisplay } from './spending-breakdown'

function spend(overrides: Partial<CategorySpend> & { amount: number; count: number }): CategorySpend {
  return {
    categoryId: 1,
    slug: null,
    name: 'Cat',
    color: '#6366f1',
    icon: null,
    share: 0,
    parentId: null,
    parentName: null,
    parentColor: null,
    ...overrides,
  }
}

describe('buildSpendingDisplay', () => {
  it('merges direct parent spend into the parent group so the parent never appears twice at root', () => {
    const categories: CategorySpend[] = [
      spend({ categoryId: 2, name: 'Courses', amount: 120, count: 5, color: '#f59e0b' }),
      spend({
        categoryId: 51,
        name: 'Sport',
        amount: 60,
        count: 1,
        color: '#f472b6',
        parentId: 5,
        parentName: 'Loisirs',
        parentColor: '#ec4899',
      }),
      spend({ categoryId: 5, name: 'Loisirs', amount: 50, count: 3, color: '#ec4899' }),
      spend({
        categoryId: 50,
        name: 'Cinéma',
        amount: 40,
        count: 2,
        color: '#fbcfe8',
        parentId: 5,
        parentName: 'Loisirs',
        parentColor: '#ec4899',
      }),
    ]

    const display = buildSpendingDisplay(categories)

    // Root has exactly 2 items: Loisirs (150 €, 6 tx) ranked ABOVE Courses (120 €, 5 tx).
    expect(display).toHaveLength(2)
    expect(display[0].kind).toBe('group')
    if (display[0].kind !== 'group') throw new Error('expected group')
    expect(display[0].amount).toBe(150)
    expect(display[0].group).toMatchObject({
      parentId: 5,
      parentName: 'Loisirs',
      parentColor: '#ec4899',
      amount: 150,
      count: 6,
    })
    // Sub-rows inside the group are sorted descending by amount: Sport (60), direct (50), Cinéma (40).
    expect(display[0].group.rows.map((r) => [r.row.categoryId, r.row.amount, r.direct])).toEqual([
      [51, 60, false],
      [5, 50, true],
      [50, 40, false],
    ])

    expect(display[1].kind).toBe('leaf')
    if (display[1].kind !== 'leaf') throw new Error('expected leaf')
    expect(display[1].row.categoryId).toBe(2)
  })

  it('keeps a category with no active sub-categories as a standalone leaf without a General sub-row', () => {
    const categories: CategorySpend[] = [
      spend({ categoryId: 42, name: 'Crédit', amount: 900, count: 1 }),
      spend({ categoryId: 99, name: 'Divers', amount: 30, count: 2 }),
      spend({ categoryId: null, name: null, color: null, amount: 15, count: 1 }),
    ]

    const display = buildSpendingDisplay(categories)

    expect(display.map((item) => [item.kind, item.amount])).toEqual([
      ['leaf', 900],
      ['leaf', 30],
      ['leaf', 15],
    ])
  })

  it('omits any direct sub-row when a parent group only has spending in its sub-categories', () => {
    const categories: CategorySpend[] = [
      spend({
        categoryId: 10,
        name: 'Loyer',
        amount: 900,
        count: 1,
        parentId: 3,
        parentName: 'Logement',
        parentColor: '#6366f1',
      }),
      spend({
        categoryId: 11,
        name: 'Énergie',
        amount: 200,
        count: 1,
        parentId: 3,
        parentName: 'Logement',
        parentColor: '#6366f1',
      }),
    ]

    const display = buildSpendingDisplay(categories)

    expect(display).toHaveLength(1)
    expect(display[0].kind).toBe('group')
    if (display[0].kind !== 'group') throw new Error('expected group')
    expect(display[0].group.amount).toBe(1100)
    expect(display[0].group.count).toBe(2)
    expect(display[0].group.rows.every((r) => !r.direct)).toBe(true)
  })
})
