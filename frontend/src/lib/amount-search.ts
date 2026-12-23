/**
 * Whether a search box names this amount: « 28,97 », « -1 234,56 € », or « 28 » for any cents of
 * 28. The sign is ignored, and cents typed so far count as a prefix.
 */
export function matchesAmount(query: string, amount: number): boolean {
  const typed = query.replace(/[\s€]/g, '').replace(/^[-+−]/, '')
  const parts = /^(\d+)(?:[.,](\d{0,2}))?$/.exec(typed)
  if (!parts) return false
  const cents = Math.round(Math.abs(amount) * 100 + 1e-6)
  return (
    Math.floor(cents / 100) === Number(parts[1]) &&
    String(cents % 100).padStart(2, '0').startsWith(parts[2] ?? '')
  )
}
