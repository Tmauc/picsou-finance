import { useId, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Label } from '@/components/ui/label'
import { Switch } from '@/components/ui/switch'
import { formatApiError } from '@/lib/errors'

interface ExceptionalIncomeSwitchProps {
  exceptional: boolean
  onChange: (exceptional: boolean) => void | Promise<unknown>
}

/** Flags an income as exceptional. Saved on the spot, put back if the save fails. */
export function ExceptionalIncomeSwitch({ exceptional, onChange }: ExceptionalIncomeSwitchProps) {
  const { t } = useTranslation()
  const id = useId()
  const [checked, setChecked] = useState(exceptional)
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState<string | null>(null)

  async function toggle(next: boolean) {
    setChecked(next)
    setSaving(true)
    setError(null)
    try {
      await onChange(next)
    } catch (err) {
      setChecked(!next)
      setError(formatApiError(err, t))
    } finally {
      setSaving(false)
    }
  }

  return (
    <div className="space-y-2">
      <div className="flex items-center justify-between gap-4">
        <div className="space-y-0.5">
          <Label htmlFor={id}>{t('transactions.exceptional.title')}</Label>
          <p id={`${id}-hint`} className="text-xs text-muted-foreground">
            {t('transactions.exceptional.hint')}
          </p>
        </div>
        <Switch
          id={id}
          className="shrink-0"
          aria-describedby={`${id}-hint`}
          checked={checked}
          disabled={saving}
          onCheckedChange={(next) => void toggle(next)}
        />
      </div>
      {error && <p role="alert" className="text-sm text-destructive">{error}</p>}
    </div>
  )
}
