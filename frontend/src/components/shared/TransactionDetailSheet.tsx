import { useEffect, useRef, useState } from 'react'
import { CategorySelect } from '@/components/budget/CategorySelect'
import { useLocation, useNavigate } from 'react-router'
import { useTranslation } from 'react-i18next'
import { ArrowDownLeft, Coins, PencilSimple, Trash } from '@phosphor-icons/react'
import type { Category, Transaction } from '@/types/api'
import { ConfirmDialog } from '@/components/shared/ConfirmDialog'
import { CurrencyDisplay } from '@/components/shared/CurrencyDisplay'
import { ExceptionalIncomeSwitch } from '@/components/shared/ExceptionalIncomeSwitch'
import { MerchantAvatar } from '@/components/shared/MerchantAvatar'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import {
  Sheet,
  SheetContent,
  SheetHeader,
  SheetTitle,
} from '@/components/ui/sheet'
import { Separator } from '@/components/ui/separator'
import { useIsMobile } from '@/hooks/use-mobile'
import { buildBackState } from '@/lib/back-navigation'
import { formatApiError } from '@/lib/errors'
import { transactionDescription } from '@/lib/transactions'
import { formatLocalDate, formatPercent, localeFromLanguage, parseAmount } from '@/lib/utils'

interface TransactionDetailSheetProps {
  transaction: Transaction | null
  open: boolean
  onClose: () => void
  logoUrlFor?: (brandId: number | null | undefined) => string | null
  categories?: Category[]
  onCategorize?: (txId: number, categoryId: number) => void
  onUpdatePersonalShare?: (txId: number, personalSharePercent: number | null) => void | Promise<unknown>
  /** Offered on an income that counts in the budget. */
  onSetExceptional?: (txId: number, isExceptional: boolean) => void | Promise<unknown>
  onCreatePeerLoan?: (tx: Transaction) => void
  /** Whether this row can start a loan; defaults to "any outgoing movement". */
  canCreatePeerLoan?: (tx: Transaction) => boolean
  onAssignRepayment?: (tx: Transaction) => void
  /** Whether this row can repay a loan; defaults to "any incoming movement". */
  canAssignRepayment?: (tx: Transaction) => boolean
  onEdit?: (tx: Transaction) => void
  onDelete?: (txId: number) => void | Promise<unknown>
  /** The provider of the transaction's account, when the caller knows it. */
  accountProvider?: string | null
}

/**
 * One transaction in detail: a bottom sheet on mobile, a right side drawer elsewhere. Categorize
 * applies to synced rows only, edit and delete to manual rows only, and each shows only when the
 * caller passes its handler. The heading is the merchant label, else the displayed description.
 */
