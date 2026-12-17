// A terminal's text for selecting on a phone: xterm selects with a mouse only, so the phone's
// select mode shows this text instead, where the phone's own selection handles and Copy work.

/** What is read of xterm's `IBuffer` (so it can be tested without a terminal). */
export interface BufferLike {
  readonly length: number
  /** The buffer row shown at the top of the view. */
  readonly viewportY: number
  getLine(y: number): { readonly isWrapped: boolean; translateToString(trimRight?: boolean): string } | undefined
}

export interface TermText {
  /** The rows as text, one line per line the program wrote: rows the terminal wrapped are joined. */
  text: string
  /** Where the row at the top of the view starts in `text`. */
  top: number
}

/** Rows above the view that are kept: a phone lays out the whole text at once. */
export const ROWS_ABOVE = 2000

export function bufferText(b: BufferLike, rowsAbove = ROWS_ABOVE): TermText {
  let first = Math.max(0, b.viewportY - rowsAbove)
  // Start at the beginning of a line, not inside one the terminal wrapped.
  while (first > 0 && b.getLine(first)?.isWrapped) first--
  let text = ''
  let top = 0
  for (let y = first; y < b.length; y++) {
    const row = b.getLine(y)
    if (!row) continue
    if (y > first && !row.isWrapped) text += '\n'
    if (y === b.viewportY) top = text.length
    // A row that goes on in the next one keeps its trailing spaces: they are text.
    const goesOn = b.getLine(y + 1)?.isWrapped ?? false
    text += row.translateToString(!goesOn)
  }
  // The empty rows under the last output.
  text = text.replace(/\s+$/, '')
  return { text, top: Math.min(top, text.length) }
}

/** The run of non-space characters around `offset` (a word, a path, a URL), or null on a space. */
export function wordAt(s: string, offset: number): [number, number] | null {
  const isWord = (c: string | undefined) => c !== undefined && /\S/.test(c)
  let at = Math.min(offset, s.length)
  // A finger between two characters: take the one it is on, or the one before.
  if (!isWord(s[at]) && isWord(s[at - 1])) at--
  if (!isWord(s[at])) return null
  let start = at
  let end = at + 1
  while (isWord(s[start - 1])) start--
  while (isWord(s[end])) end++
  return [start, end]
}
