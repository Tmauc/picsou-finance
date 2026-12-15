import { useTranslation } from 'react-i18next'
import { useMoney } from '@/hooks/use-money'
import { PageHeader } from '@/components/shared/PageHeader'
import { EmptyState } from '@/components/shared/EmptyState'
import { ErrorState } from '@/components/shared/ErrorState'
import { LoadingSkeleton } from '@/components/shared/LoadingSkeleton'
import { useFamilyDashboard } from '@/features/family/hooks'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Wallet, Target, Users } from '@phosphor-icons/react'
import { AccountCard } from '@/components/shared/AccountCard'
import { ClosedAccountsSection } from '@/components/shared/ClosedAccountsSection'
import type { SharedAccountInfo } from '@/features/family/api'

/** The card of the accounts page, for a part held by another member. */
function SharedAccountCard({ account }: { account: SharedAccountInfo }) {
  const { t } = useTranslation()
  const money = useMoney()
  const isLoan = account.type === 'LOAN'
  const notes = [
    account.sharePercent < 100 &&
      t('family.dashboard.ofTotal', { amount: money.amount(Math.abs(account.fullBalance)) }),
    account.currency !== money.currency && money.amount(account.balance, account.currency),
  ].filter(Boolean)
  return (
    <AccountCard
      account={{
        ...account,
        logoUrl: account.logoUrl ?? null,
        logoKey: account.logoKey ?? null,
        provider: account.provider ?? null,
        lastSyncedAt: account.lastSyncedAt ?? null,
        // The card shows what the account is worth, not its own currency, and signs a loan itself.
        currency: undefined,
        currentBalanceEur: isLoan ? -account.balanceEur : account.balanceEur,
        sharePercent: account.sharePercent < 100 ? account.sharePercent : undefined,
      }}
      holder={account.ownerName}
      balanceNote={notes.length > 0 ? notes.join(' · ') : undefined}
      to={account.readable ? `/accounts/${account.id}` : undefined}
    />
  )
}

export function FamilyDashboardPage() {
  const money = useMoney()
  const { t } = useTranslation()
  const { data, isLoading, isError, refetch } = useFamilyDashboard()

  if (isLoading) {
    return <LoadingSkeleton />
  }

  if (isError || !data) {
    return (
      <div className="space-y-6">
        <PageHeader title={t('family.dashboard.title')} />
        <ErrorState title={t('common.error')} onRetry={() => void refetch()} />
      </div>
    )
  }

  const dashboard = data
  const open = dashboard.sharedAccounts.filter((account) => account.status !== 'CLOSED')
  const closed = dashboard.sharedAccounts.filter((account) => account.status === 'CLOSED')
  const card = (account: SharedAccountInfo) => (
    <SharedAccountCard key={`${account.ownerName}-${account.id}`} account={account} />
  )

  return (
    <div className="space-y-6">
      <PageHeader
        title={t('family.dashboard.title')}
      />

      {/* Total shared net worth */}
      <Card>
        <CardHeader className="flex flex-row items-center gap-4">
          <div className="flex size-12 items-center justify-center rounded-lg bg-muted">
            <Users className="size-6 text-muted-foreground" />
          </div>
          <div>
            <CardTitle>
              {t('family.dashboard.sharedNetWorth')}
            </CardTitle>
            <p className="text-2xl font-bold">
              {money.amount(dashboard.totalSharedNetWorth)}
            </p>
          </div>
        </CardHeader>
      </Card>

      {/* Shared accounts */}
      <div>
        <h2 className="mb-3 text-lg font-semibold">
          {t('family.dashboard.sharedAccounts')}
        </h2>
        {dashboard.sharedAccounts.length === 0 ? (
          <Card>
            <CardContent>
              <EmptyState
                className="py-8"
                icon={<Wallet className="size-10" />}
                title={t('family.dashboard.noSharedAccounts')}
              />
            </CardContent>
          </Card>
        ) : (
          <div className="space-y-4">
            <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-3">
              {open.map(card)}
            </div>
            <ClosedAccountsSection count={closed.length}>{closed.map(card)}</ClosedAccountsSection>
          </div>
        )}
      </div>

      {/* Shared goals */}
      <div>
        <h2 className="mb-3 text-lg font-semibold">
          {t('family.dashboard.sharedGoals')}
        </h2>
        {dashboard.sharedGoals.length === 0 ? (
          <Card>
            <CardContent>
              <EmptyState
                className="py-8"
                icon={<Target className="size-10" />}
                title={t('family.dashboard.noSharedGoals')}
              />
            </CardContent>
          </Card>
        ) : (
          <div className="grid gap-3 sm:grid-cols-2">
            {dashboard.sharedGoals.map((goal) => {
              const progress = goal.targetAmount > 0
                ? Math.min((goal.currentTotal / goal.targetAmount) * 100, 100)
                : 0
              return (
                <Card key={`${goal.ownerName}-${goal.id}`}>
                  <CardHeader className="pb-2">
                    <div className="flex items-center justify-between">
                      <CardTitle>{goal.name}</CardTitle>
                      <span className="text-xs text-muted-foreground">{goal.ownerName}</span>
                    </div>
                  </CardHeader>
                  <CardContent className="space-y-3">
                    {/* Progress bar */}
                    <div>
                      <div className="flex justify-between text-xs mb-1">
                        <span className="tabular-nums">{money.amount(goal.currentTotal)}</span>
                        <span className="text-foreground tabular-nums">{money.amount(goal.targetAmount)}</span>
                      </div>
                      <div className="h-2 w-full rounded-full bg-muted overflow-hidden">
                        <div
                          className="h-full rounded-full bg-primary transition-[width]"
                          style={{ width: `${progress}%` }}
                        />
                      </div>
                    </div>

                    {/* Per-member contributions */}
                    {goal.contributions.length > 0 && (
                      <div className="space-y-1">
                        <p className="text-xs font-medium text-muted-foreground">
                          {t('family.dashboard.contributions')}
                        </p>
                        {goal.contributions.map((c) => (
                          <div key={c.memberName} className="flex justify-between text-xs">
                            <span>{c.memberName}</span>
                            <span className="font-medium">{money.amount(c.amount)}</span>
                          </div>
                        ))}
                      </div>
                    )}
                  </CardContent>
                </Card>
              )
            })}
          </div>
        )}
      </div>
    </div>
  )
}
