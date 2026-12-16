import { useId, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Check } from '@phosphor-icons/react'
import { CurrencyDisplay } from '@/components/shared/CurrencyDisplay'
import { NumericInput } from '@/components/shared/NumericInput'
import { ShareToggle } from '@/components/shared/ShareToggle'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Label } from '@/components/ui/label'
import type { SimulatedLoan } from '@/components/loan/LoanSimulatorCard'
import { useUpdateRealEstateMetadata } from '@/features/accounts/hooks'
import { formatApiError } from '@/lib/errors'
import { parseAmount } from '@/lib/utils'
import type { RealEstateMetadata, RealEstateMetadataRequest } from '@/types/api'
import { housingCost } from './housing-cost'

interface HousingCostCardProps {
  accountId: number
  metadata: RealEstateMetadata
  /** Only the property's owner may persist changes. */
  canEdit: boolean
  /** The viewer's share of the property; each loan carries its own. */
  sharePercent: number
  loans: SimulatedLoan[]
}

/** Null when blank, undefined when not a non-negative number. */
function stated(raw: string): number | null | undefined {
  if (raw.trim() === '') return null
  const value = parseAmount(raw)
  return Number.isFinite(value) && value >= 0 ? value : undefined
}

function toPayload(
  metadata: RealEstateMetadata,
  annualPropertyTax: number | null,
  monthlyCharges: number | null,
): RealEstateMetadataRequest {
  return {
    purchasePrice: metadata.purchasePrice,
    purchaseDate: metadata.purchaseDate,
    agencyFees: metadata.agencyFees,
    notaryFees: metadata.notaryFees,
    worksCost: metadata.worksCost,
    propertyType: metadata.propertyType,
    category: metadata.category,
    description: metadata.description,
    address: metadata.address,
    postalCode: metadata.postalCode,
    city: metadata.city,
    country: metadata.country,
    surfaceArea: metadata.surfaceArea,
    landArea: metadata.landArea,
    constructionYear: metadata.constructionYear,
    rooms: metadata.rooms,
    bedrooms: metadata.bedrooms,
    bathrooms: metadata.bathrooms,
    floorNumber: metadata.floorNumber,
    floorsTotal: metadata.floorsTotal,
    hasElevator: metadata.hasElevator,
    garageCount: metadata.garageCount,
    parkingCount: metadata.parkingCount,
    hasGarden: metadata.hasGarden,
    hasTerrace: metadata.hasTerrace,
    hasBalcony: metadata.hasBalcony,
    energyClass: metadata.energyClass,
    valuationMode: metadata.valuationMode,
    rentalIncome: metadata.rentalIncome,
    annualPropertyTax,
    monthlyCharges,
  }
}

/** What the home costs a month for good, apart from the principal that builds the owner's equity. */
export function HousingCostCard({ accountId, metadata, canEdit, sharePercent, loans }: HousingCostCardProps) {
  const [whole, setWhole] = useState(false)
  const [justSaved, setJustSaved] = useState(false)

  // Remounting on the loaded figures seeds the inputs from the server without syncing in an effect.
  const seed = `${accountId}:${metadata.annualPropertyTax ?? ''}:${metadata.monthlyCharges ?? ''}`

  return (
    <HousingCostBody
      key={seed}
      accountId={accountId}
      metadata={metadata}
      canEdit={canEdit}
      sharePercent={sharePercent}
      loans={loans}
      whole={whole}
      onWholeChange={setWhole}
      justSaved={justSaved}
      onDirty={() => setJustSaved(false)}
      onSaved={() => setJustSaved(true)}
    />
  )
}

function HousingCostBody({
  accountId,
  metadata,
  canEdit,
  sharePercent,
  loans,
  whole,
  onWholeChange,
  justSaved,
  onDirty,
  onSaved,
}: HousingCostCardProps & {
  whole: boolean
  onWholeChange: (whole: boolean) => void
  justSaved: boolean
  onDirty: () => void
  onSaved: () => void
}) {
  const { t } = useTranslation()
  const taxId = useId()
  const chargesId = useId()
  const update = useUpdateRealEstateMetadata()

  const savedTax = metadata.annualPropertyTax ?? null
  const savedCharges = metadata.monthlyCharges ?? null
  const [taxRaw, setTaxRaw] = useState(() => (savedTax != null ? String(savedTax) : ''))
  const [chargesRaw, setChargesRaw] = useState(() => (savedCharges != null ? String(savedCharges) : ''))

  const yearlyTax = stated(taxRaw)
  const monthlyCharges = stated(chargesRaw)
  const isValid = yearlyTax !== undefined && monthlyCharges !== undefined
  const isDirty = isValid && (yearlyTax !== savedTax || monthlyCharges !== savedCharges)

  const shared = sharePercent < 100 || loans.some((loan) => loan.sharePercent < 100)
  const cost = housingCost({
    loans,
    sharePercent,
    whole,
    yearlyTax: yearlyTax ?? 0,
    monthlyCharges: monthlyCharges ?? 0,
  })
  const rows = [
    { key: 'interest', value: cost.interest },
    { key: 'insurance', value: cost.insurance },
    { key: 'tax', value: cost.tax },
    { key: 'charges', value: cost.charges },
  ]

  const save = (e: React.FormEvent) => {
    e.preventDefault()
    if (!canEdit || !isValid || !isDirty || update.isPending) return
    update.mutate(
      { id: accountId, data: toPayload(metadata, yearlyTax, monthlyCharges) },
      { onSuccess: onSaved },
    )
  }

  return (
    <Card>
      <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-3 pb-3">
        <CardTitle className="text-base">{t('property.housingCost.title')}</CardTitle>
        {shared && <ShareToggle whole={whole} onChange={onWholeChange} />}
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
        <form onSubmit={save} className="space-y-3">
          <div className="grid gap-4 @[30rem]:grid-cols-2">
            <div className="space-y-2">
              <Label htmlFor={taxId}>{t('property.housingCost.taxField')}</Label>
              <NumericInput
                id={taxId}
                value={taxRaw}
                disabled={!canEdit}
                aria-invalid={yearlyTax === undefined || undefined}
                onChange={(e) => {
                  setTaxRaw(e.target.value)
                  onDirty()
                }}
              />
            </div>
            <div className="space-y-2">
              <Label htmlFor={chargesId}>{t('property.housingCost.chargesField')}</Label>
              <NumericInput
                id={chargesId}
                value={chargesRaw}
                disabled={!canEdit}
                aria-invalid={monthlyCharges === undefined || undefined}
                onChange={(e) => {
                  setChargesRaw(e.target.value)
                  onDirty()
                }}
              />
            </div>
          </div>

          {update.isError && (
            <p role="alert" className="text-sm text-destructive">
              {formatApiError(update.error, t, 'property.form.saveError')}
            </p>
          )}

          {canEdit && (
            <div className="flex items-center justify-end gap-3">
              {justSaved && !isDirty && (
                <span role="status" className="inline-flex items-center gap-1 text-xs text-muted-foreground">
                  <Check className="size-3.5" aria-hidden="true" />
                  {t('property.housingCost.savedFeedback')}
                </span>
              )}
              <Button type="submit" size="sm" disabled={update.isPending || !isDirty || !isValid}>
                {update.isPending ? t('common.loading') : t('common.save')}
              </Button>
            </div>
          )}
        </form>
        <p className="text-sm text-muted-foreground">{t('property.housingCost.note')}</p>
      </CardContent>
    </Card>
  )
}
