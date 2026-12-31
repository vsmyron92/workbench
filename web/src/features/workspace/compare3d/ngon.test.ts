import { describe, expect, it } from 'vitest'
import { ngonOutline } from './ngon'

type Point = [number, number, number]

/** The outline as a sorted list of undirected edges, for comparing. */
function edges(segments: Float32Array): string[] {
  const out: string[] = []
  for (let i = 0; i < segments.length; i += 6) {
    const a = segments.slice(i, i + 3).join(',')
    const b = segments.slice(i + 3, i + 6).join(',')
    out.push(a < b ? `${a}|${b}` : `${b}|${a}`)
  }
  return out.sort()
}

const edge = (a: Point, b: Point) => {
  const p = a.join(',')
  const q = b.join(',')
  return p < q ? `${p}|${q}` : `${q}|${p}`
}

// A unit quad and a pentagon next to it.
const Q: Point[] = [
  [0, 0, 0],
  [1, 0, 0],
  [1, 1, 0],
  [0, 1, 0],
]
const P: Point[] = [
  [2, 0, 0],
  [3, 0, 0],
  [3.5, 1, 0],
  [2.5, 2, 0],
  [1.5, 1, 0],
]
const flat = (points: Point[]) => points.flat()

describe('ngonOutline', () => {
  it('outlines a quad made of two triangles: 4 edges, no diagonal', () => {
    const out = ngonOutline([0, 1, 2, 0, 2, 3], flat(Q))
    expect(out).toHaveLength(4 * 6)
    expect(edges(out)).toEqual([edge(Q[0], Q[1]), edge(Q[1], Q[2]), edge(Q[2], Q[3]), edge(Q[3], Q[0])].sort())
  })

  it('reads the same quad without an index, by position', () => {
    const corners = [Q[0], Q[1], Q[2], Q[0], Q[2], Q[3]]
    expect(edges(ngonOutline(null, flat(corners)))).toEqual(edges(ngonOutline([0, 1, 2, 0, 2, 3], flat(Q))))
  })

  it('starts a new polygon when the first vertex changes', () => {
    // The quad (anchor 0), then a pentagon fanned from its own first vertex (4).
    const positions = flat([...Q, ...P])
    const index = [0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7, 4, 7, 8]
    const out = edges(ngonOutline(index, positions))
    expect(out).toHaveLength(4 + 5)
    expect(out).toContain(edge(P[4], P[0]))
    expect(out).not.toContain(edge(P[0], P[2]))
    expect(out).not.toContain(edge(P[0], P[3]))
  })

  it('keeps every edge of plain triangles, whose first vertices differ', () => {
    // Two triangles sharing an edge but not a first vertex: two polygons.
    const out = ngonOutline([0, 1, 2, 2, 3, 0], flat(Q))
    expect(out).toHaveLength(6 * 6)
  })

  it('draws nothing for flat triangles and a trailing partial triangle', () => {
    // A triangle with two equal corners uses its one real edge twice.
    expect(ngonOutline([0, 0, 1], flat(Q))).toHaveLength(0)
    expect(ngonOutline([0, 1, 2, 0], flat(Q))).toHaveLength(3 * 6)
    expect(ngonOutline([], [])).toHaveLength(0)
  })
})
