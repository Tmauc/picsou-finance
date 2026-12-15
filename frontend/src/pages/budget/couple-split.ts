export type SplitMode = 'equal' | 'prorata'

export interface SplitPart {
  /** Share of the need, 0 to 100. */
  percent: number
  amount: number
}

const cents = (value: number) => Math.round(value * 100) / 100

/**
 * What each partner pays into the joint account every month. The prorata follows the two incomes
 * and needs both; null without them. The partner pays what the first part leaves, so the two
 * always add up to the need.
 */
export function splitNeed(
  need: number,
  mode: SplitMode,
  myIncome: number,
  partnerIncome: number,
): { me: SplitPart; partner: SplitPart } | null {
  let ratio = 0.5
  if (mode === 'prorata') {
    if (!(myIncome > 0) || !(partnerIncome > 0)) return null
    ratio = myIncome / (myIncome + partnerIncome)
  }
  const mine = cents(need * ratio)
  return {
    me: { percent: ratio * 100, amount: mine },
    partner: { percent: (1 - ratio) * 100, amount: cents(need - mine) },
  }
}
