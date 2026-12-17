import { useEffect, useState, type RefObject } from 'react'
import { useTranslation } from 'react-i18next'
import { ArrowUp } from '@phosphor-icons/react'
import { Button } from '@/components/ui/button'

/** Vertical scroll distance (in pixels) past which the back-to-top button appears. */
const SCROLL_THRESHOLD_PX = 400

interface ScrollToTopButtonProps {
  /** Primary scroll container inside AppLayout (`<main>` content column). */
  scrollContainerRef: RefObject<HTMLElement | null>
}

export function ScrollToTopButton({ scrollContainerRef }: ScrollToTopButtonProps) {
  const { t } = useTranslation()
  const [visible, setVisible] = useState(false)

  useEffect(() => {
    const container = scrollContainerRef.current

    const updateVisibility = () => {
      const containerTop = container?.scrollTop ?? 0
      const windowTop = window.scrollY ?? 0
      setVisible(Math.max(containerTop, windowTop) > SCROLL_THRESHOLD_PX)
    }

    updateVisibility()
    container?.addEventListener('scroll', updateVisibility, { passive: true })
    window.addEventListener('scroll', updateVisibility, { passive: true })

    return () => {
      container?.removeEventListener('scroll', updateVisibility)
      window.removeEventListener('scroll', updateVisibility)
    }
  }, [scrollContainerRef])

  if (!visible) return null

  const label = t('common.scrollToTop')

  function handleClick() {
    const reducedMotion =
      typeof window.matchMedia === 'function' &&
      window.matchMedia('(prefers-reduced-motion: reduce)').matches
    const behavior: ScrollBehavior = reducedMotion ? 'auto' : 'smooth'

    const container = scrollContainerRef.current
    if (container && container.scrollTop > 0) {
      if (typeof container.scrollTo === 'function') {
        container.scrollTo({ top: 0, behavior })
      } else {
        container.scrollTop = 0
      }
    }
    if (window.scrollY > 0) {
      if (typeof window.scrollTo === 'function') {
        window.scrollTo({ top: 0, behavior })
      }
    }
  }

  return (
    <Button
      type="button"
      variant="outline"
      size="icon"
      aria-label={label}
      title={label}
      onClick={handleClick}
      className="fixed right-4 bottom-[calc(5rem+env(safe-area-inset-bottom))] z-30 border-border bg-background/95 text-foreground shadow-lg backdrop-blur-sm hover:bg-muted md:right-6 md:bottom-20"
    >
      <ArrowUp className="size-4" aria-hidden="true" />
    </Button>
  )
}
