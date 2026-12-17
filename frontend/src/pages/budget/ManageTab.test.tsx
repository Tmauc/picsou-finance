import '@testing-library/jest-dom/vitest'
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { render, screen, fireEvent, waitFor, within } from '@testing-library/react'
import { MemoryRouter } from 'react-router'
import { ManageTab } from './ManageTab'
import { RULES_COLLAPSED_STORAGE_KEY } from './rules-helpers'
import { chooseSelectOption } from '@/test/radix-select'
import { useAuthStore } from '@/stores/auth-store'
import { useAppStore } from '@/stores/app-store'
import type { BudgetSettings, CategorizationRule, Category } from '@/types/api'

const mocks = vi.hoisted(() => ({
  createRuleMutate: vi.fn(),
  updateRuleMutate: vi.fn(),
  deleteRuleMutateAsync: vi.fn(),
  archiveCategoryMutate: vi.fn(),
}))

const state = vi.hoisted(() => ({
  rules: [] as CategorizationRule[],
  categories: [] as Category[],
  settings: undefined as BudgetSettings | undefined,
}))

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, params?: Record<string, unknown>) => {
      if (params && 'name' in params) return `${key}:${String(params.name)}`
      if (params && 'count' in params) return `${key}:${String(params.count)}`
      return key
    },
  }),
}))

vi.mock('@/features/budget/hooks', () => ({
  useBudgetSettings: () => ({ data: state.settings, isLoading: false, isError: false, refetch: vi.fn() }),
  useUpdateBudgetSettings: () => ({ mutate: vi.fn(), isPending: false }),
  useCategories: () => ({ data: state.categories, isLoading: false, isError: false, refetch: vi.fn() }),
  useCreateCategory: () => ({ mutate: vi.fn(), isPending: false }),
  useUpdateCategory: () => ({ mutate: vi.fn(), isPending: false }),
  useArchiveCategory: () => ({ mutate: mocks.archiveCategoryMutate, isPending: false }),
  useUnarchiveCategory: () => ({ mutate: vi.fn(), isPending: false }),
  useRules: () => ({ data: state.rules, isLoading: false, isError: false, refetch: vi.fn() }),
  useCreateRule: () => ({ mutate: mocks.createRuleMutate, isPending: false }),
  useUpdateRule: () => ({ mutate: mocks.updateRuleMutate, isPending: false }),
  useDeleteRule: () => ({ mutateAsync: mocks.deleteRuleMutateAsync, isPending: false }),
}))

const GROCERIES: Category = {
  id: 2, name: 'Groceries', kind: 'EXPENSE', color: '#22c55e', icon: null,
  isDefault: true, archived: false, sortOrder: 1, parentId: null,
}

const TRANSPORT: Category = {
  id: 4, name: 'Transport', kind: 'EXPENSE', color: '#3b82f6', icon: null,
  isDefault: true, archived: false, sortOrder: 2, parentId: null,
}

const SAMPLE_RULE: CategorizationRule = {
  id: 17,
  matchType: 'COUNTERPARTY',
  pattern: 'ACME MARKET',
  categoryId: 2,
  categoryName: 'Groceries',
  priority: 3,
  source: 'USER',
  matchedCount: 12,
}

function renderTab(initialEntry = '/budget/settings') {
  return render(
    <MemoryRouter initialEntries={[initialEntry]}>
      <ManageTab />
    </MemoryRouter>,
  )
}

