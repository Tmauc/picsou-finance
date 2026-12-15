import { describe, expect, it } from 'vitest'
import { FORK_THEMES } from './fork-features'

const LOCALES = ['fr', 'en', 'de', 'es'] as const

describe('fork features', () => {
  it.each(FORK_THEMES.map((theme) => [theme.id, theme] as const))(
    'describes %s in the four languages, feature for feature',
    (_, theme) => {
      expect(theme.upstream).toHaveLength(theme.items.fr.length)
      for (const locale of LOCALES) {
        expect(theme.title[locale]).toBeTruthy()
        expect(theme.items[locale]).toHaveLength(theme.items.fr.length)
        expect(theme.items[locale].every((item) => item.trim().length > 0)).toBe(true)
      }
    },
  )

  it('tracks every upstream issue the fork answers', () => {
    const tracked = new Set(FORK_THEMES.flatMap((theme) => theme.upstream).filter((issue) => issue != null))
    expect([...tracked].sort()).toEqual([1058, 1268, 1272, 1277, 1280, 1281, 1284])
  })

  it('keeps the French copy free of the characters the interface bans', () => {
    const french = FORK_THEMES.flatMap((theme) => [theme.title.fr, ...theme.items.fr]).join('\n')
    expect(french).not.toMatch(/[—→']/)
  })
})