export function TransactionDetailSheet({
  transaction: tx,
  open,
  onClose,
  logoUrlFor,
  categories,
  onCategorize,
  onUpdatePersonalShare,
  onSetExceptional,
  onCreatePeerLoan,
  canCreatePeerLoan,
  onAssignRepayment,
  canAssignRepayment,
  onEdit,
  onDelete,
  accountProvider,
}: TransactionDetailSheetProps) {
  const { t, i18n } = useTranslation()
  const navigate = useNavigate()
  const location = useLocation()
  const isMobile = useIsMobile()
  const locale = localeFromLanguage(i18n.resolvedLanguage ?? i18n.language)
  const [pendingCategoryId, setPendingCategoryId] = useState<number | ''>('')
  const [sharePercentInput, setSharePercentInput] = useState('')
  const [myShareInput, setMyShareInput] = useState('')
  const [reimbursedInput, setReimbursedInput] = useState('')
  const [savingShare, setSavingShare] = useState(false)
  const [shareError, setShareError] = useState<string | null>(null)
  const [showDeleteConfirm, setShowDeleteConfirm] = useState(false)
  const [deleting, setDeleting] = useState(false)
  const [deleteError, setDeleteError] = useState<string | null>(null)

  const activeTxIdRef = useRef<number | null>(null)
  useEffect(() => {
    activeTxIdRef.current = open && tx ? tx.id : null
    return () => {
      activeTxIdRef.current = null
    }
  }, [open, tx])

  // Re-derive the pending category and personal share state whenever `tx`, `categories`,
  // or `open` change, without discarding an in-progress edit on every re-render.
  const [derivedFrom, setDerivedFrom] = useState<{
    txId: number | null
    categoryId: number | null | undefined
    category: string | null | undefined
    personalSharePercent: number | null | undefined
    categories: typeof categories
    open: boolean
  }>({
    txId: null,
    categoryId: undefined,
    category: undefined,
    personalSharePercent: undefined,
    categories: undefined,
    open: false,
  })
  const txId = tx?.id ?? null
  if (
    txId !== derivedFrom.txId ||
    tx?.categoryId !== derivedFrom.categoryId ||
    tx?.category !== derivedFrom.category ||
    tx?.personalSharePercent !== derivedFrom.personalSharePercent ||
    categories !== derivedFrom.categories ||
    open !== derivedFrom.open
  ) {
    setDerivedFrom({
      txId,
      categoryId: tx?.categoryId,
      category: tx?.category,
      personalSharePercent: tx?.personalSharePercent,
      categories,
      open,
    })
    const match = tx && categories
      ? categories.find(c => (tx.categoryId != null && c.id === tx.categoryId) || c.name === tx.category)
      : undefined
    setPendingCategoryId(match ? match.id : '')
    if (tx && tx.personalSharePercent != null) {
      const absAmt = Math.abs(tx.amount)
      const myShare = Math.round(absAmt * tx.personalSharePercent) / 100
      const reimbursed = Math.max(0, Math.round((absAmt - myShare) * 100) / 100)
      setSharePercentInput(String(tx.personalSharePercent))
      setMyShareInput(absAmt > 0 ? myShare.toFixed(2) : '')
      setReimbursedInput(absAmt > 0 ? reimbursed.toFixed(2) : '')
    } else {
      setSharePercentInput('')
      setMyShareInput('')
      setReimbursedInput('')
    }
    setShareError(null)
    if (!open || txId !== derivedFrom.txId) {
      setShowDeleteConfirm(false)
      setDeleting(false)
      setDeleteError(null)
      setSavingShare(false)
    }
  }

  if (!tx) return null

  const label = tx.merchantLabel || transactionDescription(tx, t, accountProvider)
  // The category is editable on any transaction, manual or synced: the endpoint stamps
  // `category_manual`, so a re-sync or the categorizer never overwrites the choice.
  const canCategorize = !!onCategorize && !!categories
  const canEditPersonalShare = !!onUpdatePersonalShare && !tx.budgetNeutral
  const canStartLoan = !!onCreatePeerLoan && (canCreatePeerLoan ? canCreatePeerLoan(tx) : tx.amount < 0)
  const canAssign = !!onAssignRepayment && (canAssignRepayment ? canAssignRepayment(tx) : tx.amount > 0)
  const absAmount = Math.abs(tx.amount)

  function applyPercentShortcut(pct: number) {
    setSharePercentInput(String(pct))
    if (absAmount > 0) {
      const myShare = Math.round(absAmount * pct) / 100
      const reimbursed = Math.max(0, Math.round((absAmount - myShare) * 100) / 100)
      setMyShareInput(myShare.toFixed(2))
      setReimbursedInput(reimbursed.toFixed(2))
    }
    setShareError(null)
  }

  function handlePercentChange(raw: string) {
    setSharePercentInput(raw)
    setShareError(null)
    const parsed = parseAmount(raw)
    if (raw.trim() === '' || parsed == null || Number.isNaN(parsed)) {
      setMyShareInput('')
      setReimbursedInput('')
      return
    }
    if (absAmount > 0 && parsed >= 0 && parsed <= 100) {
      const myShare = Math.round(absAmount * parsed) / 100
      const reimbursed = Math.max(0, Math.round((absAmount - myShare) * 100) / 100)
      setMyShareInput(myShare.toFixed(2))
      setReimbursedInput(reimbursed.toFixed(2))
    }
  }

  function handleMyShareChange(raw: string) {
    setMyShareInput(raw)
    setShareError(null)
    const parsed = parseAmount(raw)
    if (raw.trim() === '' || parsed == null || Number.isNaN(parsed) || absAmount <= 0) {
      setSharePercentInput('')
      setReimbursedInput('')
      return
    }
    const clamped = Math.min(Math.max(parsed, 0), absAmount)
    const pct = Math.round((clamped / absAmount) * 100 * 10000) / 10000
    const reimbursed = Math.max(0, Math.round((absAmount - clamped) * 100) / 100)
    setSharePercentInput(String(pct))
    setReimbursedInput(reimbursed.toFixed(2))
  }

  function handleReimbursedChange(raw: string) {
    setReimbursedInput(raw)
    setShareError(null)
    const parsed = parseAmount(raw)
    if (raw.trim() === '' || parsed == null || Number.isNaN(parsed) || absAmount <= 0) {
      setSharePercentInput('')
      setMyShareInput('')
      return
    }
    const clampedReimb = Math.min(Math.max(parsed, 0), absAmount)
    const myShare = Math.max(0, Math.round((absAmount - clampedReimb) * 100) / 100)
    const pct = Math.round((myShare / absAmount) * 100 * 10000) / 10000
    setMyShareInput(myShare.toFixed(2))
    setSharePercentInput(String(pct))
  }

  async function savePersonalShare(value: number | null) {
    if (!tx || !onUpdatePersonalShare) return
    const targetTxId = tx.id
    setSavingShare(true)
    setShareError(null)
    try {
      await onUpdatePersonalShare(targetTxId, value)
      if (activeTxIdRef.current !== targetTxId) return
      onClose()
    } catch (err) {
      if (activeTxIdRef.current !== targetTxId) return
      setShareError(formatApiError(err, t))
    } finally {
      if (activeTxIdRef.current === targetTxId) {
        setSavingShare(false)
      }
    }
  }

  function handleSaveShareClick() {
    const parsed = parseAmount(sharePercentInput)
    if (parsed == null || Number.isNaN(parsed) || parsed < 0 || parsed > 100) {
      setShareError(t('transactions.personalShare.invalidPercent'))
      return
    }
    const rounded = Math.round(parsed * 10000) / 10000
    void savePersonalShare(rounded)
  }

  const parsedPreviewPct = parseAmount(sharePercentInput)
  const previewShareAmount =
    parsedPreviewPct != null && !Number.isNaN(parsedPreviewPct) && parsedPreviewPct >= 0 && parsedPreviewPct <= 100
      ? Math.round(tx.amount * parsedPreviewPct) / 100
      : null

  function confirmCategory() {
    if (!tx || pendingCategoryId === '') return
    onCategorize!(tx.id, Number(pendingCategoryId))
    onClose()
  }

  const content = (
    <div className="space-y-4">
      {/* Header */}
      <div className="flex items-center gap-3">
        <MerchantAvatar
          label={label}
          logoUrl={logoUrlFor?.(tx.merchantBrandId)}
          size="md"
          shape="rounded"
        />
        <div className="min-w-0 flex-1">
          <p className="font-semibold break-words">{label}</p>
          {tx.merchantLabel && tx.description !== tx.merchantLabel && (
            <p className="text-xs text-muted-foreground break-words">{tx.description}</p>
          )}
        </div>
      </div>

      <Separator />

      {/* Amount + date */}
      <div className="flex items-center justify-between">
        <CurrencyDisplay
          value={tx.amount}
          currency={tx.nativeCurrency}
          showSign
          colorBySign="inflow"
          className="text-xl font-bold"
        />
        <span className="text-sm text-muted-foreground">
          {formatLocalDate(tx.date, locale, { weekday: 'long' })}
        </span>
      </div>

      {/* Account */}
      {tx.accountName && (
        <div className="flex items-center justify-between text-sm">
          <span className="text-muted-foreground">{t('transactions.account')}</span>
          <span className="font-medium">{tx.accountName}</span>
        </div>
      )}

      {/* Category */}
      {canCategorize ? (
        <div className="space-y-2">
          <p className="text-sm text-muted-foreground">{t('accounts.changeCategory')}</p>
          <CategorySelect
            aria-label={t('accounts.changeCategory')}
            emptyLabel={t('budget.categorize.selectCategory')}
            value={pendingCategoryId}
            onChange={setPendingCategoryId}
            categories={(categories ?? []).filter(c => !c.archived)}
          />
          <div className="flex justify-end gap-2">
            <Button variant="outline" size="sm" onClick={onClose}>
              {t('common.cancel')}
            </Button>
            <Button size="sm" disabled={pendingCategoryId === ''} onClick={confirmCategory}>
              {t('common.confirm')}
            </Button>
          </div>
        </div>
      ) : tx.category ? (
        <div className="flex items-center justify-between text-sm">
          <span className="text-muted-foreground">{t('common.category')}</span>
          <span className="font-medium">{tx.category}</span>
        </div>
      ) : null}

      {onSetExceptional && tx.amount > 0 && !tx.budgetNeutral && (
        <>
          <Separator />
          <ExceptionalIncomeSwitch
            key={tx.id}
            exceptional={tx.isExceptional ?? false}
            onChange={(isExceptional) => onSetExceptional(tx.id, isExceptional)}
          />
        </>
      )}

      {/* Per-transaction personal share */}
      {canEditPersonalShare && (
        <>
          <Separator />
          <div className="space-y-3">
            <div className="flex items-center justify-between gap-2">
              <p className="text-sm font-medium">{t('transactions.personalShare.title')}</p>
              {tx.personalSharePercent != null && (
                <span className="text-xs text-muted-foreground tabular-nums">
                  {formatPercent(Math.round(tx.personalSharePercent * 10) / 10, {
                    fractionDigits: Number.isInteger(Math.round(tx.personalSharePercent * 10) / 10) ? 0 : 1,
                  })}
                </span>
              )}
            </div>

            <div className="flex flex-wrap gap-2">
              {[100, 50, 0].map((pct) => (
                <Button
                  key={pct}
                  type="button"
                  variant={parsedPreviewPct === pct ? 'default' : 'outline'}
                  size="sm"
                  disabled={savingShare}
                  onClick={() => applyPercentShortcut(pct)}
                >
                  {formatPercent(pct, { fractionDigits: 0 })}
                </Button>
              ))}
            </div>

            <div className="grid grid-cols-1 gap-2 sm:grid-cols-3">
              <div className="space-y-1">
                <Label htmlFor="tx-personal-share-pct">
                  {t('transactions.personalShare.percentLabel')}
                </Label>
                <Input
                  id="tx-personal-share-pct"
                  inputMode="decimal"
                  value={sharePercentInput}
                  onChange={(e) => handlePercentChange(e.target.value)}
                  disabled={savingShare}
                />
              </div>
              {absAmount > 0 && (
                <>
                  <div className="space-y-1">
                    <Label htmlFor="tx-personal-share-amount">
                      {t('transactions.personalShare.myShareLabel')}
                    </Label>
                    <Input
                      id="tx-personal-share-amount"
                      inputMode="decimal"
                      value={myShareInput}
                      onChange={(e) => handleMyShareChange(e.target.value)}
                      disabled={savingShare}
                    />
                  </div>
                  <div className="space-y-1">
                    <Label htmlFor="tx-personal-share-reimbursed">
                      {t('transactions.personalShare.reimbursedLabel')}
                    </Label>
                    <Input
                      id="tx-personal-share-reimbursed"
                      inputMode="decimal"
                      value={reimbursedInput}
                      onChange={(e) => handleReimbursedChange(e.target.value)}
                      disabled={savingShare}
                    />
                  </div>
                </>
              )}
            </div>

            {previewShareAmount != null && (
              <p className="text-xs text-muted-foreground">
                {t('common.labelColon', { label: t('transactions.personalShare.preview') })}{' '}
                <CurrencyDisplay
                  value={previewShareAmount}
                  currency={tx.nativeCurrency}
                  showSign
                  className="font-medium text-foreground tabular-nums"
                />
              </p>
            )}

            {shareError && (
              <p role="alert" className="text-sm text-destructive">
                {shareError}
              </p>
            )}

            <div className="flex flex-wrap justify-end gap-2">
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={savingShare || (tx.personalSharePercent == null && sharePercentInput === '')}
                onClick={() => void savePersonalShare(null)}
              >
                {t('transactions.personalShare.resetDefault')}
              </Button>
              <Button
                type="button"
                size="sm"
                disabled={savingShare || sharePercentInput.trim() === ''}
                onClick={handleSaveShareClick}
              >
                {savingShare ? t('common.loading') : t('common.save')}
              </Button>
            </div>
          </div>
        </>
      )}

      {/* A loan can start from the outflow itself: the transaction becomes the cash leg
          instead of being copied, so net worth stays neutral. */}
      {!tx.peerLoanLink && canStartLoan && (
        <>
          <Separator />
          <Button
            variant="outline"
            size="sm"
            className="w-full"
            onClick={() => { onCreatePeerLoan(tx); onClose() }}
          >
            <Coins className="size-3.5" aria-hidden="true" />
            {t('peerLoan.fromTransaction.action')}
          </Button>
        </>
      )}

      {!tx.peerLoanLink && canAssign && (
        <>
          <Separator />
          <Button
            variant="outline"
            size="sm"
            className="w-full"
            onClick={() => { onAssignRepayment!(tx); onClose() }}
          >
            <ArrowDownLeft className="size-3.5" aria-hidden="true" />
            {t('peerLoan.fromTransaction.assignAction')}
          </Button>
        </>
      )}

      {/* A linked transaction already belongs to a loan: the link actions could only
          fail, so the sheet points at the loan instead. */}
      {tx.peerLoanLink && (
        <>
          <Separator />
          <Button
            variant="outline"
            size="sm"
            className="w-full"
            onClick={() => {
              onClose()
              navigate(`/accounts/${tx.peerLoanLink!.accountId}`, { state: buildBackState(location) })
            }}
          >
            <Coins className="size-3.5" aria-hidden="true" />
            {t('peerLoan.linkedTransaction', { name: tx.peerLoanLink.accountName })}
          </Button>
        </>
      )}

      {/* Actions for manual transactions */}
      {tx.isManual && (onEdit || onDelete) && (
        <>
          <Separator />
          <div className="flex gap-2">
            {onEdit && (
              <Button variant="outline" size="sm" className="flex-1" onClick={() => { onEdit(tx); onClose() }}>
                <PencilSimple className="size-3.5" aria-hidden="true" />
                {t('common.edit')}
              </Button>
            )}
            {onDelete && (
              <Button
                variant="outline"
                size="sm"
                className="flex-1 text-destructive hover:text-destructive"
                onClick={() => {
                  setDeleteError(null)
                  setShowDeleteConfirm(true)
                }}
              >
                <Trash className="size-3.5" aria-hidden="true" />
                {t('common.delete')}
              </Button>
            )}
          </div>
        </>
      )}
    </div>
  )

  return (
    <>
      <Sheet
        open={open && !showDeleteConfirm}
        onOpenChange={(o) => { if (!o && !showDeleteConfirm) onClose() }}
      >
        <SheetContent
          side={isMobile ? 'bottom' : 'right'}
          size="sm"
          aria-describedby={undefined}
          className={isMobile ? 'px-4 pb-6 pt-4' : 'p-0'}
        >
          {isMobile ? (
            <>
              <SheetHeader className="mb-4 p-0 pr-8">
                <SheetTitle>{t('transactions.detail')}</SheetTitle>
              </SheetHeader>
              {content}
            </>
          ) : (
            <div className="space-y-4 p-6">
              <SheetHeader className="p-0 pr-8">
                <SheetTitle>{t('transactions.detail')}</SheetTitle>
              </SheetHeader>
              {content}
            </div>
          )}
        </SheetContent>
      </Sheet>

      {onDelete && (
        <ConfirmDialog
          open={open && showDeleteConfirm}
          onOpenChange={(o) => {
            if (!deleting) {
              setShowDeleteConfirm(o)
              if (!o) setDeleteError(null)
            }
          }}
          title={t('transactions.deleteTitle')}
          description={t('transactions.deleteConfirm')}
          error={deleteError ?? undefined}
          loading={deleting}
          variant="destructive"
          onConfirm={async () => {
            const targetId = tx.id
            setDeleteError(null)
            setDeleting(true)
            try {
              await onDelete(targetId)
              if (activeTxIdRef.current === targetId) {
                setShowDeleteConfirm(false)
                onClose()
              }
            } catch (err) {
              if (activeTxIdRef.current === targetId) {
                setDeleteError(formatApiError(err, t))
              }
            } finally {
              if (activeTxIdRef.current === targetId) {
                setDeleting(false)
              }
            }
          }}
        />
      )}
    </>
  )
}
