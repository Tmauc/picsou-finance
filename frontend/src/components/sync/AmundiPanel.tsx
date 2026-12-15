import { PiggyBank } from '@phosphor-icons/react'
import { useTranslation } from "react-i18next"
import { SidecarSessionPanel } from "@/components/sync/SidecarSessionPanel"

interface AmundiPanelProps {
  onConnected?: () => void
}

export function AmundiPanel({ onConnected }: AmundiPanelProps = {}) {
  const { t } = useTranslation()
  return (
    <SidecarSessionPanel
      provider="amundi"
      translationPrefix="sync.amundi"
      fieldIdPrefix="amundi"
      loginIcon={PiggyBank}
      extraField={{
        id: "portal",
        label: t("sync.amundi.portal"),
        defaultValue: "ee",
        options: [
          { value: "ee", label: "Amundi Épargne Entreprise (amundi-ee.com)" },
          { value: "tc", label: "Amundi Tenue de Comptes (amundi-tc.com)" },
        ],
      }}
      appPush
      onConnected={onConnected}
    />
  )
}
