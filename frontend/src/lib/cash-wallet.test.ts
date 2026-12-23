import { describe, expect, it } from 'vitest'
import { isCashWallet, isWithdrawalLabel } from './cash-wallet'

describe('cash wallet', () => {
  it('reads cash withdrawals and leaves transfers and fees out', () => {
    expect(isWithdrawalLabel('RETRAIT DAB 0504 VILLE BANQUE CARTE 0112')).toBe(true)
    expect(isWithdrawalLabel('Retrait carte : NOM')).toBe(true)
    for (const label of ['PayPal — Retrait solde (NOM)', 'VIR RETRAIT LIVRET', 'FRAIS RETRAIT DAB']) {
      expect(isWithdrawalLabel(label)).toBe(false)
    }
  })

  it('knows the wallet by its marker', () => {
    expect(isCashWallet({ externalAccountId: 'picsou:cash:2024-10-06:2026-12-23' })).toBe(true)
    expect(isCashWallet({ externalAccountId: null })).toBe(false)
  })
})
