import { AnomaliesCard } from './AnomaliesCard'
import { CategorizeTab } from './CategorizeTab'

/**
 * `/budget/review` — the "needs a glance" inbox: the anomalies, then what to categorize. In the zero-config ideal this is
 * empty; M1 surfaces its count as a nudge on the overview rather than a standing tab.
 */
export function ReviewPage() {
  return (
    <div className="space-y-4">
      <AnomaliesCard />
      <CategorizeTab />
    </div>
  )
}
