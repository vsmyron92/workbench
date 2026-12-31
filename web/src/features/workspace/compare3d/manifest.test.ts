import { describe, expect, it } from 'vitest'
import { singleModelManifest } from '../logic'
import { assetUrl, initialMode, parseManifest, statsText } from './manifest'

describe('parseManifest', () => {
  it('refuses a manifest without tests', () => {
    for (const bad of [null, 42, 'tests', [], {}, { tests: [] }, { tests: 'x' }]) {
      expect(() => parseManifest(bad)).toThrow('The manifest has no tests')
    }
  })

  it('refuses a manifest whose tests name no model file', () => {
    expect(() => parseManifest({ tests: [{ models: [] }, { models: [{ label: 'no file' }, { file: 3 }] }, { name: 'no models' }, 'x'] })).toThrow(
      'No test in the manifest lists a model file',
    )
  })

  it('normalises tests and models, dropping what cannot be used', () => {
    const m = parseManifest({
      title: 'Robots',
      tests: [
        'not a test',
        { models: [] },
        {
          models: [{ file: 'a.glb' }, { file: 'b.glb', label: 'B', alias: 'Model 2', accent: '#abc', rotationY: 90, logo: 'b.png', note: 'v2' }, { label: 'x' }],
          defaultMode: 'quads',
          kind: 'lowpoly',
          input: 'ref.png',
          note: 'Same prompt',
        },
        { id: 7, name: 'Hero', models: [{ file: 'c.glb', label: 3 }], defaultMode: 'sparkles', kind: 'huge' },
      ],
    })
    expect(m).toEqual({
      title: 'Robots',
      tests: [
        {
          id: '2',
          name: 'Test 3',
          kind: 'lowpoly',
          defaultMode: 'wire',
          note: 'Same prompt',
          input: 'ref.png',
          models: [
            { file: 'a.glb', label: 'a.glb' },
            { file: 'b.glb', label: 'B', alias: 'Model 2', accent: '#abc', rotationY: 90, logo: 'b.png', note: 'v2' },
          ],
        },
        { id: '7', name: 'Hero', models: [{ file: 'c.glb', label: '3' }] },
      ],
    })
  })

  it('keeps only a string title and well-typed optional fields', () => {
    const m = parseManifest({ title: 5, tests: [{ note: { html: '<b>' }, input: 1, models: [{ file: 'a.glb', rotationY: '90', alias: ['x'], note: {} }] }] })
    expect(m).toEqual({ tests: [{ id: '0', name: 'Test 1', models: [{ file: 'a.glb', label: 'a.glb' }] }] })
  })

  it('accepts the manifest of a single model step', () => {
    const m = singleModelManifest('models/fox.glb', 'Fox')
    expect(parseManifest(m)).toEqual(m)
  })
})

describe('3D viewer helpers', () => {
  it('opens a test in its own mode, else by kind', () => {
    expect(initialMode({ defaultMode: 'normals', kind: 'lowpoly' })).toBe('normals')
    expect(initialMode({ kind: 'lowpoly' })).toBe('wire')
    expect(initialMode({ kind: 'highpoly' })).toBe('pbr')
    expect(initialMode({})).toBe('pbr')
  })

  it('resolves manifest files next to the manifest, on this origin only', () => {
    const page = 'http://127.0.0.1:7960/'
    const manifest = '/view/g/card/tests/manifest.json'
    expect(assetUrl('a.glb', manifest, page)).toBe('/view/g/card/tests/a.glb')
    expect(assetUrl('../img/ref 1.png', manifest, page)).toBe('/view/g/card/img/ref%201.png')
    expect(assetUrl('https://example.com/x.glb', manifest, page)).toBeNull()
    expect(assetUrl('//example.com/x.glb', manifest, page)).toBeNull()
    expect(assetUrl('data:image/png;base64,xx', manifest, page)).toBeNull()
    // A single model's file is its name as it is on disk.
    expect(assetUrl('fox #2.glb', '/view/g/card/fox%20%232.glb', page, true)).toBe('/view/g/card/fox%20%232.glb')
  })

  it('sums a model up', () => {
    expect(statsText({ triangles: 12480, vertices: 6302, meshes: 3, textureSize: 2048 })).toBe('12,480 tris · 6,302 verts · 3 meshes · 2K tex')
    expect(statsText({ triangles: 12, vertices: 8, meshes: 1, textureSize: 0 })).toBe('12 tris · 8 verts · 1 mesh · untextured')
    expect(statsText({ triangles: 1, vertices: 3, meshes: 1, textureSize: 600 })).toBe('1 tris · 3 verts · 1 mesh · 600px tex')
  })
})
