// Polygon outlines of meshes that use glTF's FB_ngon_encoding (unit-tested in
// ngon.test.ts), so the wireframe shows the quads and n-gons the artist modelled
// instead of the triangles they were cut into.
//
// The extension changes nothing in the data, only how it is ordered: the triangles
// of one polygon come one after another and all start at the same vertex, and the
// next polygon starts at a different one. Inside a polygon, an edge that one
// triangle uses is part of the outline; an edge two triangles share is a diagonal
// the triangulation added.

/**
 * Outline edges as line-segment endpoints (x, y, z, x, y, z per edge) for
 * `THREE.LineSegments`. `positions` holds x, y, z per vertex; `index` lists three
 * vertices per triangle, or is null when every three vertices make one. Without an
 * index, vertices at the same position count as the same vertex.
 */
export function ngonOutline(index: ArrayLike<number> | null | undefined, positions: ArrayLike<number>): Float32Array {
  const corners = index ? index.length : Math.floor(positions.length / 3)
  const vertexAt = index ? (k: number) => index[k] : (k: number) => k
  const same = index
    ? (a: number, b: number) => a === b
    : (a: number, b: number) =>
        a === b || (positions[3 * a] === positions[3 * b] && positions[3 * a + 1] === positions[3 * b + 1] && positions[3 * a + 2] === positions[3 * b + 2])

  const out: number[] = []
  // The polygon being read: its edges as vertex pairs, and how many of its triangles use each.
  const ends: number[] = []
  const uses: number[] = []

  const emit = (v: number) => out.push(positions[3 * v], positions[3 * v + 1], positions[3 * v + 2])
  const closePolygon = () => {
    for (let e = 0; e < uses.length; e++) {
      if (uses[e] !== 1) continue
      emit(ends[2 * e])
      emit(ends[2 * e + 1])
    }
    ends.length = 0
    uses.length = 0
  }
  // Polygons are small, so a scan of the edges so far beats hashing them.
  const addEdge = (a: number, b: number) => {
    if (same(a, b)) return
    for (let e = 0; e < uses.length; e++) {
      const p = ends[2 * e]
      const q = ends[2 * e + 1]
      if ((same(p, a) && same(q, b)) || (same(p, b) && same(q, a))) {
        uses[e]++
        return
      }
    }
    ends.push(a, b)
    uses.push(1)
  }

  let anchor = -1
  for (let k = 0; k + 2 < corners; k += 3) {
    const a = vertexAt(k)
    const b = vertexAt(k + 1)
    const c = vertexAt(k + 2)
    if (anchor < 0 || !same(anchor, a)) {
      closePolygon()
      anchor = a
    }
    addEdge(a, b)
    addEdge(b, c)
    addEdge(c, a)
  }
  closePolygon()
  return new Float32Array(out)
}
