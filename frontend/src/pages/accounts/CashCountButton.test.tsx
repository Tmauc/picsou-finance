import '@testing-library/jest-dom/vitest'
import { describe, expect, it, vi } from 'vitest'
import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { CashCountButton } from './CashCountButton'

const count = vi.hoisted(() => vi.fn())

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key, i18n: { language: 'fr' } }),
}))
vi.mock('@/features/tricount/cash', () => ({
  useCountCash: () => ({ mutateAsync: count, isPending: false }),
}))

describe('CashCountButton', () => {
  it('sends the amount left, comma included', async () => {
    count.mockResolvedValue(undefined)
    render(<CashCountButton />)
    fireEvent.click(screen.getByRole('button', { name: 'accounts.cashCount.action' }))
    fireEvent.change(screen.getByLabelText('accounts.cashCount.amount'), { target: { value: '12,50' } })
    fireEvent.click(screen.getByRole('button', { name: 'common.save' }))
    await waitFor(() => expect(count).toHaveBeenCalledWith(12.5))
  })
})
