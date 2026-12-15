import '@testing-library/jest-dom/vitest'
import { useState } from 'react'
import { describe, expect, it, vi } from 'vitest'
import { fireEvent, render, screen } from '@testing-library/react'
import type { Category } from '@/types/api'
import { CategorySelect } from './CategorySelect'
import { groupCategories } from './category-options'

vi.mock('react-i18next', () => ({ useTranslation: () => ({ t: (key: string) => key }) }))

function category(id: number, name: string, extra: Partial<Category> = {}): Category {
  return {
    id, name, kind: 'EXPENSE', color: null, icon: null, isDefault: true, archived: false,
    sortOrder: id, parentId: null, ...extra,
  }
}

const CATEGORIES = [
  category(1, 'Salaire', { kind: 'INCOME' }),
  category(2, 'Logement'),
  category(3, 'Restaurants'),
  category(4, 'Shopping'),
  category(5, 'Loyer', { parentId: 2 }),
  category(6, 'High-tech', { parentId: 4 }),
  category(7, 'Séphora & beauté', { parentId: 4 }),
  category(8, 'Cadeaux', { parentId: 4 }),
  category(9, 'Épargne', { kind: 'TRANSFER' }),
]

const names = (query: string) =>
  groupCategories(CATEGORIES, query).flatMap((g) => g.options.map((o) => o.category.name))

function Harness({ onChange }: { onChange: (id: number | '') => void }) {
  const [value, setValue] = useState<number | ''>('')
  return (
    <CategorySelect
      aria-label="category"
      emptyLabel="none"
      value={value}
      onChange={(next) => { setValue(next); onChange(next) }}
      categories={CATEGORIES}
    />
  )
}

function openPicker() {
  const onChange = vi.fn()
  render(<Harness onChange={onChange} />)
  fireEvent.click(screen.getByRole('combobox', { name: 'category' }))
  const search = screen.getByRole('combobox', { name: 'budget.categorize.searchCategory' })
  return { onChange, search }
}

const type = (input: HTMLElement, value: string) => fireEvent.change(input, { target: { value } })
const optionNames = () => screen.getAllByRole('option').map((o) => o.textContent)

describe('groupCategories', () => {
  it('lists each sub-category under its parent, income first and transfers last', () => {
    expect(names('')).toEqual([
      'Salaire', 'Logement', 'Loyer', 'Restaurants', 'Shopping', 'High-tech', 'Séphora & beauté',
      'Cadeaux', 'Épargne',
    ])
  })

  it.each([
    ['seph', ['Séphora & beauté']],
    ['SÉPH', ['Séphora & beauté']],
    ['tech', ['High-tech']],
    ['cad', ['Cadeaux']],
    ['rest', ['Restaurants']],
    ['loyer', ['Loyer']],
    ['epargne', ['Épargne']],
    ['shop cad', ['Cadeaux']],
    ['zzz', []],
  ])('finds %s', (query, expected) => {
    expect(names(query)).toEqual(expected)
  })

  it('keeps every sub-category of a parent whose name matches', () => {
    expect(names('shopping')).toEqual(['Shopping', 'High-tech', 'Séphora & beauté', 'Cadeaux'])
  })

  it('keeps a sub-category whose parent is not on offer', () => {
    const orphan = category(20, 'Loyer', { parentId: 99 })
    expect(groupCategories([orphan], 'loy')[0].options[0].category).toBe(orphan)
  })
})

describe('CategorySelect', () => {
  it('filters on several letters and picks with the mouse', () => {
    const { onChange, search } = openPicker()
    type(search, 'seph')
    expect(optionNames()).toEqual(['Séphora & beautéShopping'])
    fireEvent.click(screen.getByRole('option'))
    expect(onChange).toHaveBeenCalledWith(7)
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument()
    expect(screen.getByRole('combobox', { name: 'category' })).toHaveTextContent('Séphora & beauté')
  })

  it('picks the first match with Enter', () => {
    const { onChange, search } = openPicker()
    type(search, 'loyer')
    fireEvent.keyDown(search, { key: 'Enter' })
    expect(onChange).toHaveBeenCalledWith(5)
  })

  it('moves with the arrows, wraps around and announces the active option', () => {
    const { onChange, search } = openPicker()
    type(search, 'shopping')
    const active = () => document.getElementById(search.getAttribute('aria-activedescendant')!)
    expect(active()).toHaveTextContent('Shopping')
    fireEvent.keyDown(search, { key: 'ArrowDown' })
    expect(active()).toHaveTextContent('High-tech')
    fireEvent.keyDown(search, { key: 'ArrowUp' })
    fireEvent.keyDown(search, { key: 'ArrowUp' })
    expect(active()).toHaveTextContent('Cadeaux')
    fireEvent.keyDown(search, { key: 'Enter' })
    expect(onChange).toHaveBeenCalledWith(8)
  })

  it('closes on Escape without changing the value', () => {
    const { onChange, search } = openPicker()
    type(search, 'loyer')
    fireEvent.keyDown(search, { key: 'Escape' })
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument()
    expect(onChange).not.toHaveBeenCalled()
  })

  it('says so when nothing matches, and Enter picks nothing', () => {
    const { onChange, search } = openPicker()
    type(search, 'zzz')
    expect(screen.getByRole('status')).toHaveTextContent('common.noResults')
    fireEvent.keyDown(search, { key: 'Enter' })
    expect(onChange).not.toHaveBeenCalled()
  })

  it('clears the choice through the empty option', () => {
    const { onChange, search } = openPicker()
    type(search, 'loyer')
    fireEvent.keyDown(search, { key: 'Enter' })
    fireEvent.click(screen.getByRole('combobox', { name: 'category' }))
    fireEvent.click(screen.getByRole('option', { name: 'none' }))
    expect(onChange).toHaveBeenLastCalledWith('')
  })
})
