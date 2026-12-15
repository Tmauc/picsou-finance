import { useTranslation } from 'react-i18next'
import { Badge } from '@/components/ui/badge'
import type { AccountStatus } from '@/types/api'

/** Says when an account is not simply active; renders nothing when it is. */
export function AccountStatusBadge({ status }: { status?: AccountStatus }) {
  const { t } = useTranslation()
  if (!status || status === 'ACTIVE') return null
  return (
    <Badge variant="outline">
      {status === 'INACTIVE' && (
        <span aria-hidden="true" className="size-1.5 rounded-full bg-(--slice-4)" />
      )}
      {t(`accounts.status.${status}`)}
    </Badge>
  )
}
