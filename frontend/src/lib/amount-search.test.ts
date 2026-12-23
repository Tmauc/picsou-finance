import { describe, expect, it } from 'vitest'
import { matchesAmount } from './amount-search'

describe('matchesAmount', () => {
  it('reads an amount however it is written, sign ignored', () => {
    for (const query of ['28,97', '28.97', '-28,97 €', '€28.97', '28', '28,9', '28,']) {
      expect(matchesAmount(query, -28.97), query).toBe(true)
    }
    expect(matchesAmount('1 234,56', 1234.56)).toBe(true)
    expect(matchesAmount('1\u202f234,56 €', -1234.56)).toBe(true)
    expect(matchesAmount('28', 28)).toBe(true)
    // Half a cent rounds up, as on screen and on the server.
    expect(matchesAmount('1,01', 1.005)).toBe(true)
  })

  it('leaves the rest to the text search', () => {
    expect(matchesAmount('28', 128)).toBe(false)
    for (const query of ['28,98', 'amazon', 'cb 28', '28,970', '', '€', ',97']) {
      expect(matchesAmount(query, 28.97), query).toBe(false)
    }
  })
})
