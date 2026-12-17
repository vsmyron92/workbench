// The phone's select mode: xterm selects with a mouse only, so the terminal's text is laid
// over it as plain text, at the same place and in the same font, where the phone's own
// selection handles and Copy work. It is a copy taken when select mode opened.

import { useEffect, useLayoutEffect, useRef } from 'react'
import { wordAt } from './lib/termText'
import type { TerminalText } from './TerminalView'

type CaretDoc = Document & {
  caretPositionFromPoint?: (x: number, y: number) => { offsetNode: Node; offset: number } | null
  caretRangeFromPoint?: (x: number, y: number) => Range | null
}

/** The text position under a point. */
function caretAt(x: number, y: number): { node: Node; offset: number } | null {
  const d = document as CaretDoc
  if (d.caretPositionFromPoint) {
    const p = d.caretPositionFromPoint(x, y)
    return p && { node: p.offsetNode, offset: p.offset }
  }
  const r = d.caretRangeFromPoint?.(x, y)
  return r ? { node: r.startContainer, offset: r.startOffset } : null
}

/** Select the word (a path, a URL) under a point, when the point is on it. */
function selectWordAt(box: HTMLElement, x: number, y: number) {
  const at = caretAt(x, y)
  if (!at || at.node.nodeType !== Node.TEXT_NODE || !box.contains(at.node)) return
  const w = wordAt(at.node.textContent ?? '', at.offset)
  if (!w) return
  const range = document.createRange()
  range.setStart(at.node, w[0])
  range.setEnd(at.node, w[1])
  // Past the end of a line the nearest position is its last word: select only what is under the finger.
  const slop = 6
  const on = Array.from(range.getClientRects()).some((r) => x >= r.left - slop && x <= r.right + slop && y >= r.top - slop && y <= r.bottom + slop)
  if (!on) return
  const sel = window.getSelection()
  sel?.removeAllRanges()
  sel?.addRange(range)
}

/** What is selected in `box` now ('' when the selection is elsewhere). */
export function selectionIn(box: HTMLElement | null): string {
  const sel = window.getSelection()
  if (!box || !sel || sel.isCollapsed || !sel.anchorNode || !box.contains(sel.anchorNode)) return ''
  return sel.toString()
}

interface Props {
  text: TerminalText
  /** Where the long press that opened it was (client coordinates): that word is selected. */
  at?: { x: number; y: number } | null
  /** The selection changed: what is selected now. */
  onSelection: (text: string) => void
}

export function SelectText({ text, at, onSelection }: Props) {
  const box = useRef<HTMLDivElement>(null)
  const mark = useRef<HTMLSpanElement>(null)

  // The row that was at the top of the terminal goes at the top; then the word under the finger is selected.
  useLayoutEffect(() => {
    const b = box.current
    const m = mark.current
    if (!b || !m) return
    b.scrollTop = m.offsetTop - parseFloat(getComputedStyle(b).paddingTop || '0')
    if (at) selectWordAt(b, at.x, at.y)
    onSelection(selectionIn(b))
    // Laid out once: the text does not change while it is shown.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  useEffect(() => {
    const changed = () => onSelection(selectionIn(box.current))
    document.addEventListener('selectionchange', changed)
    return () => document.removeEventListener('selectionchange', changed)
  }, [onSelection])

  return (
    <div ref={box} className="wb-ag-select" role="document" aria-label="Terminal text to select" style={{ fontSize: text.fontSize, lineHeight: `${text.rowHeight}px` }}>
      {/* As wide as the terminal's rows, so lines wrap where it wrapped them (narrower when it is sized for another screen). */}
      <pre style={text.width ? { width: text.width, maxWidth: '100%' } : undefined}>
        {text.text.slice(0, text.top)}
        <span ref={mark} />
        {text.text.slice(text.top)}
      </pre>
    </div>
  )
}
