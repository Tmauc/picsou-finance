import { useState, type ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { CaretDown, CaretRight } from '@phosphor-icons/react'
import { Button } from '@/components/ui/button'

/** The closed accounts under a list of accounts, folded until asked for. */
export function ClosedAccountsSection({ count, children }: { count: number; children: ReactNode }) {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false)
  if (count === 0) return null
  const Caret = open ? CaretDown : CaretRight
  return (
    <section className="space-y-2">
      <Button
        type="button"
        variant="ghost"
        size="sm"
        aria-expanded={open}
        onClick={() => setOpen((value) => !value)}
        className="text-muted-foreground hover:text-foreground"
      >
        <Caret className="size-4" aria-hidden="true" />
        {t('accounts.status.closedSection', { count })}
      </Button>
      {open && (
        <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-3">{children}</div>
      )}
    </section>
  )
}
