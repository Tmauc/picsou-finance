import { describe, expect, it } from 'vitest'
import { isWithdrawalLabel } from './cash-wallet'
import { formatApiError } from './errors'

describe('cash wallet', () => {
  it('reads cash withdrawals and leaves transfers and fees out', () => {
    expect(isWithdrawalLabel('RETRAIT DAB 0504 VILLE BANQUE CARTE 0112')).toBe(true)
    expect(isWithdrawalLabel('Retrait carte : NOM')).toBe(true)
    for (const label of ['PayPal — Retrait solde (NOM)', 'VIR RETRAIT LIVRET', 'FRAIS RETRAIT DAB']) {
      expect(isWithdrawalLabel(label)).toBe(false)
    }
  })

  it('says a refusal of the server in the reader\'s language', () => {
    const refused = { response: { status: 400, data: { code: 'CASH_ALREADY_PAID', detail: 'English' } } }
    expect(formatApiError(refused, (key) => key)).toBe('common.errors.cash.CASH_ALREADY_PAID')
  })
})
