import { describe, expect, it } from 'vitest'
import { resolveDisplayedSharePercent, weighTransactionAmount } from './transactions'

describe('resolveDisplayedSharePercent', () => {
  it('returns null in joint and household scopes even when shares are below 100', () => {
    expect(resolveDisplayedSharePercent({ effectiveSharePercent: 50, personalSharePercent: 30 }, 'joint')).toBeNull()
    expect(resolveDisplayedSharePercent({ effectiveSharePercent: 50, personalSharePercent: 30 }, 'household')).toBeNull()
    expect(resolveDisplayedSharePercent({ personalSharePercent: 50 }, 'joint', 50)).toBeNull()
    expect(resolveDisplayedSharePercent({ personalSharePercent: 50 }, 'household', 50)).toBeNull()
  })

  it('uses effectiveSharePercent in me scope without double-dividing', () => {
    // Joint 50% account, no explicit transaction override
    expect(resolveDisplayedSharePercent({ effectiveSharePercent: 50, personalSharePercent: null }, 'me')).toBe(50)
    // Joint 50% account, explicit 30% override -> stays 30% (not 15%)
    expect(resolveDisplayedSharePercent({ effectiveSharePercent: 30, personalSharePercent: 30 }, 'me')).toBe(30)
    // Explicit 0% override
    expect(resolveDisplayedSharePercent({ effectiveSharePercent: 0, personalSharePercent: 0 }, 'me')).toBe(0)
  })

  it('returns null when share is 100 or absent', () => {
    expect(resolveDisplayedSharePercent({ personalSharePercent: null }, 'me')).toBeNull()
    expect(resolveDisplayedSharePercent({ personalSharePercent: 100 }, 'me')).toBeNull()
    // Explicit 100% personalSharePercent overrides a 50% account share fallback
    expect(resolveDisplayedSharePercent({ personalSharePercent: 100 }, 'me', 50)).toBeNull()
    expect(resolveDisplayedSharePercent({ effectiveSharePercent: 100 }, 'me', 50)).toBeNull()
  })

  it('falls back to personalSharePercent then accountSharePercent when effectiveSharePercent is absent', () => {
    expect(resolveDisplayedSharePercent({ personalSharePercent: 68.0171 })).toBe(68.0171)
    expect(resolveDisplayedSharePercent({ personalSharePercent: null }, 'me', 50)).toBe(50)
    expect(resolveDisplayedSharePercent({ personalSharePercent: 30 }, 'me', 50)).toBe(30)
  })
})

describe('weighTransactionAmount', () => {
  it('weights signed amounts with HALF_UP midpoint away from zero', () => {
    expect(weighTransactionAmount(-90, 50)).toBe(-45)
    expect(weighTransactionAmount(-90.01, 50)).toBe(-45.01)
    expect(weighTransactionAmount(90.01, 50)).toBe(45.01)
    expect(weighTransactionAmount(-23.45, 68.0171)).toBe(-15.95)
    expect(weighTransactionAmount(-90, 30)).toBe(-27)
    expect(weighTransactionAmount(-90, 100)).toBe(-90)
  })

  it('returns unsigned zero when amount or share is zero', () => {
    expect(Object.is(weighTransactionAmount(-90, 0), 0)).toBe(true)
    expect(Object.is(weighTransactionAmount(0, 50), 0)).toBe(true)
  })
})
