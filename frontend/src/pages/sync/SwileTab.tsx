import { useState, type ChangeEvent } from "react"
import { useTranslation } from "react-i18next"
import { toast } from "sonner"
import { ArrowsClockwise, Trash, UploadSimple } from "@phosphor-icons/react"
import { AlertBanner } from "@/components/shared/AlertBanner"
import { CurrencyDisplay } from "@/components/shared/CurrencyDisplay"
import { ErrorState } from "@/components/shared/ErrorState"
import { NativeSelect } from "@/components/shared/NativeSelect"
import { NumericInput } from "@/components/shared/NumericInput"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card"
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { Skeleton } from "@/components/ui/skeleton"
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs"
import {
  useConnectSwile,
  useDisconnectSwile,
  useImportSwile,
  useStartSwileLogin,
  useSwileStatus,
  useSyncSwile,
  useVerifySwileLogin,
} from "@/features/swile/hooks"
import { SwileWallets } from "@/features/swile/SwileWallets"
import { formatApiError } from "@/lib/errors"
import { formatDate, parseAmount } from "@/lib/utils"
import type { SwileSyncResponse } from "@/types/api"

type AuthTab = "token" | "credentials"
type ImportFormat = "auto" | "json" | "csv"

export function SwileTab() {
  const { t } = useTranslation()
  const { data: status, isLoading, isError, refetch } = useSwileStatus()
  const connectMutation = useConnectSwile()
  const startLoginMutation = useStartSwileLogin()
  const verifyLoginMutation = useVerifySwileLogin()
  const syncMutation = useSyncSwile()
  const importMutation = useImportSwile()
  const disconnectMutation = useDisconnectSwile()

  const [authTab, setAuthTab] = useState<AuthTab>("token")
  const [token, setToken] = useState("")
  const [email, setEmail] = useState("")
  const [password, setPassword] = useState("")
  const [otpCode, setOtpCode] = useState("")
  // Set once Swile has e-mailed a code: the form then asks for it.
  const [challengeId, setChallengeId] = useState<string | null>(null)

  const [importFormat, setImportFormat] = useState<ImportFormat>("auto")
  const [importContent, setImportContent] = useState("")
  const [balanceInput, setBalanceInput] = useState("")
  const [lastImportSummary, setLastImportSummary] = useState<{
    imported: number
    skippedDuplicates: number
  } | null>(null)

  const [disconnectOpen, setDisconnectOpen] = useState(false)
  const [deleteAccount, setDeleteAccount] = useState(false)

  const connecting =
    connectMutation.isPending ||
    startLoginMutation.isPending ||
    verifyLoginMutation.isPending
  const busy =
    connecting ||
    syncMutation.isPending ||
    importMutation.isPending ||
    disconnectMutation.isPending

  function resetLogin() {
    setChallengeId(null)
    setOtpCode("")
  }

  function handleConnected(res: SwileSyncResponse) {
    setToken("")
    setPassword("")
    resetLogin()
    toast.success(
      t("sync.swile.syncSuccess", {
        imported: res.imported,
        skipped: res.skippedDuplicates,
      })
    )
  }

  async function handleConnect() {
    try {
      if (authTab === "token") {
        handleConnected(
          await connectMutation.mutateAsync({ token: token.trim() })
        )
      } else if (challengeId) {
        handleConnected(
          await verifyLoginMutation.mutateAsync({
            challengeId,
            otpCode,
          })
        )
      } else {
        const res = await startLoginMutation.mutateAsync({
          email: email.trim(),
          password,
        })
        if (res.status === "otp_required") setChallengeId(res.challengeId)
        else handleConnected(res.sync)
      }
    } catch (err) {
      toast.error(formatApiError(err, t))
    }
  }

  /** Logs in again: Swile e-mails a new code, under a new challenge. */
  async function handleResend() {
    try {
      const res = await startLoginMutation.mutateAsync({
        email: email.trim(),
        password,
      })
      if (res.status === "otp_required") {
        setChallengeId(res.challengeId)
        setOtpCode("")
        toast.success(t("sync.swile.codeResent"))
      } else {
        handleConnected(res.sync)
      }
    } catch (err) {
      toast.error(formatApiError(err, t))
    }
  }

  async function handleSync() {
    try {
      const res = await syncMutation.mutateAsync()
      toast.success(
        t("sync.swile.syncSuccess", {
          imported: res.imported,
          skipped: res.skippedDuplicates,
        })
      )
    } catch (err) {
      toast.error(formatApiError(err, t))
    }
  }

  async function handleFileChange(e: ChangeEvent<HTMLInputElement>) {
    const file = e.target.files?.[0]
    if (!file) return
    const text = await file.text()
    setImportContent(text)
    if (file.name.toLowerCase().endsWith(".json")) {
      setImportFormat("json")
    } else if (file.name.toLowerCase().endsWith(".csv")) {
      setImportFormat("csv")
    }
  }

  async function handleImport() {
    if (!importContent.trim()) return
    const parsedBalance = balanceInput.trim()
      ? parseAmount(balanceInput)
      : undefined
    const validBalance =
      parsedBalance != null && Number.isFinite(parsedBalance)
        ? parsedBalance
        : undefined
    try {
      const res = await importMutation.mutateAsync({
        format: importFormat,
        content: importContent,
        currentBalance: validBalance,
      })
      setImportContent("")
      setBalanceInput("")
      setLastImportSummary({
        imported: res.imported,
        skippedDuplicates: res.skippedDuplicates,
      })
      toast.success(
        t("sync.swile.importSuccess", {
          imported: res.imported,
          skipped: res.skippedDuplicates,
        })
      )
    } catch (err) {
      toast.error(formatApiError(err, t))
    }
  }

  async function handleDisconnect() {
    try {
      await disconnectMutation.mutateAsync(deleteAccount)
      setDisconnectOpen(false)
      setDeleteAccount(false)
      toast.success(t("sync.swile.disconnected"))
    } catch (err) {
      toast.error(formatApiError(err, t))
    }
  }

  const canConnect =
    authTab === "token"
      ? token.trim().length > 0
      : challengeId
        ? otpCode.length === 6
        : email.trim().length > 0 && password.length > 0
  const connectLabel =
    authTab === "token"
      ? "sync.swile.connectAction"
      : challengeId
        ? "sync.swile.verifyAction"
        : "sync.swile.continueAction"

  return (
    <div className="space-y-4">
      {/* Status & linked budget-only account */}
      <Card>
        <CardHeader className="flex flex-row flex-wrap items-start justify-between gap-3">
          <div className="space-y-1">
            <CardTitle className="text-base">{t("sync.swile.title")}</CardTitle>
            <CardDescription>{t("sync.swile.subtitle")}</CardDescription>
          </div>
          {status?.connected && (
            <div className="flex flex-wrap items-center gap-2">
              {status.hasStoredToken && (
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  disabled={busy}
                  onClick={() => void handleSync()}
                >
                  <ArrowsClockwise
                    className={`size-4 ${syncMutation.isPending ? "animate-spin" : ""}`}
                    aria-hidden="true"
                  />
                  {t("sync.swile.syncNow")}
                </Button>
              )}
              <Button
                type="button"
                size="sm"
                variant="outline"
                disabled={busy}
                onClick={() => setDisconnectOpen(true)}
              >
                <Trash className="size-4" aria-hidden="true" />
                {t("sync.swile.disconnect")}
              </Button>
            </div>
          )}
        </CardHeader>
        <CardContent className="space-y-3">
          {isLoading && <Skeleton className="h-20 w-full rounded-xl" />}
          {!isLoading && isError && (
            <ErrorState
              message={t("sync.swile.loadError")}
              onRetry={() => void refetch()}
            />
          )}
          {!isLoading && !isError && status && (
            <>
              <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-border/60 bg-muted/20 p-3.5">
                <div className="space-y-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="text-sm font-medium text-foreground">
                      {status.accountName ?? t("sync.swile.defaultAccountName")}
                    </span>
                    <Badge variant="secondary">
                      {t("sync.swile.budgetOnlyBadge")}
                    </Badge>
                    {status.connected && status.authMode && (
                      <Badge variant="outline">
                        {t(`sync.swile.mode.${status.authMode.toLowerCase()}`)}
                      </Badge>
                    )}
                  </div>
                  <p className="text-xs text-muted-foreground">
                    {status.connected
                      ? t("sync.swile.statusSummary", {
                          count: status.transactionCount,
                          date: status.lastSyncedAt
                            ? formatDate(status.lastSyncedAt)
                            : t("sync.swile.neverSynced"),
                        })
                      : t("sync.swile.notConnectedHint")}
                  </p>
                </div>
                {status.currentBalance != null && (
                  <div className="text-right">
                    <span className="block text-xs text-muted-foreground">
                      {t("sync.swile.currentBalance")}
                    </span>
                    <CurrencyDisplay
                      value={status.currentBalance}
                      currency="EUR"
                      className="text-base font-semibold text-foreground tabular-nums"
                    />
                  </div>
                )}
              </div>

              <SwileWallets wallets={status.wallets} />

              {status.lastError && (
                <AlertBanner variant="bordered" role="alert">
                  {status.lastError}
                </AlertBanner>
              )}
            </>
          )}
        </CardContent>
      </Card>

      {/* Mode A: Direct Swile API connection (Session Token or Email/Password) */}
      <Card>
        <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-2">
          <div className="space-y-1">
            <CardTitle className="text-base">
              {t("sync.swile.directTitle")}
            </CardTitle>
            <CardDescription>{t("sync.swile.directDesc")}</CardDescription>
          </div>
          <Tabs value={authTab} onValueChange={(v) => setAuthTab(v as AuthTab)}>
            <TabsList>
              <TabsTrigger
                value="token"
                className="min-w-0 flex-none px-3 whitespace-nowrap"
              >
                {t("sync.swile.tabToken")}
              </TabsTrigger>
              <TabsTrigger
                value="credentials"
                className="min-w-0 flex-none px-3 whitespace-nowrap"
              >
                {t("sync.swile.tabCredentials")}
              </TabsTrigger>
            </TabsList>
          </Tabs>
        </CardHeader>
        <CardContent>
          <form
            className="space-y-4"
            onSubmit={(e) => {
              e.preventDefault()
              void handleConnect()
            }}
          >
            {authTab === "token" ? (
              <div className="space-y-2">
                <Label htmlFor="swile-token">
                  {t("sync.swile.tokenLabel")}
                </Label>
                <Input
                  id="swile-token"
                  type="password"
                  autoComplete="off"
                  value={token}
                  onChange={(e) => setToken(e.target.value)}
                  placeholder={t("sync.swile.tokenPlaceholder")}
                />
                <p className="text-xs text-muted-foreground">
                  {t("sync.swile.tokenHint")}
                </p>
              </div>
            ) : challengeId ? (
              <div className="space-y-3">
                <AlertBanner variant="neutral" role="status">
                  {t("sync.swile.codeSent", { email: email.trim() })}
                </AlertBanner>
                <div className="max-w-xs space-y-1.5">
                  <Label htmlFor="swile-otp">{t("sync.swile.otpLabel")}</Label>
                  <Input
                    id="swile-otp"
                    type="text"
                    autoFocus
                    inputMode="numeric"
                    autoComplete="one-time-code"
                    value={otpCode}
                    onChange={(e) =>
                      setOtpCode(e.target.value.replace(/\D/g, "").slice(0, 6))
                    }
                    placeholder="123456"
                  />
                </div>
              </div>
            ) : (
              <div className="space-y-3">
                <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                  <div className="space-y-1.5">
                    <Label htmlFor="swile-email">
                      {t("sync.swile.emailLabel")}
                    </Label>
                    <Input
                      id="swile-email"
                      type="email"
                      autoComplete="username"
                      value={email}
                      onChange={(e) => setEmail(e.target.value)}
                      placeholder="prenom.nom@entreprise.fr"
                    />
                  </div>
                  <div className="space-y-1.5">
                    <Label htmlFor="swile-password">
                      {t("sync.swile.passwordLabel")}
                    </Label>
                    <Input
                      id="swile-password"
                      type="password"
                      autoComplete="current-password"
                      value={password}
                      onChange={(e) => setPassword(e.target.value)}
                    />
                  </div>
                </div>
                <p className="text-xs text-muted-foreground">
                  {t("sync.swile.credentialsHint")}
                </p>
              </div>
            )}

            <div className="flex flex-wrap justify-end gap-2">
              {authTab === "credentials" && challengeId && (
                <>
                  <Button
                    type="button"
                    variant="outline"
                    disabled={busy}
                    onClick={resetLogin}
                  >
                    {t("common.back")}
                  </Button>
                  <Button
                    type="button"
                    variant="outline"
                    disabled={busy}
                    onClick={() => void handleResend()}
                  >
                    {t("sync.swile.resendCode")}
                  </Button>
                </>
              )}
              <Button type="submit" disabled={busy || !canConnect}>
                {connecting ? t("common.loading") : t(connectLabel)}
              </Button>
            </div>
          </form>
        </CardContent>
      </Card>

      {/* Mode B: JSON / CSV file or payload import */}
      <Card>
        <CardHeader>
          <CardTitle className="text-base">
            {t("sync.swile.importTitle")}
          </CardTitle>
          <CardDescription>{t("sync.swile.importDesc")}</CardDescription>
        </CardHeader>
        <CardContent className="space-y-4">
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
            <div className="space-y-1.5">
              <Label htmlFor="swile-file">{t("sync.swile.fileLabel")}</Label>
              <Input
                id="swile-file"
                type="file"
                accept=".json,.csv,application/json,text/csv"
                onChange={(e) => void handleFileChange(e)}
              />
            </div>
            <div className="space-y-1.5">
              <Label htmlFor="swile-format">
                {t("sync.swile.formatLabel")}
              </Label>
              <NativeSelect
                id="swile-format"
                value={importFormat}
                onChange={(e) =>
                  setImportFormat(e.target.value as ImportFormat)
                }
              >
                <option value="auto">{t("sync.swile.formatAuto")}</option>
                <option value="json">JSON</option>
                <option value="csv">CSV</option>
              </NativeSelect>
            </div>
            <div className="space-y-1.5">
              <Label htmlFor="swile-balance">
                {t("sync.swile.balanceOptionalLabel")}
              </Label>
              <NumericInput
                id="swile-balance"
                value={balanceInput}
                onChange={(e) => setBalanceInput(e.target.value)}
              />
            </div>
          </div>

          <div className="space-y-1.5">
            <Label htmlFor="swile-content">{t("sync.swile.pasteLabel")}</Label>
            <textarea
              id="swile-content"
              rows={5}
              value={importContent}
              onChange={(e) => setImportContent(e.target.value)}
              placeholder={t("sync.swile.pastePlaceholder")}
              className="flex w-full rounded-md border border-input bg-transparent px-3 py-2 text-sm text-foreground placeholder:text-muted-foreground"
            />
          </div>

          {lastImportSummary && (
            <AlertBanner variant="neutral">
              {t("sync.swile.importSuccess", {
                imported: lastImportSummary.imported,
                skipped: lastImportSummary.skippedDuplicates,
              })}
            </AlertBanner>
          )}

          <div className="flex justify-end">
            <Button
              type="button"
              disabled={busy || importContent.trim().length === 0}
              onClick={() => void handleImport()}
            >
              <UploadSimple className="size-4" aria-hidden="true" />
              {importMutation.isPending
                ? t("common.loading")
                : t("sync.swile.importAction")}
            </Button>
          </div>
        </CardContent>
      </Card>

      {/* Disconnect confirmation dialog */}
      <Dialog open={disconnectOpen} onOpenChange={setDisconnectOpen}>
        <DialogContent size="sm">
          <DialogHeader>
            <DialogTitle>{t("sync.swile.disconnectTitle")}</DialogTitle>
            <DialogDescription>
              {t("sync.swile.disconnectDesc")}
            </DialogDescription>
          </DialogHeader>
          <label className="flex items-center gap-2 text-sm text-foreground">
            <input
              type="checkbox"
              checked={deleteAccount}
              onChange={(e) => setDeleteAccount(e.target.checked)}
              className="size-4 rounded border-input"
            />
            <span>{t("sync.swile.deleteAccountOption")}</span>
          </label>
          <DialogFooter>
            <Button
              type="button"
              variant="outline"
              disabled={disconnectMutation.isPending}
              onClick={() => setDisconnectOpen(false)}
            >
              {t("common.cancel")}
            </Button>
            <Button
              type="button"
              variant="destructive"
              disabled={disconnectMutation.isPending}
              onClick={() => void handleDisconnect()}
            >
              {disconnectMutation.isPending
                ? t("common.loading")
                : t("sync.swile.disconnect")}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  )
}
