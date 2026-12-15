import { describe, expect, it } from 'vitest'
import { FORK_THEMES } from './fork-features'

const LOCALES = ['fr', 'en', 'de', 'es'] as const

describe('fork features', () => {
  it.each(FORK_THEMES.map((theme) => [theme.id, theme] as const))(
    'describes %s in the four languages, feature for feature',
    (_, theme) => {
      for (const locale of LOCALES) {
        expect(theme.title[locale]).toBeTruthy()
        expect(theme.items[locale]).toHaveLength(theme.items.fr.length)
        expect(theme.items[locale].every((item) => item.trim().length > 0)).toBe(true)
      }
    },
  )

  it('keeps the French copy free of the characters the interface bans', () => {
    const french = FORK_THEMES.flatMap((theme) => [theme.title.fr, ...theme.items.fr]).join('\n')
    expect(french).not.toMatch(/[—→']/)
  })
})
