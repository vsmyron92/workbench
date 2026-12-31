// A full-screen preview over the whole app for one image of a set (an image step,
// a gallery). Arrow keys browse, Esc closes, a click on the image zooms to 100%.

import { useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { ChevronLeft, ChevronRight, Download, ExternalLink, Maximize, Scan, X } from 'lucide-react'
import { IconButton } from '@/ui'

export interface LightboxItem {
  url: string
  name: string
}

export function Lightbox({ items, index, onIndex, onClose }: { items: LightboxItem[]; index: number; onIndex: (i: number) => void; onClose: () => void }) {
  const item = items[index]
  const count = items.length
  const several = count > 1
  const dialogRef = useRef<HTMLDivElement>(null)
  // Zoom and load errors belong to one item: switching items starts over at fit.
  const itemKey = item ? `${index}\n${item.url}` : ''
  const [actualFor, setActualFor] = useState<string | null>(null)
  const [failedFor, setFailedFor] = useState<string | null>(null)
  const actual = actualFor === itemKey
  const failed = failedFor === itemKey
  const toggleZoom = () => setActualFor(actual ? null : itemKey)
  const step = (by: number) => onIndex((((index + by) % count) + count) % count)

  // Focus goes into the dialog while it is open, then back where it was.
  const shown = !!item
  useEffect(() => {
    if (!shown) return
    const before = document.activeElement instanceof HTMLElement ? document.activeElement : null
    dialogRef.current?.focus({ preventScroll: true })
    return () => {
      if (before?.isConnected) before.focus({ preventScroll: true })
    }
  }, [shown])

  // Captured on window before anything else sees them, so the panel underneath
  // does not also act on Esc or the arrows.
  useEffect(() => {
    if (!shown) return
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose()
      else if (several && !e.altKey && !e.ctrlKey && !e.metaKey && e.key === 'ArrowLeft') step(-1)
      else if (several && !e.altKey && !e.ctrlKey && !e.metaKey && e.key === 'ArrowRight') step(1)
      else return
      e.preventDefault()
      e.stopPropagation()
    }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  })

  if (!item) return null
  return createPortal(
    <div className="ws-lightbox" role="dialog" aria-modal="true" aria-label={`Image preview: ${item.name}`} tabIndex={-1} ref={dialogRef}>
      <div className="ws-lightbox-bar">
        <span className="ws-lightbox-caption wb-ellipsis" title={item.name}>
          {item.name}
        </span>
        {several && (
          <span className="wb-small wb-muted">
            {index + 1} / {count}
          </span>
        )}
        <span className="spacer" />
        {several && (
          <>
            <IconButton icon={ChevronLeft} label="Previous (←)" onClick={() => step(-1)} />
            <IconButton icon={ChevronRight} label="Next (→)" onClick={() => step(1)} />
          </>
        )}
        <IconButton icon={actual ? Maximize : Scan} label={actual ? 'Fit to the window' : 'Actual size (100%)'} onClick={toggleZoom} />
        <a className="wb-icon-btn" href={item.url} target="_blank" rel="noopener noreferrer" title="Open the original" aria-label="Open the original">
          <ExternalLink size={16} />
        </a>
        <a className="wb-icon-btn" href={item.url} download={item.name} title="Download" aria-label="Download">
          <Download size={16} />
        </a>
        <IconButton icon={X} label="Close (Esc)" onClick={onClose} />
      </div>
      <div
        className={actual ? 'ws-lightbox-stage actual' : 'ws-lightbox-stage'}
        onClick={(e) => {
          // Only the empty stage around the image.
          if (e.target === e.currentTarget) onClose()
        }}
      >
        {failed ? (
          <div className="ws-lightbox-error" role="alert">
            This image could not be loaded.
          </div>
        ) : (
          <img key={itemKey} src={item.url} alt={item.name} draggable={false} onClick={toggleZoom} onError={() => setFailedFor(itemKey)} />
        )}
      </div>
      <div className="ws-lightbox-note">{several ? '← → to browse · Esc to close' : 'Esc to close'}</div>
    </div>,
    document.body,
  )
}
