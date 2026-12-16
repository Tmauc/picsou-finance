import { useTranslation } from 'react-i18next'
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs'

/** The member's own part of a shared asset, or all of it. */
export function ShareToggle({ whole, onChange }: { whole: boolean; onChange: (whole: boolean) => void }) {
  const { t } = useTranslation()
  return (
    <Tabs value={whole ? 'whole' : 'mine'} onValueChange={(value) => onChange(value === 'whole')}>
      <TabsList aria-label={t('shareToggle.label')}>
        <TabsTrigger value="mine">{t('shareToggle.mine')}</TabsTrigger>
        <TabsTrigger value="whole">{t('shareToggle.whole')}</TabsTrigger>
      </TabsList>
    </Tabs>
  )
}
