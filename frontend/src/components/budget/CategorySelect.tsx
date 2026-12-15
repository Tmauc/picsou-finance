import { useEffect, useId, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Popover } from 'radix-ui'
import { CaretDown, Check, MagnifyingGlass } from '@phosphor-icons/react'
import { Input } from '@/components/ui/input'
import { cn } from '@/lib/utils'
import type { Category, CategoryKind } from '@/types/api'
import { groupCategories } from './category-options'

const KIND_LABEL_KEYS: Record<CategoryKind, string> = {
  INCOME: 'budget.categorize.incomeGroup',
  EXPENSE: 'budget.categorize.expenseGroup',
  TRANSFER: 'budget.categorize.transferGroup',
}

interface CategorySelectProps {
  id?: string
  value: number | ''
  onChange: (categoryId: number | '') => void
  /** The categories on offer: the caller filters out the archived or unavailable ones. */
  categories: Category[]
  /** Label of the empty choice, also shown while nothing is selected. */
  emptyLabel: string
  disabled?: boolean
  className?: string
  'aria-label'?: string
}

/**
 * Category picker with a search field: typing several letters filters on the category and its
 * parent, ignoring case and accents. Arrows move, Enter picks, Escape closes.
 */
export function CategorySelect({
  id,
  value,
  onChange,
  categories,
  emptyLabel,
  disabled,
  className,
  'aria-label': ariaLabel,
}: CategorySelectProps) {
  const [open, setOpen] = useState(false)
  const selected = value === '' ? undefined : categories.find((c) => c.id === value)

  return (
    // `modal` lets the list scroll by wheel and touch when the picker sits in a Dialog or a Sheet.
    <Popover.Root modal open={open} onOpenChange={setOpen}>
      <Popover.Trigger
        id={id}
        type="button"
        role="combobox"
        aria-haspopup="listbox"
        aria-label={ariaLabel}
        data-value={value}
        disabled={disabled}
        className={cn(
          'flex h-10 w-full min-w-0 items-center justify-between gap-2 rounded-lg border border-input bg-input/20 px-3.5 text-sm text-foreground transition-[border-color,background-color] hover:bg-muted/40 disabled:cursor-not-allowed disabled:opacity-50 dark:bg-input/30',
          className,
        )}
      >
        <span className="flex min-w-0 items-center gap-2">
          {selected && <CategoryDot color={selected.color} />}
          <span className={cn('truncate', !selected && 'text-muted-foreground')}>
            {selected?.name ?? emptyLabel}
          </span>
        </span>
        <CaretDown className="size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Content
          align="start"
          sideOffset={4}
          collisionPadding={16}
          className="z-[60] flex max-h-[min(22rem,var(--radix-popover-content-available-height))] w-(--radix-popover-trigger-width) max-w-[calc(100vw-2rem)] min-w-64 flex-col overflow-hidden rounded-xl border border-border/60 bg-popover text-popover-foreground shadow-lg duration-100 data-open:animate-in data-open:fade-in-0 data-closed:animate-out data-closed:fade-out-0"
        >
          <CategoryList
            value={value}
            categories={categories}
            emptyLabel={emptyLabel}
            onPick={(next) => {
              onChange(next)
              setOpen(false)
            }}
          />
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  )
}

function CategoryDot({ color }: { color: string | null }) {
  if (!color) return null
  return (
    <span
      className="size-2 shrink-0 rounded-full"
      style={{ backgroundColor: color }}
      aria-hidden="true"
    />
  )
}

