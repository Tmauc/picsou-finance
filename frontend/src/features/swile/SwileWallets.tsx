import { useTranslation } from 'react-i18next'
import { Card, CardContent } from '@/components/ui/card'
import { Badge } from '@/components/ui/badge'
import { CurrencyDisplay } from '@/components/shared/CurrencyDisplay'
import { formatDate, toLocalIsoDate } from '@/lib/utils'
import { useSwileStatus } from './hooks'
import type { SwileWallet } from '@/types/api'

const EXPIRES_SOON_DAYS = 60
const DAY_MS = 86_400_000

/** Wallets Swile leaves unnamed: the gift kinds its app has, then the wallet kinds. */
const GIFT_KINDS = ['christmas', 'holiday', 'culture', 'wedding', 'birth', 'mother_day', 'father_day'] as const

function walletNameKey({ kind, giftType }: SwileWallet): string {
  const gift = GIFT_KINDS.find((known) => known === giftType?.toLowerCase())
  if (gift) return `sync.swile.wallets.gift.${gift}`
  return kind.includes('meal') ? 'sync.swile.wallets.mealVoucher' : 'sync.swile.wallets.other'
}

function expiresSoon(expireOn: string): boolean {
  return (Date.parse(expireOn) - Date.parse(toLocalIsoDate())) / DAY_MS < EXPIRES_SOON_DAYS
}

/** What each Swile wallet holds, one tile per wallet. Nothing before the first sync that reads them. */
export function SwileWallets({ wallets }: { wallets: SwileWallet[] | undefined }) {
  const { t } = useTranslation()
  if (!wallets?.length) return null

  return (
    <section aria-label={t('sync.swile.wallets.title')} className="@container space-y-2">
      <h3 className="text-sm font-medium text-foreground">{t('sync.swile.wallets.title')}</h3>
      <ul className="grid grid-cols-1 gap-3 @md:grid-cols-2 @3xl:grid-cols-3">
        {wallets.map((wallet, index) => (
          <li
            key={wallet.id || index}
            className="min-w-0 space-y-1.5 rounded-lg border border-border/60 bg-muted/20 p-3.5"
          >
            <p className="text-sm text-muted-foreground [overflow-wrap:anywhere]">
              {wallet.label ?? t(walletNameKey(wallet))}
            </p>
            <CurrencyDisplay
              value={wallet.balanceEur}
              currency={wallet.currency}
              className="block text-base font-semibold text-foreground tabular-nums"
            />
            {wallet.dailyAvailableEur != null && (
              <p className="text-sm text-muted-foreground tabular-nums">
                {t('common.labelColon', { label: t('sync.swile.wallets.availableToday') })}{' '}
                <CurrencyDisplay value={wallet.dailyAvailableEur} currency={wallet.currency} />
              </p>
            )}
            {wallet.expireOn && (
              <Badge variant={expiresSoon(wallet.expireOn) ? 'destructive' : 'secondary'}>
                {t('sync.swile.wallets.expiresOn', { date: formatDate(wallet.expireOn) })}
              </Badge>
            )}
          </li>
        ))}
      </ul>
    </section>
  )
}

/** The same on the page of the member's own Swile account. */
export function SwileAccountWallets({ accountId }: { accountId: number }) {
  const { data: status } = useSwileStatus()
  if (status?.accountId !== accountId || !status.wallets?.length) return null
  return (
    <Card>
      <CardContent>
        <SwileWallets wallets={status.wallets} />
      </CardContent>
    </Card>
  )
}
