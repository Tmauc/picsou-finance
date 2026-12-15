import { useState } from 'react'
import { Link, useLocation } from 'react-router'
import { CategorySelect } from '@/components/budget/CategorySelect'
import { useTranslation } from 'react-i18next'
import type { TFunction } from 'i18next'
import { DotsThree, PencilSimple, Plus, Trash, Wallet } from '@phosphor-icons/react'
import { Card, CardContent } from '@/components/ui/card'
import { Button } from '@/components/ui/button'
import { Badge } from '@/components/ui/badge'
import { Label } from '@/components/ui/label'
import { Switch } from '@/components/ui/switch'
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { NumericInput } from '@/components/shared/NumericInput'
import { CurrencyDisplay } from '@/components/shared/CurrencyDisplay'
import { EmptyState } from '@/components/shared/EmptyState'
import { ErrorState } from '@/components/shared/ErrorState'
import { ConfirmDialog } from '@/components/shared/ConfirmDialog'
import { Skeleton } from '@/components/ui/skeleton'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import {
  useBudgets,
  useCategories,
  useCreateBudget,
  useDeleteBudget,
  useUpdateBudget,
} from '@/features/budget/hooks'
import { useBudgetLens } from '@/features/budget/lens'
import { buildBackState } from '@/lib/back-navigation'
import { formatApiError } from '@/lib/errors'
import { capitalizeFirst, cn, formatPercent, parseAmount } from '@/lib/utils'
import { useMoney } from '@/hooks/use-money'
import type { Budget, EnvelopeKind } from '@/types/api'
import { useBudgetPeriod } from './BudgetPeriodContext'
import { ColorDot } from './budget-utils'

const KINDS: EnvelopeKind[] = ['FIXED', 'FLEX']

/**
 * ponytail: paid from 90% of the limit, since a charge rarely lands on it to the cent. Read the
 * linked recurring payment instead if an envelope ever gets one.
 */
const PAID_FROM_PERCENT = 90

const FIXED_BADGE = { overspent: 'destructive', paid: 'secondary', pending: 'outline' } as const

function fixedStatus(budget: Budget): keyof typeof FIXED_BADGE {
  if (budget.overBudget) return 'overspent'
  return budget.percent >= PAID_FROM_PERCENT ? 'paid' : 'pending'
}

