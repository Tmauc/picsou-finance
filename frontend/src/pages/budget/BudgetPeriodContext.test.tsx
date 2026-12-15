import '@testing-library/jest-dom/vitest'
import { describe, it, expect, beforeEach } from 'vitest'
import { renderHook, act } from '@testing-library/react'
import { useBudgetLens } from '@/features/budget/lens'
import { BudgetPeriodProvider, useBudgetPeriod } from './BudgetPeriodContext'

const ANCHOR_KEY = 'picsou_budget_anchor'
const PERIOD_KEY = 'picsou_budget_period'
const CUSTOM_FROM_KEY = 'picsou_budget_custom_from'
const CUSTOM_TO_KEY = 'picsou_budget_custom_to'

describe('BudgetPeriodContext', () => {
  beforeEach(() => {
    sessionStorage.clear()
  })

  it('defaults to CYCLE with undefined anchor and undefined customRange when sessionStorage is empty', () => {
    const { result } = renderHook(() => useBudgetPeriod(), {
      wrapper: BudgetPeriodProvider,
    })
    expect(result.current.period).toBe('CYCLE')
    expect(result.current.anchor).toBeUndefined()
    expect(result.current.customRange).toBeUndefined()
    expect(result.current.customFrom).toMatch(/^\d{4}-\d{2}-01$/)
    expect(result.current.customTo).toMatch(/^\d{4}-\d{2}-\d{2}$/)
  })

  it('setAnchor writes the value to sessionStorage and updates anchor', () => {
    const { result } = renderHook(() => useBudgetPeriod(), {
      wrapper: BudgetPeriodProvider,
    })
    act(() => {
      result.current.setAnchor('2024-03-01')
    })
    expect(sessionStorage.getItem(ANCHOR_KEY)).toBe('2024-03-01')
    expect(result.current.anchor).toBe('2024-03-01')
  })

  it('setAnchor(undefined) removes the value from sessionStorage and resets anchor', () => {
    sessionStorage.setItem(ANCHOR_KEY, '2024-03-01')
    const { result } = renderHook(() => useBudgetPeriod(), {
      wrapper: BudgetPeriodProvider,
    })
    act(() => {
      result.current.setAnchor(undefined)
    })
    expect(sessionStorage.getItem(ANCHOR_KEY)).toBeNull()
    expect(result.current.anchor).toBeUndefined()
  })

  it('persists period and custom date range to sessionStorage and exposes customRange only in CUSTOM mode', () => {
    const { result } = renderHook(() => useBudgetPeriod(), {
      wrapper: BudgetPeriodProvider,
    })

    act(() => {
      result.current.setPeriod('ALL')
    })
    expect(sessionStorage.getItem(PERIOD_KEY)).toBe('ALL')
    expect(result.current.period).toBe('ALL')
    expect(result.current.customRange).toBeUndefined()

    act(() => {
      result.current.setCustomFrom('2025-02-01')
      result.current.setCustomTo('2025-08-15')
      result.current.setPeriod('CUSTOM')
    })
    expect(sessionStorage.getItem(PERIOD_KEY)).toBe('CUSTOM')
    expect(sessionStorage.getItem(CUSTOM_FROM_KEY)).toBe('2025-02-01')
    expect(sessionStorage.getItem(CUSTOM_TO_KEY)).toBe('2025-08-15')
    expect(result.current.customRange).toEqual({ from: '2025-02-01', to: '2025-08-15' })

    act(() => {
      result.current.setPeriod('YTD')
    })
    expect(result.current.customRange).toBeUndefined()
    expect(result.current.customFrom).toBe('2025-02-01')
    expect(result.current.customTo).toBe('2025-08-15')
  })

  it('a fresh provider reads persisted period, anchor, and custom range from sessionStorage', () => {
    sessionStorage.setItem(PERIOD_KEY, 'CUSTOM')
    sessionStorage.setItem(ANCHOR_KEY, '2024-06-01')
    sessionStorage.setItem(CUSTOM_FROM_KEY, '2024-01-15')
    sessionStorage.setItem(CUSTOM_TO_KEY, '2024-11-30')

    const { result } = renderHook(() => useBudgetPeriod(), {
      wrapper: BudgetPeriodProvider,
    })
    expect(result.current.period).toBe('CUSTOM')
    expect(result.current.anchor).toBe('2024-06-01')
    expect(result.current.customFrom).toBe('2024-01-15')
    expect(result.current.customTo).toBe('2024-11-30')
    expect(result.current.customRange).toEqual({ from: '2024-01-15', to: '2024-11-30' })
  })

  it('falls back safely when sessionStorage holds invalid period or custom date values', () => {
    sessionStorage.setItem(PERIOD_KEY, 'INVALID')
    sessionStorage.setItem(CUSTOM_FROM_KEY, 'not-a-date')
    sessionStorage.setItem(CUSTOM_TO_KEY, '')

    const { result } = renderHook(() => useBudgetPeriod(), {
      wrapper: BudgetPeriodProvider,
    })
    expect(result.current.period).toBe('CYCLE')
    expect(result.current.customFrom).toMatch(/^\d{4}-\d{2}-01$/)
    expect(result.current.customTo).toMatch(/^\d{4}-\d{2}-\d{2}$/)
  })

  it('keeps the scope and the off-net-worth switch when the section is left and opened again', () => {
    const first = renderHook(() => ({ ...useBudgetPeriod(), lens: useBudgetLens() }), { wrapper: BudgetPeriodProvider })
    expect(first.result.current.lens).toEqual({ scope: 'me', includeOffNetWorth: true })
    act(() => {
      first.result.current.setScope('joint')
      first.result.current.setIncludeOffNetWorth(false)
    })
    expect(first.result.current.lens).toEqual({ scope: 'joint', includeOffNetWorth: false })
    first.unmount()

    const second = renderHook(() => useBudgetPeriod(), { wrapper: BudgetPeriodProvider })
    expect(second.result.current.scope).toBe('joint')
    expect(second.result.current.includeOffNetWorth).toBe(false)
  })

  it('ignores an unknown stored scope', () => {
    sessionStorage.setItem('picsou_budget_scope', 'everyone')
    const { result } = renderHook(() => useBudgetPeriod(), { wrapper: BudgetPeriodProvider })
    expect(result.current.scope).toBe('me')
  })
})
