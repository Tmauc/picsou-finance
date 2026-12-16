import type { SimulatedLoan } from '@/components/loan/LoanSimulatorCard'

export interface HousingCostInput {
  loans: SimulatedLoan[]
  sharePercent: number
  /** The whole property instead of the viewer's part. */
  whole: boolean
  /** Both for the whole property. */
  yearlyTax: number
  monthlyCharges: number
}

const cents = (value: number) => Math.round(value * 100) / 100

/**
 * A month of housing: what is gone, and the principal that stays the owner's. A repaid loan costs
 * nothing any more. Loan figures come weighed by the viewer's share of the loan, which may differ
 * from their share of the property.
 */
export function housingCost({ loans, sharePercent, whole, yearlyTax, monthlyCharges }: HousingCostInput) {
  const part = whole ? 1 : sharePercent / 100
  const sum = (pick: (loan: SimulatedLoan) => number) =>
    cents(
      loans
        .filter((loan) => loan.sharePercent > 0 && loan.data.summary.remainingInstallments > 0)
        .reduce((total, loan) => total + pick(loan) * (whole ? 100 / loan.sharePercent : 1), 0),
    )
  const interest = sum((loan) => loan.data.summary.monthlyInterest)
  const insurance = sum((loan) => loan.data.summary.monthlyInsurance)
  const principal = sum((loan) => loan.data.summary.monthlyCapital)
  const tax = cents((yearlyTax / 12) * part)
  const charges = cents(monthlyCharges * part)
  return { interest, insurance, tax, charges, principal, lost: cents(interest + insurance + tax + charges) }
}