describe('ManageTab — categorization rules', () => {
  beforeEach(() => {
    useAuthStore.setState({
      user: { username: 'sam', role: 'MEMBER', memberId: 2, displayName: 'Sam' },
      isAuthenticated: true,
    })
    useAppStore.setState({ desktopMode: false, advancedMode: false })
    state.categories = [GROCERIES, TRANSPORT]
    state.rules = [SAMPLE_RULE]
    mocks.createRuleMutate.mockReset()
    mocks.updateRuleMutate.mockReset()
    mocks.deleteRuleMutateAsync.mockReset().mockResolvedValue(undefined)
    mocks.archiveCategoryMutate.mockReset()
    window.localStorage.clear()
    Element.prototype.scrollIntoView = vi.fn()
  })

  function openMenuFor(name: string) {
    fireEvent.pointerDown(
      screen.getByRole('button', { name: `common.actionsFor:${name}` }),
      { button: 0, ctrlKey: false },
    )
  }

  it('pre-fills the rule form from the actions menu and saves the edited values with the rule id', () => {
    mocks.updateRuleMutate.mockImplementation((_args, opts?: { onSuccess?: () => void }) => {
      opts?.onSuccess?.()
    })

    renderTab()

    openMenuFor('ACME MARKET')
    fireEvent.click(screen.getByRole('menuitem', { name: 'common.edit' }))

    expect(screen.getByRole('heading', { name: 'budget.rule.edit' })).toBeInTheDocument()
    const matchTrigger = screen.getByLabelText('budget.rule.matchType')
    const patternInput = screen.getByLabelText('budget.rule.pattern')
    const categoryTrigger = screen.getByLabelText('budget.rule.category')

    expect(matchTrigger).toHaveAttribute('data-value', 'COUNTERPARTY')
    expect(patternInput).toHaveValue('ACME MARKET')
    expect(categoryTrigger).toHaveAttribute('data-value', '2')

    chooseSelectOption(matchTrigger, 'KEYWORD')
    fireEvent.change(patternInput, { target: { value: '  ALPHA TRANSIT  ' } })
    chooseSelectOption(categoryTrigger, '4')

    fireEvent.click(screen.getByRole('button', { name: 'common.save' }))

    expect(mocks.updateRuleMutate).toHaveBeenCalledTimes(1)
    expect(mocks.updateRuleMutate).toHaveBeenCalledWith(
      {
        id: 17,
        data: {
          matchType: 'KEYWORD',
          pattern: 'ALPHA TRANSIT',
          categoryId: 4,
        },
      },
      expect.objectContaining({ onSuccess: expect.any(Function) }),
    )
    expect(mocks.createRuleMutate).not.toHaveBeenCalled()
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
  })

  it('restores the empty create form after cancelling an edit', () => {
    renderTab()

    openMenuFor('ACME MARKET')
    fireEvent.click(screen.getByRole('menuitem', { name: 'common.edit' }))
    expect(screen.getByLabelText('budget.rule.pattern')).toHaveValue('ACME MARKET')

    fireEvent.click(screen.getByRole('button', { name: 'common.cancel' }))
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()

    fireEvent.click(screen.getByRole('button', { name: 'budget.rule.add' }))

    expect(screen.getByRole('heading', { name: 'budget.rule.add' })).toBeInTheDocument()
    expect(screen.getByLabelText('budget.rule.matchType')).toHaveAttribute('data-value', 'COUNTERPARTY')
    expect(screen.getByLabelText('budget.rule.pattern')).toHaveValue('')
    expect(screen.getByLabelText('budget.rule.category')).toHaveAttribute('data-value', '')
  })

  it('pre-fills and edits multi-word rules created from the review picker', () => {
    state.rules = [
      {
        ...SAMPLE_RULE,
        id: 42,
        matchType: 'KEYWORDS_ALL',
        pattern: 'METRO PASS',
        categoryId: 4,
        categoryName: 'Transport',
        source: 'AUTO',
      },
    ]

    renderTab()

    // AUTO rules render cleanly without a noisy "Auto" badge, and truncate long patterns with a title tooltip.
    expect(screen.queryByText('budget.rule.learned')).not.toBeInTheDocument()
    const pattern = screen.getByText('METRO PASS')
    expect(pattern.className).toContain('truncate')
    expect(pattern).toHaveAttribute('title', 'METRO PASS')

    openMenuFor('METRO PASS')
    fireEvent.click(screen.getByRole('menuitem', { name: 'common.edit' }))

    expect(screen.getByLabelText('budget.rule.matchType')).toHaveAttribute('data-value', 'KEYWORDS_ALL')
    expect(screen.getByLabelText('budget.rule.pattern')).toHaveValue('METRO PASS')
    expect(screen.getByLabelText('budget.rule.category')).toHaveAttribute('data-value', '4')
  })

  it('requires confirmation before deleting a rule from the actions menu and supports archiving categories', async () => {
    renderTab()

    openMenuFor('ACME MARKET')
    fireEvent.click(screen.getByRole('menuitem', { name: 'common.delete' }))
    expect(mocks.deleteRuleMutateAsync).not.toHaveBeenCalled()
    expect(screen.getByText('budget.rule.deleteTitle')).toBeInTheDocument()

    fireEvent.click(screen.getByRole('button', { name: 'common.delete' }))
    await waitFor(() => expect(mocks.deleteRuleMutateAsync).toHaveBeenCalledWith(17))

    openMenuFor('Groceries')
    fireEvent.click(screen.getByRole('menuitem', { name: 'budget.category.archive' }))
    expect(mocks.archiveCategoryMutate).toHaveBeenCalledWith(2)
  })

  it('scrolls the rules card into view when arriving with the #rules hash', () => {
    renderTab('/budget/settings#rules')

    const rulesCard = document.getElementById('rules')
    expect(rulesCard).not.toBeNull()
    expect(Element.prototype.scrollIntoView).toHaveBeenCalledWith({ block: 'start' })
  })

  it('does not scroll when arriving without the #rules hash', () => {
    renderTab('/budget/settings')

    expect(document.getElementById('rules')).not.toBeNull()
    expect(Element.prototype.scrollIntoView).not.toHaveBeenCalled()
  })

  it('displays matchedCount badges with muted styling for unused rules and sorts by priority, most used, and least used', () => {
    state.rules = [
      { ...SAMPLE_RULE, id: 1, pattern: 'RULE_HIGH_PRIO_LOW_USE', priority: 10, matchedCount: 1 },
      { ...SAMPLE_RULE, id: 2, pattern: 'RULE_UNUSED', priority: 5, matchedCount: 0 },
      { ...SAMPLE_RULE, id: 3, pattern: 'RULE_POPULAR', priority: 1, matchedCount: 42 },
    ]

    renderTab()

    const unusedBadge = screen.getByText('budget.rule.matchedCount:0')
    expect(unusedBadge).toHaveAttribute('data-variant', 'outline')
    expect(unusedBadge.className).toContain('tabular-nums')
    expect(unusedBadge.className).toContain('text-muted-foreground')

    const popularBadge = screen.getByText('budget.rule.matchedCount:42')
    expect(popularBadge).toHaveAttribute('data-variant', 'secondary')
    expect(popularBadge.className).toContain('tabular-nums')

    const renderedOrder = () =>
      ['RULE_HIGH_PRIO_LOW_USE', 'RULE_UNUSED', 'RULE_POPULAR']
        .map((p) => ({ p, el: screen.getByText(p) }))
        .sort((a, b) =>
          a.el.compareDocumentPosition(b.el) & Node.DOCUMENT_POSITION_FOLLOWING ? -1 : 1,
        )
        .map((x) => x.p)

    // Default sort: priority descending.
    const sortSelect = screen.getByLabelText('budget.rule.sort.label')
    expect(sortSelect).toHaveAttribute('data-value', 'priority')
    expect(renderedOrder()).toEqual(['RULE_HIGH_PRIO_LOW_USE', 'RULE_UNUSED', 'RULE_POPULAR'])

    // Sort by most used descending.
    chooseSelectOption(sortSelect, 'most_used')
    expect(renderedOrder()).toEqual(['RULE_POPULAR', 'RULE_HIGH_PRIO_LOW_USE', 'RULE_UNUSED'])

    // Sort by least used ascending.
    chooseSelectOption(sortSelect, 'least_used')
    expect(renderedOrder()).toEqual(['RULE_UNUSED', 'RULE_HIGH_PRIO_LOW_USE', 'RULE_POPULAR'])
  })

  it('collapses and expands the rules section, keeps total count visible, and persists state in localStorage', () => {
    state.rules = [
      { ...SAMPLE_RULE, id: 1, pattern: 'RULE_A', matchedCount: 5 },
      { ...SAMPLE_RULE, id: 2, pattern: 'RULE_B', matchedCount: 0 },
    ]

    const { unmount } = renderTab()
    expect(screen.getByText('RULE_A')).toBeInTheDocument()

    const collapseBtn = screen.getByRole('button', { name: 'budget.rule.collapse' })
    expect(collapseBtn).toHaveAttribute('aria-expanded', 'true')

    fireEvent.click(collapseBtn)

    expect(screen.queryByText('RULE_A')).not.toBeInTheDocument()
    // Total count badge stays visible in the header while collapsed.
    expect(within(document.getElementById('rules')!).getByText('2')).toBeInTheDocument()
    expect(window.localStorage.getItem(RULES_COLLAPSED_STORAGE_KEY)).toBe('true')
    expect(screen.getByRole('button', { name: 'budget.rule.expand' })).toHaveAttribute('aria-expanded', 'false')

    unmount()

    // Remounting restores the collapsed state from localStorage.
    const second = renderTab()
    expect(screen.queryByText('RULE_A')).not.toBeInTheDocument()
    expect(within(document.getElementById('rules')!).getByText('2')).toBeInTheDocument()
    second.unmount()

    // Arriving via #rules hash expands the section so the user sees the rules.
    const third = renderTab('/budget/settings#rules')
    expect(screen.getByText('RULE_A')).toBeInTheDocument()
    third.unmount()
  })

  it('handles localStorage failures gracefully when toggling collapse', () => {
    const getSpy = vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
      throw new Error('storage blocked')
    })
    const setSpy = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('storage blocked')
    })
    try {
      renderTab()
      expect(screen.getByText('ACME MARKET')).toBeInTheDocument()
      fireEvent.click(screen.getByRole('button', { name: 'budget.rule.collapse' }))
      expect(screen.queryByText('ACME MARKET')).not.toBeInTheDocument()
    } finally {
      getSpy.mockRestore()
      setSpy.mockRestore()
    }
  })
})