function EnvelopeForm({
  open,
  onOpenChange,
  editing,
  budgets,
}: {
  open: boolean
  onOpenChange: (open: boolean) => void
  editing: Budget | null
  budgets: Budget[] | undefined
}) {
  const { t } = useTranslation()
  const { data: categories } = useCategories()
  const { scope: activeScope } = useBudgetLens()
  const scope = editing?.scope ?? activeScope
  const createBudget = useCreateBudget()
  const updateBudget = useUpdateBudget()

  // Lazy init keeps these correct on (re)open via the key-remount below.
  const [categoryId, setCategoryId] = useState<number | ''>(editing?.categoryId ?? '')
  const [limit, setLimit] = useState<string>(editing ? String(editing.monthlyLimit) : '')
  const [kind, setKind] = useState<EnvelopeKind>(editing?.kind ?? 'FLEX')
  const [rollover, setRollover] = useState(editing?.rolloverEnabled ?? false)

  // Only expense categories can hold an envelope, and (when creating) only those
  // not already budgeted.
  const budgetedIds = new Set((budgets ?? []).map((b) => b.categoryId))
  const options = (categories ?? [])
    .filter((c) => c.kind === 'EXPENSE' && !c.archived)
    .filter((c) => (editing != null ? c.id === editing.categoryId : !budgetedIds.has(c.id)))

  const pending = createBudget.isPending || updateBudget.isPending
  const parsedLimit = parseAmount(limit)
  const limitValid = limit.trim() !== '' && Number.isFinite(parsedLimit) && parsedLimit > 0
  const mutationError = editing ? updateBudget.error : createBudget.error

  function submit() {
    if (categoryId === '' || !limitValid) return
    const payload = {
      categoryId: Number(categoryId),
      monthlyLimit: parsedLimit,
      scope,
      kind,
      rolloverEnabled: kind === 'FLEX' && rollover,
    }
    const onDone = { onSuccess: () => onOpenChange(false) }
    if (editing) updateBudget.mutate({ id: editing.id, data: payload }, onDone)
    else createBudget.mutate(payload, onDone)
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent size="sm">
        <DialogHeader>
          <DialogTitle>
            {editing ? t('budget.envelope.edit') : t('budget.envelope.add')}
          </DialogTitle>
          <DialogDescription>
            {t('common.labelColon', { label: t('budget.scope.label') })} {t(`budget.scope.${scope}`)}
          </DialogDescription>
        </DialogHeader>
        <div className="space-y-4">
          <div className="space-y-2">
            <Label htmlFor="env-cat">{t('budget.envelope.category')}</Label>
            <CategorySelect
              id="env-cat"
              emptyLabel={t('budget.envelope.selectCategory')}
              value={categoryId}
              disabled={editing != null}
              onChange={setCategoryId}
              categories={options}
            />
          </div>
          <div className="space-y-2">
            <Label htmlFor="env-limit">{t('budget.envelope.monthlyLimit')}</Label>
            <NumericInput
              id="env-limit"
              value={limit}
              onChange={(e) => setLimit(e.target.value)}
            />
          </div>
          <div className="space-y-2">
            <p id="env-kind" className="text-sm font-medium">{t('budget.envelope.kind.label')}</p>
            <Tabs value={kind} onValueChange={(value) => setKind(value as EnvelopeKind)}>
              <TabsList aria-labelledby="env-kind">
                {KINDS.map((value) => (
                  <TabsTrigger key={value} value={value}>
                    {t(`budget.envelope.kind.${value}`)}
                  </TabsTrigger>
                ))}
              </TabsList>
            </Tabs>
            <p className="text-sm text-muted-foreground">{t(`budget.envelope.kindHint.${kind}`)}</p>
          </div>
          {kind === 'FLEX' && (
            <div className="flex items-center justify-between gap-4">
              <Label htmlFor="env-rollover">{t('budget.envelope.rollover.label')}</Label>
              <Switch
                id="env-rollover"
                className="shrink-0"
                checked={rollover}
                onCheckedChange={setRollover}
              />
            </div>
          )}
          {mutationError && (
            <p role="alert" className="text-sm text-destructive">
              {formatApiError(mutationError, t, 'common.error')}
            </p>
          )}
        </div>
        <DialogFooter>
          <Button variant="outline" onClick={() => onOpenChange(false)} disabled={pending}>
            {t('common.cancel')}
          </Button>
          <Button onClick={submit} disabled={pending || categoryId === '' || !limitValid}>
            {pending ? t('common.loading') : t('common.save')}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

/** Where the cycle stands today, or null for a period that is not the cycle under way. */
function todayLabel(budget: Budget, t: TFunction): string | null {
  if (budget.cycleProgressPercent == null) return null
  return t('budget.envelope.today', {
    percent: formatPercent(budget.cycleProgressPercent, { fractionDigits: 0 }),
  })
}

/** The spending bar, with a mark where the cycle stands today. */
function PacingBar({ budget, percent }: { budget: Budget; percent: string }) {
  const { t } = useTranslation()
  const pct = Math.min(budget.percent, 100)
  const barTone = budget.overBudget
    ? 'bg-destructive'
    : budget.percent >= 80
      ? 'bg-foreground/75'
      : 'bg-primary'
  const today = todayLabel(budget, t)

  return (
    <div className="relative">
      <div
        className="h-2 w-full overflow-hidden rounded-full bg-muted"
        role="progressbar"
        aria-label={budget.categoryName}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={pct}
        aria-valuetext={today ? `${percent}, ${today}` : percent}
      >
        <div
          className={`h-full rounded-full transition-[width] ${barTone}`}
          style={{ width: `${pct}%` }}
        />
      </div>
      {today && (
        <span
          data-testid="today-marker"
          title={today}
          aria-hidden="true"
          className="absolute -top-1 z-10 h-4 w-0.5 -translate-x-1/2 rounded-full bg-foreground ring-2 ring-card"
          style={{ left: `${budget.cycleProgressPercent}%` }}
        />
      )}
    </div>
  )
}

function EnvelopeRow({
  budget,
  onEdit,
  onDelete,
}: {
  budget: Budget
  onEdit: () => void
  onDelete: () => void
}) {
  const { t } = useTranslation()
  const location = useLocation()
  const money = useMoney()
  const percent = formatPercent(budget.percent, { fractionDigits: 0 })
  const status = budget.kind === 'FIXED' ? fixedStatus(budget) : null

  return (
    <Card className="relative py-3.5 transition-colors hover:border-foreground/20 hover:bg-muted/20">
      <CardContent className="@container space-y-2.5">
        {/* The header holds only the name and the menu. The remaining amount used to sit here too
            and, being the wider of the two, squeezed the name down to its first letter on a
            two-column grid at 1024px ("L" for Loisirs); it now ends the amounts row below. */}
        <div className="flex items-center justify-between gap-2">
          <div className="flex min-w-0 items-center gap-2.5">
            <ColorDot color={budget.categoryColor} className="size-2.5 shrink-0 rounded-full" />
            <Link
              to={`/budget/spending/${budget.categoryId}`}
              state={buildBackState(location)}
              className="line-clamp-2 min-w-0 break-words text-sm font-medium text-foreground after:absolute after:inset-0 after:rounded-xl"
            >
              {budget.categoryName}
            </Link>
          </div>
          <div className="relative z-10 -mr-1.5 shrink-0">
            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-sm"
                  className="text-muted-foreground hover:text-foreground"
                  aria-label={t('common.actionsFor', { name: budget.categoryName })}
                >
                  <DotsThree className="size-4" aria-hidden="true" />
                </Button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end">
                <DropdownMenuItem onSelect={onEdit}>
                  <PencilSimple className="size-4" aria-hidden="true" />
                  {t('common.edit')}
                </DropdownMenuItem>
                <DropdownMenuSeparator />
                <DropdownMenuItem variant="destructive" onSelect={onDelete}>
                  <Trash className="size-4" aria-hidden="true" />
                  {t('common.delete')}
                </DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>
          </div>
        </div>

        {!status && <PacingBar budget={budget} percent={percent} />}

        {/* Side by side only when the card is wide enough for the longest pair ("1 100,00 € /
            1 100,00 €" and an overspend line, about 23rem). Below that every card stacks the two
            lines, so cards in one grid row share the same layout instead of wrapping one by one. */}
        <div className="flex flex-col items-start gap-1 text-sm @[23rem]:flex-row @[23rem]:items-center @[23rem]:justify-between @[23rem]:gap-3">
          <span className="text-muted-foreground tabular-nums">
            <CurrencyDisplay value={budget.spent} className="text-foreground" /> / <CurrencyDisplay value={budget.effectiveLimit} className="text-foreground" />
          </span>
          <span
            className={cn(
              'tabular-nums',
              budget.overBudget ? 'font-medium text-destructive' : 'text-muted-foreground',
            )}
          >
            {t(budget.overBudget ? 'budget.envelope.overspent' : 'budget.envelope.remaining', {
              amount: money.amount(Math.abs(budget.remaining)),
              percent,
            })}
          </span>
        </div>
        {(budget.rolloverAmount > 0 || budget.rollup || status) && (
          <div className="flex flex-wrap items-center gap-1.5">
            {budget.rolloverAmount > 0 && (
              <Badge variant="secondary" className="font-normal tabular-nums">
                {t('budget.envelope.rollover.carried', { amount: money.amount(budget.rolloverAmount) })}
              </Badge>
            )}
            {budget.rollup && (
              <Badge variant="secondary" className="text-xs font-normal">
                {t('budget.envelope.includesSubcategories')}
              </Badge>
            )}
            {status && (
              <Badge variant={FIXED_BADGE[status]}>{t(`budget.envelope.status.${status}`)}</Badge>
            )}
          </div>
        )}
      </CardContent>
    </Card>
  )
}

export function EnvelopesTab() {
  const { t } = useTranslation()
  const { period, anchor, customRange } = useBudgetPeriod()
  const { data: budgets, isLoading, isError, refetch } = useBudgets(period, anchor, customRange)
  const deleteBudget = useDeleteBudget()

  const [formOpen, setFormOpen] = useState(false)
  const [editing, setEditing] = useState<Budget | null>(null)
  const [deleting, setDeleting] = useState<Budget | null>(null)
  const [deleteError, setDeleteError] = useState<string | null>(null)
  // Remount the form on each open/target change so its local state re-initialises.
  const [formKey, setFormKey] = useState(0)

  function openAdd() {
    setEditing(null)
    setFormKey((k) => k + 1)
    setFormOpen(true)
  }
  function openEdit(b: Budget) {
    setEditing(b)
    setFormKey((k) => k + 1)
    setFormOpen(true)
  }

  async function handleConfirmDelete() {
    if (!deleting) return
    setDeleteError(null)
    try {
      await deleteBudget.mutateAsync(deleting.id)
      setDeleting(null)
    } catch (err) {
      setDeleteError(formatApiError(err, t))
    }
  }

  const groups = KINDS.map((kind) => ({
    kind,
    envelopes: (budgets ?? []).filter((b) => b.kind === kind),
  })).filter((group) => group.envelopes.length > 0)
  // Every envelope is scored over the same period.
  const today = budgets?.[0] ? todayLabel(budgets[0], t) : null

  return (
    <div className="@container space-y-4">
      <div className="flex items-center justify-between gap-3">
        <h2 className="text-base font-semibold text-foreground">{t('budget.tab.envelopes')}</h2>
        <Button size="sm" onClick={openAdd}>
          <Plus className="size-4" />
          {t('budget.envelope.add')}
        </Button>
      </div>

      {isError && <ErrorState message={t('budget.envelope.error')} onRetry={() => refetch()} />}

      {isLoading && (
        <div className="grid grid-cols-1 gap-3 @2xl:grid-cols-2">
          <Skeleton className="h-24 w-full rounded-xl" />
          <Skeleton className="h-24 w-full rounded-xl" />
        </div>
      )}

      {budgets && budgets.length === 0 && (
        <Card>
          <CardContent>
            <EmptyState
              className="py-8"
              icon={<Wallet className="size-10" />}
              title={t('budget.envelope.empty')}
              description={t('budget.envelope.emptyHint')}
            />
          </CardContent>
        </Card>
      )}

      {groups.map(({ kind, envelopes }) => (
        <section key={kind} className="space-y-2">
          <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1 text-muted-foreground">
            {groups.length > 1 && (
              <h3 className="text-sm font-medium">{t(`budget.envelope.group.${kind}`)}</h3>
            )}
            {kind === 'FLEX' && today && (
              <p className="flex items-center gap-2 text-xs">
                <span aria-hidden="true" className="h-3 w-0.5 rounded-full bg-foreground" />
                {capitalizeFirst(today)}
              </p>
            )}
          </div>
          <div className="grid grid-cols-1 gap-3 @2xl:grid-cols-2">
            {envelopes.map((b) => (
              <EnvelopeRow
                key={b.id}
                budget={b}
                onEdit={() => openEdit(b)}
                onDelete={() => {
                  setDeleteError(null)
                  setDeleting(b)
                }}
              />
            ))}
          </div>
        </section>
      ))}

      <EnvelopeForm
        key={formKey}
        open={formOpen}
        onOpenChange={setFormOpen}
        editing={editing}
        budgets={budgets}
      />

      <ConfirmDialog
        open={deleting != null}
        onOpenChange={(o) => {
          if (!o && !deleteBudget.isPending) {
            setDeleting(null)
            setDeleteError(null)
          }
        }}
        title={t('budget.envelope.deleteTitle')}
        description={t('budget.envelope.deleteDescription', { name: deleting?.categoryName ?? '' })}
        variant="destructive"
        loading={deleteBudget.isPending}
        error={deleteError ?? undefined}
        onConfirm={() => void handleConfirmDelete()}
      />
    </div>
  )
}
