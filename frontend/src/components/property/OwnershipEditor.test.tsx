import '@testing-library/jest-dom/vitest'
import { fireEvent, render, screen } from '@testing-library/react'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { useAuthStore } from '@/stores/auth-store'
import { OwnershipEditor } from './OwnershipEditor'

const mocks = vi.hoisted(() => ({ mutate: vi.fn(), roster: [] as unknown[] }))

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, options?: { name?: string }) => (options?.name ? `${key}:${options.name}` : key),
  }),
}))
vi.mock('@/features/accounts/hooks', () => ({
  useOwnership: () => ({
    data: {
      shares: [{ memberId: 1, displayName: 'Alice', avatarColor: '#6366f1', sharePercent: 100, isOwner: true }],
      totalAssigned: 100,
      unassigned: 0,
    },
    isLoading: false,
  }),
  useUpdateOwnership: () => ({ mutate: mocks.mutate, isPending: false, isError: false }),
}))
vi.mock('@/features/family/hooks', () => ({ useFamilyMembers: () => ({ data: mocks.roster }) }))

const savedShares = () => mocks.mutate.mock.lastCall?.[0].data.shares

describe('OwnershipEditor for a joint account', () => {
  beforeEach(() => {
    mocks.mutate.mockReset()
    mocks.roster = []
    useAuthStore.setState({ user: { role: 'MEMBER' } as never })
  })

  it('splits in half with a family member, or any other way, then reports the save', () => {
    useAuthStore.setState({ user: { role: 'ADMIN' } as never })
    mocks.roster = [
      { id: 1, displayName: 'Alice', avatarColor: '#6366f1' },
      { id: 2, displayName: 'Bob', avatarColor: '#22c55e' },
    ]
    const onSaved = vi.fn()
    render(<OwnershipEditor accountId={7} canEdit joint onSaved={onSaved} />)

    fireEvent.click(screen.getByRole('button', { name: 'accounts.sharing.halfWith:Bob' }))
    fireEvent.click(screen.getByRole('button', { name: 'common.save' }))
    expect(savedShares()).toEqual([{ memberId: 1, sharePercent: 50 }, { memberId: 2, sharePercent: 50 }])
    expect(mocks.mutate.mock.lastCall?.[1]).toEqual({ onSuccess: onSaved })

    fireEvent.change(screen.getByLabelText('Alice'), { target: { value: '60' } })
    fireEvent.change(screen.getByLabelText('Bob'), { target: { value: '40' } })
    fireEvent.click(screen.getByRole('button', { name: 'common.save' }))
    expect(savedShares()).toEqual([{ memberId: 1, sharePercent: 60 }, { memberId: 2, sharePercent: 40 }])

    fireEvent.click(screen.getByRole('button', { name: 'accounts.sharing.alone' }))
    fireEvent.click(screen.getByRole('button', { name: 'common.save' }))
    expect(savedShares()).toEqual([{ memberId: 1, sharePercent: 100 }])
  })

  it('lets a member without the family roster keep half, the rest being held outside', () => {
    render(<OwnershipEditor accountId={7} canEdit joint />)
    fireEvent.click(screen.getByRole('button', { name: 'accounts.sharing.half' }))
    expect(screen.getByText('property.ownership.unassigned')).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'common.save' }))
    expect(savedShares()).toEqual([{ memberId: 1, sharePercent: 50 }])
  })

  it('offers no one-click split on a property', () => {
    render(<OwnershipEditor accountId={7} canEdit />)
    expect(screen.queryByRole('button', { name: 'accounts.sharing.half' })).not.toBeInTheDocument()
  })
})