describe('ManageTab AI categorization', () => {
  const settings = (aiAvailable: boolean): BudgetSettings => ({
    cycleStartDay: 1,
    paydaySnapDays: 3,
    logoFetchEnabled: false,
    aiAvailable,
    aiMode: 'SUGGEST',
    aiConfidenceThreshold: 75,
    currentCycleStart: '2026-01-01',
    currentCycleEnd: '2026-01-31',
  })

  beforeEach(() => {
    state.rules = []
    state.categories = []
    useAppStore.setState({ advancedMode: true })
  })

  // Configuring a provider used to be half the job: a second, per-member switch here had to be
  // turned on before the Automate menu offered anything.
  it('has no AI switch and shows the AI behaviour as soon as a provider is configured', () => {
    useAuthStore.setState({ user: { username: 'alice', role: 'ADMIN', memberId: 1, displayName: 'Alice' }, isAuthenticated: true })
    state.settings = settings(true)
    render(<MemoryRouter><ManageTab /></MemoryRouter>)

    expect(screen.queryByLabelText('budget.settings.aiEnableLabel')).not.toBeInTheDocument()
    expect(screen.getAllByRole('switch')).toHaveLength(1)
    expect(screen.getByText('budget.settings.aiAvailableHint')).toBeInTheDocument()
    expect(screen.getByLabelText('budget.settings.aiModeLabel')).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'budget.categorize.aiSettings' })).toBeInTheDocument()
  })

  it('offers the early salary on a payday cycle only: a calendar month has none', () => {
    state.settings = settings(true)
    const { unmount } = render(<MemoryRouter><ManageTab /></MemoryRouter>)
    expect(screen.queryByLabelText('budget.settings.paydaySnap')).not.toBeInTheDocument()
    unmount()

    state.settings = { ...settings(true), cycleStartDay: 27 }
    render(<MemoryRouter><ManageTab /></MemoryRouter>)
    expect(screen.getByLabelText('budget.settings.paydaySnap')).toHaveTextContent('budget.settings.paydaySnapDays')
  })

  // The behaviour menu sat in an inset grey panel, offset from the rest of the card, with the
  // threshold squeezed beside it.
  it('stacks the confidence threshold under the behaviour menu, with no inset panel', () => {
    useAuthStore.setState({ user: { username: 'alice', role: 'ADMIN', memberId: 1, displayName: 'Alice' }, isAuthenticated: true })
    state.settings = { ...settings(true), aiMode: 'AUTO_HIGH_CONFIDENCE' }
    render(<MemoryRouter><ManageTab /></MemoryRouter>)

    const mode = screen.getByLabelText('budget.settings.aiModeLabel')
    const threshold = screen.getByLabelText('budget.settings.aiThresholdLabel')
    const group = mode.parentElement!.parentElement!
    expect(group).toContainElement(threshold)
    expect(group.className).not.toMatch(/\bbg-|\bp-\d|grid-cols/)
    expect(mode.compareDocumentPosition(threshold) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
  })

  it('points an admin at the AI configuration when no provider is set', () => {
    useAuthStore.setState({ user: { username: 'alice', role: 'ADMIN', memberId: 1, displayName: 'Alice' }, isAuthenticated: true })
    state.settings = settings(false)
    render(<MemoryRouter><ManageTab /></MemoryRouter>)

    expect(screen.getByText('budget.settings.aiMissingAdmin')).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'budget.categorize.configureAi' })).toBeInTheDocument()
    expect(screen.queryByLabelText('budget.settings.aiModeLabel')).not.toBeInTheDocument()
  })

  it('tells a member that the administrator has to add an AI', () => {
    useAuthStore.setState({ user: { username: 'sam', role: 'MEMBER', memberId: 2, displayName: 'Sam' }, isAuthenticated: true })
    state.settings = settings(false)
    render(<MemoryRouter><ManageTab /></MemoryRouter>)

    expect(screen.getByText('budget.settings.aiMissingMember')).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'budget.categorize.configureAi' })).not.toBeInTheDocument()
  })
})