/** Mounted only while the picker is open, so a closed picker costs one button. */
function CategoryList({ value, categories, emptyLabel, onPick }: {
  value: number | ''
  categories: Category[]
  emptyLabel: string
  onPick: (categoryId: number | '') => void
}) {
  const { t } = useTranslation()
  const listId = useId()
  const [query, setQuery] = useState('')
  const searching = query.trim() !== ''
  const groups = useMemo(() => groupCategories(categories, query), [categories, query])
  // The empty choice leads the full list and steps aside during a search.
  const ids: (number | '')[] = [
    ...(searching ? [] : ['' as const]),
    ...groups.flatMap((g) => g.options.map((o) => o.category.id)),
  ]
  // null, or a category the search filtered out: the first option is the active one.
  const [active, setActive] = useState<number | '' | null>(value)
  const activeId = active !== null && ids.includes(active) ? active : ids[0]
  const optionId = (categoryId: number | '') => `${listId}-${categoryId}`
  const activeOptionId = activeId === undefined ? undefined : optionId(activeId)

  useEffect(() => {
    if (activeOptionId) document.getElementById(activeOptionId)?.scrollIntoView?.({ block: 'nearest' })
  }, [activeOptionId])

  function handleKeyDown(e: React.KeyboardEvent) {
    // Enter that validates an accent or an IME composition is not a choice.
    if (e.nativeEvent.isComposing) return
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault()
      if (activeId === undefined) return
      const step = e.key === 'ArrowDown' ? 1 : -1
      setActive(ids[(ids.indexOf(activeId) + step + ids.length) % ids.length])
    } else if (e.key === 'Enter') {
      e.preventDefault()
      if (activeId !== undefined) onPick(activeId)
    }
  }

  function optionProps(categoryId: number | '') {
    const isActive = categoryId === activeId
    return {
      id: optionId(categoryId),
      role: 'option',
      'aria-selected': categoryId === value,
      'data-option-value': String(categoryId),
      onClick: () => onPick(categoryId),
      onPointerMove: () => setActive(categoryId),
      className: cn(
        'relative flex min-h-9 cursor-pointer items-center gap-2 rounded-lg py-2 pr-8 pl-2.5 text-sm select-none',
        isActive && 'bg-accent text-accent-foreground',
      ),
    }
  }

  const check = <Check className="absolute right-2.5 size-3.5" aria-hidden="true" />

  return (
    <>
      <div className="relative shrink-0 border-b border-border/60 p-1.5">
        <MagnifyingGlass
          className="pointer-events-none absolute top-1/2 left-4 size-4 -translate-y-1/2 text-muted-foreground"
          aria-hidden="true"
        />
        <Input
          role="combobox"
          aria-expanded
          aria-autocomplete="list"
          aria-controls={listId}
          aria-activedescendant={activeOptionId}
          aria-label={t('budget.categorize.searchCategory')}
          placeholder={t('budget.categorize.searchCategory')}
          autoComplete="off"
          enterKeyHint="done"
          // 16px on touch screens: below that, iOS Safari zooms the page on focus.
          className="h-9 pl-9 pointer-coarse:text-base"
          value={query}
          onChange={(e) => {
            setQuery(e.target.value)
            setActive(null)
          }}
          onKeyDown={handleKeyDown}
        />
      </div>
      <div
        id={listId}
        role="listbox"
        aria-label={emptyLabel}
        className="min-h-0 flex-1 overflow-y-auto overscroll-contain p-1.5"
      >
        {!searching && (
          <div {...optionProps('')}>
            <span className="truncate text-muted-foreground">{emptyLabel}</span>
            {value === '' && check}
          </div>
        )}
        {groups.map((group) => (
          <div key={group.kind} role="group" aria-label={t(KIND_LABEL_KEYS[group.kind])}>
            {groups.length > 1 && (
              <p className="px-2.5 py-1.5 text-xs font-medium text-muted-foreground" aria-hidden="true">
                {t(KIND_LABEL_KEYS[group.kind])}
              </p>
            )}
            {group.options.map(({ category, parentName, nested }) => (
              <div key={category.id} {...optionProps(category.id)}>
                {nested && <span className="w-2 shrink-0" aria-hidden="true" />}
                <CategoryDot color={category.color} />
                <span className="truncate">{category.name}</span>
                {parentName && !nested && (
                  <span className="truncate text-xs text-muted-foreground">{parentName}</span>
                )}
                {value === category.id && check}
              </div>
            ))}
          </div>
        ))}
      </div>
      {ids.length === 0 && (
        <p role="status" className="px-4 pb-4 text-center text-sm text-muted-foreground">
          {t('common.noResults')}
        </p>
      )}
    </>
  )
}
