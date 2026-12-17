// The phone's select mode: a terminal's rows as text, and the word under a finger.

import { describe, expect, it } from 'vitest'
import { bufferText, wordAt, type BufferLike } from './termText'

/** Rows as xterm keeps them: `+` starts a row the terminal wrapped onto from the one above. */
function buffer(rows: string[], viewportY = 0): BufferLike {
  const lines = rows.map((r) => ({ isWrapped: r.startsWith('+'), text: r.replace(/^\+/, '') }))
  return {
    length: lines.length,
    viewportY,
    getLine: (y) => {
      const l = lines[y]
      return l && { isWrapped: l.isWrapped, translateToString: (trim?: boolean) => (trim ? l.text.replace(/\s+$/, '') : l.text) }
    },
  }
}

describe('a terminal as text', () => {
  it('joins the rows the terminal wrapped, so a long line copies as one', () => {
    const b = buffer(['$ ls   ', 'a-very-long-pa', '+th/to/a/file.', '+txt  ', 'done'])
    expect(bufferText(b).text).toBe('$ ls\na-very-long-path/to/a/file.txt\ndone')
  })

  it('keeps the spaces at the end of a row that goes on in the next one', () => {
    expect(bufferText(buffer(['one two ', '+three'])).text).toBe('one two three')
  })

  it('leaves out the empty rows under the last output', () => {
    expect(bufferText(buffer(['$ echo hi', 'hi', '$ ', '', '   ', ''])).text).toBe('$ echo hi\nhi\n$')
  })

  it('says where the row at the top of the view starts, also inside a wrapped line', () => {
    const rows = ['first', 'second', 'a long line', '+ goes on', 'last']
    const at = (y: number) => {
      const t = bufferText(buffer(rows, y))
      return t.text.slice(t.top)
    }
    expect(at(0)).toBe('first\nsecond\na long line goes on\nlast')
    expect(at(1)).toMatch(/^second\n/)
    expect(at(3)).toBe(' goes on\nlast')
    expect(at(4)).toBe('last')
  })

  it('keeps a window above the view, starting at the beginning of a line', () => {
    const t = bufferText(buffer(['old', 'start of a line', '+ and its end', 'shown'], 3), 1)
    expect(t.text).toBe('start of a line and its end\nshown')
    expect(t.text.slice(t.top)).toBe('shown')
  })

  it('stays within the text when the view is on the empty rows', () => {
    expect(bufferText(buffer(['$ ', '', ''], 2))).toEqual({ text: '$', top: 1 })
  })
})

describe('the word under a finger', () => {
  const s = 'see /tmp/a b.log and https://x.test/q?a=1 now'
  const word = (i: number) => {
    const r = wordAt(s, i)
    return r && s.slice(...r)
  }

  it('is the run of characters without spaces: a path or a URL whole', () => {
    expect(word(6)).toBe('/tmp/a')
    expect(word(25)).toBe('https://x.test/q?a=1')
    expect(word(0)).toBe('see')
    expect(word(s.length)).toBe('now')
  })

  it('is the one just before when the finger is right after it', () => {
    expect(word(3)).toBe('see')
  })

  it('is nothing between two spaces', () => {
    expect(wordAt('a  b', 2)).toBeNull()
    expect(wordAt('', 0)).toBeNull()
  })
})
