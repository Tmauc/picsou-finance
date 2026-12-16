import '@testing-library/jest-dom/vitest'
import { fireEvent, render, screen } from '@testing-library/react'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { SimulatedLoan } from '@/components/loan/LoanSimulatorCard'
import type { LoanSummary, RealEstateMetadata } from '@/types/api'
import { HousingCostCard } from './HousingCostCard'

const mocks = vi.hoisted(() => ({
  mutate: vi.fn(),
  isPending: false,
  isError: false,
  error: null as unknown,
}))

vi.mock('@/features/accounts/hooks', () => ({
  useUpdateRealEstateMetadata: () => ({
    mutate: mocks.mutate,
    isPending: mocks.isPending,
    isError: mocks.isError,
    error: mocks.error,
  }),
}))

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key, i18n: { resolvedLanguage: 'en', language: 'en' } }),
}))
vi.mock('@/components/shared/CurrencyDisplay', () => ({
  CurrencyDisplay: ({ value }: { value: number }) => <span>{value}</span>,
}))

const loan = (summary: Partial<LoanSummary>, sharePercent: number): SimulatedLoan => ({
  accountId: 1, name: 'Loan', sharePercent,
  data: { summary: { remainingInstallments: 10, ...summary } as LoanSummary, schedule: [] },
})
const half = loan({ monthlyInterest: 150, monthlyInsurance: 20, monthlyCapital: 400 }, 50)
const repaid = loan({ remainingInstallments: 0, monthlyInterest: 99, monthlyInsurance: 9, monthlyCapital: 9 }, 50)

const baseMetadata = (overrides: Partial<RealEstateMetadata> = {}): RealEstateMetadata => ({
  purchasePrice: 300000,
  purchaseDate: '2022-05-01',
  agencyFees: 10000,
  notaryFees: 22000,
  worksCost: 0,
  costBasis: 332000,
  propertyType: 'APARTMENT',
  propertyKind: 'APARTMENT',
  category: 'PRIMARY_RESIDENCE',
  description: null,
  address: '10 rue Test',
  postalCode: '92700',
  city: 'Colombes',
  country: 'FR',
  inseeCode: '92025',
  latitude: null,
  longitude: null,
  geocodeScore: null,
  geocodedAt: null,
  surfaceArea: 72,
  landArea: null,
  constructionYear: 2010,
  rooms: 3,
  bedrooms: 2,
  bathrooms: 1,
  floorNumber: 2,
  floorsTotal: 5,
  hasElevator: true,
  garageCount: 1,
  parkingCount: 0,
  hasGarden: false,
  hasTerrace: false,
  hasBalcony: true,
  energyClass: 'C',
  valuationMode: 'ESTIMATED',
  lastValuedAt: null,
  rentalIncome: 0,
  annualPropertyTax: null,
  monthlyCharges: null,
  ...overrides,
})

describe('HousingCostCard', () => {
  beforeEach(() => {
    mocks.mutate.mockReset()
    mocks.isPending = false
    mocks.isError = false
    mocks.error = null
  })

  it('separates what is lost from what is saved, for the part then for the whole', () => {
    render(
      <HousingCostCard
        accountId={7}
        metadata={baseMetadata()}
        canEdit
        sharePercent={60}
        loans={[half, repaid]}
      />,
    )
    expect(screen.getByTestId('housing-lost')).toHaveTextContent('170')
    expect(screen.getByTestId('housing-saved')).toHaveTextContent('400')

    fireEvent.change(screen.getByLabelText('property.housingCost.taxField'), { target: { value: '1200' } })
    fireEvent.change(screen.getByLabelText('property.housingCost.chargesField'), { target: { value: '50' } })
    expect(screen.getByTestId('housing-lost')).toHaveTextContent('260')

    fireEvent.mouseDown(screen.getByRole('tab', { name: 'shareToggle.whole' }), { button: 0 })
    expect(screen.getByTestId('housing-lost')).toHaveTextContent('490')
    expect(screen.getByTestId('housing-saved')).toHaveTextContent('800')
  })

  it('prefills from database metadata, persists changes and shows discreet feedback', () => {
    mocks.mutate.mockImplementation((_vars, opts?: { onSuccess?: () => void }) => opts?.onSuccess?.())
    const initial = baseMetadata({ annualPropertyTax: 1200, monthlyCharges: 150 })
    const { rerender } = render(
      <HousingCostCard accountId={7} metadata={initial} canEdit sharePercent={100} loans={[]} />,
    )

    expect(screen.getByLabelText('property.housingCost.taxField')).toHaveValue('1200')
    expect(screen.getByLabelText('property.housingCost.chargesField')).toHaveValue('150')
    expect(screen.getByTestId('housing-lost')).toHaveTextContent('250')
    expect(screen.getByRole('button', { name: 'common.save' })).toBeDisabled()

    fireEvent.change(screen.getByLabelText('property.housingCost.taxField'), { target: { value: '1800' } })
    fireEvent.change(screen.getByLabelText('property.housingCost.chargesField'), { target: { value: '' } })
    const saveButton = screen.getByRole('button', { name: 'common.save' })
    expect(saveButton).toBeEnabled()

    fireEvent.click(saveButton)
    expect(mocks.mutate).toHaveBeenCalledTimes(1)
    expect(mocks.mutate.mock.calls[0][0]).toEqual({
      id: 7,
      data: expect.objectContaining({
        purchasePrice: 300000,
        city: 'Colombes',
        annualPropertyTax: 1800,
        monthlyCharges: null,
      }),
    })

    // After refetch returns the updated metadata, feedback stays visible while clean.
    rerender(
      <HousingCostCard
        accountId={7}
        metadata={baseMetadata({ annualPropertyTax: 1800, monthlyCharges: null })}
        canEdit
        sharePercent={100}
        loans={[]}
      />,
    )
    expect(screen.getByRole('status')).toHaveTextContent('property.housingCost.savedFeedback')
    expect(screen.getByRole('button', { name: 'common.save' })).toBeDisabled()
  })

  it('rejects negative inputs', () => {
    render(
      <HousingCostCard
        accountId={7}
        metadata={baseMetadata({ annualPropertyTax: 1200, monthlyCharges: 80 })}
        canEdit
        sharePercent={100}
        loans={[]}
      />,
    )
    fireEvent.change(screen.getByLabelText('property.housingCost.taxField'), { target: { value: '-10' } })
    expect(screen.getByLabelText('property.housingCost.taxField')).toHaveAttribute('aria-invalid', 'true')
    expect(screen.getByRole('button', { name: 'common.save' })).toBeDisabled()
  })

  it('keeps co-owners read-only while displaying their weighted share', () => {
    render(
      <HousingCostCard
        accountId={7}
        metadata={baseMetadata({ annualPropertyTax: 1200, monthlyCharges: 80 })}
        canEdit={false}
        sharePercent={50}
        loans={[]}
      />,
    )
    expect(screen.getByLabelText('property.housingCost.taxField')).toBeDisabled()
    expect(screen.getByLabelText('property.housingCost.chargesField')).toBeDisabled()
    expect(screen.queryByRole('button', { name: 'common.save' })).not.toBeInTheDocument()
    expect(screen.getByTestId('housing-lost')).toHaveTextContent('90')
  })
})
