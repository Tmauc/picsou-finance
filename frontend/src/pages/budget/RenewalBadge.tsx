import { useTranslation } from 'react-i18next'
import { Badge } from '@/components/ui/badge'

/** Under this many days a renewal is close enough to act on, so its badge stands out. */
const CLOSE_DAYS = 14

export function RenewalBadge({ days }: { days: number }) {
  const { t } = useTranslation()
  return (
    <Badge variant={days < CLOSE_DAYS ? 'default' : 'outline'} className="tabular-nums">
      {days === 0
        ? t('budget.recurring.renewal.today')
        : t('budget.recurring.renewal.inDays', { count: days })}
    </Badge>
  )
}
