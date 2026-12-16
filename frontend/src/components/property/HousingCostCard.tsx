import { useId, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { CurrencyDisplay } from '@/components/shared/CurrencyDisplay'
import { NumericInput } from '@/components/shared/NumericInput'
import { ShareToggle } from '@/components/shared/ShareToggle'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Label } from '@/components/ui/label'
import type { SimulatedLoan } from '@/components/loan/LoanSimulatorCard'
import { useStoredAmount } from '@/features/budget/stored-amount'
import { parseAmount } from '@/lib/utils'
import { housingCost } from './housing-cost'

interface HousingCostCardProps {
  accountId: number
  /** The viewer's share of the property; each loan carries its own. */
  sharePercent: number
  loans: SimulatedLoan[]
}

/** Undefined when the text is no positive number. */
function stated(raw: string): number | undefined {
  if (raw.trim() === '') return 0
  const value = parseAmount(raw)
  return Number.isFinite(value) && value >= 0 ? value : undefined
}

/** What the home costs a month for good, apart from the principal that builds the owner's equity. */
export function HousingCostCard({ accountId, sharePercent, loans }: HousingCostCardProps) {
  const { t } = useTranslation()
  const taxId = useId()
  const chargesId = useId()
  const [whole, setWhole] = useState(false)
  const [taxRaw, setTaxRaw] = useStoredAmount(`property_tax_${accountId}`)
  const [chargesRaw, setChargesRaw] = useStoredAmount(`property_charges_${accountId}`)

  const yearlyTax = stated(taxRaw)
  const monthlyCharges = stated(chargesRaw)
  const shared = sharePercent < 100 || loans.some((loan) => loan.sharePercent < 100)
  const cost = housingCost({
    loans, sharePercent, whole, yearlyTax: yearlyTax ?? 0, monthlyCharges: monthlyCharges ?? 0,
  })
  const rows = [
    { key: 'interest', value: cost.interest },
    { key: 'insurance', value: cost.insurance },
    { key: 'tax', value: cost.tax },
    { key: 'charges', value: cost.charges },
  ]

  return (
    <Card>
      <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-3 pb-3">
        <CardTitle className="text-base">{t('property.housingCost.title')}</CardTitle>
        {shared && <ShareToggle whole={whole} onChange={setWhole} />}
      </CardHeader>
      <CardContent className="@container space-y-4">
        <div className="grid gap-3 @[30rem]:grid-cols-2">
          <div className="rounded-xl bg-muted/40 px-4 py-3">
            <p className="text-sm text-muted-foreground">{t('property.housingCost.lost')}</p>
            <p className="mt-1 text-2xl font-semibold" data-testid="housing-lost">
              <CurrencyDisplay value={cost.lost} />
            </p>
          </div>
          <div className="rounded-xl bg-muted/40 px-4 py-3">
            <p className="text-sm text-muted-foreground">{t('property.housingCost.saved')}</p>
            <p className="mt-1 text-2xl font-semibold" data-testid="housing-saved">
              <CurrencyDisplay value={cost.principal} />
            </p>
          </div>
        </div>
        <dl className="divide-y divide-border/60">
          {rows.map(({ key, value }) => (
            <div key={key} className="flex items-baseline justify-between gap-3 py-2 text-sm">
              <dt className="text-muted-foreground">{t(`property.housingCost.${key}`)}</dt>
              <dd className="font-medium"><CurrencyDisplay value={value} /></dd>
            </div>
          ))}
        </dl>
        <div className="grid gap-4 @[30rem]:grid-cols-2">
          <div className="space-y-2">
            <Label htmlFor={taxId}>{t('property.housingCost.taxField')}</Label>
            <NumericInput
              id={taxId}
              value={taxRaw}
              aria-invalid={yearlyTax === undefined || undefined}
              onChange={(e) => setTaxRaw(e.target.value)}
            />
          </div>
          <div className="space-y-2">
            <Label htmlFor={chargesId}>{t('property.housingCost.chargesField')}</Label>
            <NumericInput
              id={chargesId}
              value={chargesRaw}
              aria-invalid={monthlyCharges === undefined || undefined}
              onChange={(e) => setChargesRaw(e.target.value)}
            />
          </div>
        </div>
        <p className="text-sm text-muted-foreground">{t('property.housingCost.note')}</p>
      </CardContent>
    </Card>
  )
}
