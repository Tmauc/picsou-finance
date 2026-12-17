import { describe, expect, it } from 'vitest'
import {
  resolveDisplayedSharePercent,
  resolveTransactionRowDisplay,
  weighTransactionAmount,
} from './transactions'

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

describe('resolveTransactionRowDisplay', () => {
  it('displays pre-split co-payer rows at tx.amount (never re-divided) with badge and sharedTotalAmount in me scope', () => {
    expect(
      resolveTransactionRowDisplay(
        {
          amount: -100,
          personalSharePercent: null,
          sharedTotalAmount: -200,
          sharedSharePercent: 50,
        },
        'me',
      ),
    ).toEqual({
      displayAmount: -100,
      sharePercent: 50,
      rawAmount: -200,
    })

    // Uneven split & positive income
    expect(
      resolveTransactionRowDisplay(
        {
          amount: -50,
          personalSharePercent: null,
          sharedTotalAmount: -150,
          sharedSharePercent: 33.33,
        },
        'me',
      ),
    ).toEqual({
      displayAmount: -50,
      sharePercent: 33.33,
      rawAmount: -150,
    })
    expect(
      resolveTransactionRowDisplay(
        {
          amount: 100,
          personalSharePercent: null,
          sharedTotalAmount: 200,
          sharedSharePercent: 50,
        },
      ),
    ).toEqual({
      displayAmount: 100,
      sharePercent: 50,
      rawAmount: 200,
    })
  })

  it('omits co-payer badge and raw total in joint/household scopes or when share >= 100', () => {
    const coPayer = {
      amount: -100,
      personalSharePercent: null,
      sharedTotalAmount: -200,
      sharedSharePercent: 50,
    }
    expect(resolveTransactionRowDisplay(coPayer, 'joint')).toEqual({
      displayAmount: -100,
      sharePercent: null,
      rawAmount: null,
    })
    expect(resolveTransactionRowDisplay(coPayer, 'household')).toEqual({
      displayAmount: -100,
      sharePercent: null,
      rawAmount: null,
    })
    expect(
      resolveTransactionRowDisplay(
        { amount: -80, sharedTotalAmount: -80, sharedSharePercent: 100 },
        'me',
      ),
    ).toEqual({
      displayAmount: -80,
      sharePercent: null,
      rawAmount: null,
    })
  })

  it('prefers effectiveSharePercent over shared origin when both are present', () => {
    expect(
      resolveTransactionRowDisplay(
        {
          amount: -90,
          effectiveSharePercent: 50,
          sharedTotalAmount: -180,
          sharedSharePercent: 50,
        },
        'me',
      ),
    ).toEqual({
      displayAmount: -45,
      sharePercent: 50,
      rawAmount: -90,
    })
  })
})
