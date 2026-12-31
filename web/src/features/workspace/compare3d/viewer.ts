// One pane of the 3D comparison, imperatively: a three.js renderer, scene, camera and
// orbit controls in a container element, a loaded glTF model and its shading modes.
//
// The app's CSP shapes the loading:
// - no WebAssembly: Draco meshes are decoded by the asm.js build of the decoder;
// - `connect-src 'self'` refuses fetch() of blob: and data: URLs, which is how
//   ImageBitmapLoader reads a .glb's embedded images, while `img-src` allows them:
//   textures are decoded through <img> (TextureLoader) instead.

import {
  ACESFilmicToneMapping,
  AmbientLight,
  Box3,
  BufferGeometry,
  Color,
  DirectionalLight,
  DoubleSide,
  Float32BufferAttribute,
  Group,
  HemisphereLight,
  LineBasicMaterial,
  LineSegments,
  MathUtils,
  MeshBasicMaterial,
  MeshNormalMaterial,
  MeshStandardMaterial,
  PerspectiveCamera,
  PMREMGenerator,
  Scene,
  SRGBColorSpace,
  TextureLoader,
  Vector3,
  Vector4,
  WebGLRenderer,
  WireframeGeometry,
  type Material,
  type Mesh,
  type Object3D,
  type Texture,
  type WebGLRenderTarget,
} from 'three'
import { OrbitControls } from 'three/examples/jsm/controls/OrbitControls.js'
import { RoomEnvironment } from 'three/examples/jsm/environments/RoomEnvironment.js'
import { DRACOLoader } from 'three/examples/jsm/loaders/DRACOLoader.js'
import { GLTFLoader, type GLTFLoaderPlugin, type GLTFParser } from 'three/examples/jsm/loaders/GLTFLoader.js'
import dracoDecoderUrl from 'three/examples/jsm/libs/draco/draco_decoder.js?url'
import { cssVar } from '@/theme/palette'
import { SHADING_MODES, type ShadingModeId } from '../logic'
import { ngonOutline } from './ngon'

export type ShadingMode = ShadingModeId

export interface ViewerStats {
  vertices: number
  triangles: number
  meshes: number
  materials: number
  hasBaseMap: boolean
  hasNormalMap: boolean
  hasRoughMap: boolean
  hasMetalMap: boolean
  /** Largest texture edge in px, 0 when untextured. */
  textureSize: number
}

export interface CameraState {
  pos: [number, number, number]
  target: [number, number, number]
}

/** Every model is scaled so that its largest dimension is this many units. */
const MODEL_SIZE = 2
/** Room around a framed model (1 = touching the edges). */
const FRAME_MARGIN = 1.15
/** How far above the model's centre the camera looks from, in degrees. */
const FRAME_ELEVATION = 12
/**
 * After the user lets go, the orbit glides on (damping). Those frames still count as
 * the user's move, so locked panes follow to where it stops, but for no longer than this.
 */
const GLIDE_FRAMES = 90

// ---------------------------------------------------------------- shared Draco decoder

/** One decoder for every pane: its workers each compile the whole asm.js decoder. */
let draco: DRACOLoader | null = null
let viewersAlive = 0
let dracoIdle: ReturnType<typeof setTimeout> | undefined

function sharedDraco(): DRACOLoader {
  if (!draco) {
    const loader = new DRACOLoader().setWorkerLimit(2)
    // The bundled decoder has a hashed file name, and setDecoderPath() only takes a
    // folder; setDecoderConfig() is deprecated. Both settings live in these fields.
    const fields = loader as unknown as { decoderPaths: { dep_js: string | null }; decoderConfig: Record<string, unknown> }
    fields.decoderPaths.dep_js = dracoDecoderUrl
    fields.decoderConfig = { type: 'js' }
    draco = loader
  }
  return draco
}

function viewerCreated() {
  viewersAlive++
  clearTimeout(dracoIdle)
}

/** The last pane closed: stop the decoder's workers after a while (a test switch reopens panes at once). */
function viewerDisposed() {
  viewersAlive = Math.max(0, viewersAlive - 1)
  if (viewersAlive) return
  clearTimeout(dracoIdle)
  dracoIdle = setTimeout(() => {
    if (viewersAlive || !draco) return
    draco.dispose()
    draco = null
  }, 60_000)
}

/** A GLTFLoader plugin that only swaps the parser's texture loader for one that uses <img>. */
function textureThroughImg(parser: GLTFParser): GLTFLoaderPlugin {
  const loader = new TextureLoader(parser.options.manager)
  loader.setCrossOrigin(parser.options.crossOrigin)
  loader.setRequestHeader(parser.options.requestHeader)
  parser.textureLoader = loader
  return { name: 'workbench_texture_through_img' }
}

// ---------------------------------------------------------------- helpers

/** A theme colour (tokens.css) for a material; a grey level when the token is missing. */
function themeColor(token: string, grey: number): Color {
  const color = new Color().setScalar(grey)
  const value = cssVar(token)
  if (value) color.setStyle(value)
  return color
}

const materialsOf = (m: Material | Material[]): Material[] => (Array.isArray(m) ? m : [m])

function texturesOf(material: Material): Texture[] {
  return Object.values(material).filter((v): v is Texture => !!v && (v as Texture).isTexture === true)
}

/** Frees the GPU side of everything under `root`: geometries, materials and their textures. */
function disposeTree(root: Object3D) {
  const geometries = new Set<BufferGeometry>()
  const materials = new Set<Material>()
  root.traverse((o) => {
    const holder = o as Partial<Mesh>
    if (holder.geometry) geometries.add(holder.geometry)
    if (holder.material) for (const m of materialsOf(holder.material)) materials.add(m)
  })
  for (const g of geometries) g.dispose()
  for (const m of materials) {
    for (const t of texturesOf(m)) t.dispose()
    m.dispose()
  }
}

/** Line segments around each polygon of an FB_ngon_encoding mesh. */
function outlineGeometry(geometry: BufferGeometry): BufferGeometry {
  const out = new BufferGeometry()
  const pos = geometry.getAttribute('position')
  if (!pos) return out
  // Read through the attribute so interleaved and quantized positions come out as floats.
  const positions = new Float32Array(pos.count * 3)
  for (let i = 0; i < pos.count; i++) {
    positions[3 * i] = pos.getX(i)
    positions[3 * i + 1] = pos.getY(i)
    positions[3 * i + 2] = pos.getZ(i)
  }
  out.setAttribute('position', new Float32BufferAttribute(ngonOutline(geometry.index?.array ?? null, positions), 3))
  return out
}

/**
 * Replaces the texture lookup of MeshBasicMaterial so a data map (normals, roughness,
 * metalness) shows the numbers it stores, as an image viewer would show the file:
 * the whole RGB, or one channel as grey (`wbPick` = 1, the channel in `wbMask`),
 * times `wbFactor`, decoded from sRGB so the output's sRGB encoding cancels out.
 */
const DATA_MAP_FRAGMENT = /* glsl */ `
#ifdef USE_MAP
  vec4 wbTexel = texture2D( map, vMapUv );
  vec3 wbValue = mix( wbTexel.rgb, vec3( dot( wbTexel, wbMask ) ), wbPick ) * wbFactor;
  diffuseColor.rgb *= sRGBTransferEOTF( vec4( wbValue, 1.0 ) ).rgb;
#endif
`

function dataMapMaterial(map: Texture, channel: Vector4 | null, factor: number): MeshBasicMaterial {
  const material = new MeshBasicMaterial({ map, toneMapped: false })
  const uniforms = {
    wbMask: { value: channel ?? new Vector4() },
    wbPick: { value: channel ? 1 : 0 },
    wbFactor: { value: factor },
  }
  // The same source for every such material, so they share one compiled program.
  material.onBeforeCompile = (shader) => {
    Object.assign(shader.uniforms, uniforms)
    shader.fragmentShader =
      'uniform vec4 wbMask;\nuniform float wbPick;\nuniform float wbFactor;\n' + shader.fragmentShader.replace('#include <map_fragment>', DATA_MAP_FRAGMENT)
  }
  return material
}

/** A flat data value (0–1 per channel) shown as the number it is, like `dataMapMaterial`. */
function dataValueMaterial(r: number, g: number, b: number): MeshBasicMaterial {
  return new MeshBasicMaterial({ color: new Color().setRGB(r, g, b, SRGBColorSpace), toneMapped: false })
}

// glTF keeps roughness in the green channel and metalness in the blue one.
const GREEN = new Vector4(0, 1, 0, 0)
const BLUE = new Vector4(0, 0, 1, 0)

// ---------------------------------------------------------------- the viewer

export class Viewer {
  /** The user moved this pane's camera (not a re-frame, a spin or `applyCamera`). */
  onCameraChange: ((s: CameraState) => void) | null = null
  onStats: ((s: ViewerStats) => void) | null = null

  private readonly container: HTMLElement
  private readonly renderer: WebGLRenderer
  private readonly scene = new Scene()
  private readonly camera = new PerspectiveCamera(40, 1, 0.01, 200)
  private readonly controls: OrbitControls
  private readonly observer: ResizeObserver
  /** Hemisphere, key and fill: clay and wireframe. */
  private readonly rig = new Group()
  /** Ambient and two directional lights on top of the environment: textured. */
  private readonly pbrLights = new Group()

  private raf = 0
  private lastFrame = 0
  private disposed = false
  private needsRender = true
  private dragging = false
  private glide = 0
  private loads = 0
  private mode: ShadingMode = 'solid'

  /** The loaded scene inside a group that rotates, scales and centres it. */
  private model: Group | null = null
  /** The model's box after normalising. */
  private readonly bounds = new Box3(new Vector3(-1, -1, -1), new Vector3(1, 1, 1))
  /** The file declares FB_ngon_encoding. */
  private ngon = false
  /** Each mesh's own material(s), as loaded. */
  private readonly originals = new Map<Mesh, Material | Material[]>()
  /** Wireframe edges per mesh, kept across mode switches. */
  private readonly edges = new Map<Mesh, BufferGeometry>()
  /** What the current mode added: materials we made and line overlays. */
  private modeMaterials: Material[] = []
  private overlays: Object3D[] = []

  private pmrem: PMREMGenerator | null = null
  private envTarget: WebGLRenderTarget | null = null

  /** Throws when WebGL is not available. */
  constructor(container: HTMLElement) {
    this.container = container
    this.renderer = new WebGLRenderer({ antialias: true, alpha: true })
    this.renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2))
    this.renderer.outputColorSpace = SRGBColorSpace
    this.renderer.toneMapping = ACESFilmicToneMapping
    container.appendChild(this.renderer.domElement)
    viewerCreated()

    this.controls = new OrbitControls(this.camera, this.renderer.domElement)
    this.controls.enableDamping = true
    this.controls.dampingFactor = 0.08
    this.controls.minDistance = 0.2
    this.controls.maxDistance = 40
    this.controls.autoRotateSpeed = 1.5
    this.controls.addEventListener('start', this.onStart)
    this.controls.addEventListener('end', this.onEnd)
    this.controls.addEventListener('change', this.onChange)
    this.renderer.domElement.addEventListener('pointerdown', this.onPointerDown)

    this.buildLights()
    this.setMode(this.mode)

    this.observer = new ResizeObserver(() => this.resize())
    this.observer.observe(container)
    this.resize()
    this.frame()
    this.raf = requestAnimationFrame(this.tick)
  }

  /** Loads a .glb/.gltf in place of the current model. `rotationY` is in degrees. */
  async load(url: string, rotationY = 0): Promise<void> {
    const seq = ++this.loads
    const loader = new GLTFLoader().setDRACOLoader(sharedDraco()).register(textureThroughImg)
    const gltf = await loader.loadAsync(url)
    if (this.disposed || seq !== this.loads) {
      disposeTree(gltf.scene)
      return
    }
    this.clearModel()

    // Rotate first, so the size and centre are measured as the model is shown.
    const root = gltf.scene
    root.rotation.y = MathUtils.degToRad(Number.isFinite(rotationY) ? rotationY : 0)
    const pivot = new Group()
    pivot.add(root)
    pivot.updateMatrixWorld(true)
    const box = new Box3().setFromObject(pivot, true)
    if (box.isEmpty()) box.set(new Vector3(-1, -1, -1), new Vector3(1, 1, 1))
    const size = box.getSize(new Vector3())
    const centre = box.getCenter(new Vector3())
    const scale = MODEL_SIZE / (Math.max(size.x, size.y, size.z) || 1)
    pivot.scale.setScalar(scale)
    pivot.position.copy(centre).multiplyScalar(-scale)
    pivot.updateMatrixWorld(true)
    this.bounds.copy(box).translate(centre.negate())
    this.bounds.min.multiplyScalar(scale)
    this.bounds.max.multiplyScalar(scale)

    root.traverse((o) => {
      const mesh = o as Mesh
      if (!mesh.isMesh) return
      if (!mesh.geometry.getAttribute('normal')) mesh.geometry.computeVertexNormals()
      this.originals.set(mesh, mesh.material)
    })
    const used: unknown = gltf.parser.json?.extensionsUsed
    this.ngon = Array.isArray(used) && used.includes('FB_ngon_encoding')

    this.model = pivot
    this.scene.add(pivot)
    this.onStats?.(this.stats())
    this.frame()
    this.setMode(this.mode)
  }

  setMode(mode: ShadingMode) {
    // A manifest's odd value must not leave a model unlit and black.
    const next: ShadingMode = (SHADING_MODES as readonly string[]).includes(mode) ? mode : 'solid'
    this.mode = next
    this.releaseMode()
    this.rig.visible = next === 'solid' || next === 'wire'
    this.pbrLights.visible = next === 'pbr'
    this.scene.environment = next === 'pbr' ? this.environment() : null
    if (this.model) this.applyMode(next)
    this.needsRender = true
  }

  setAutoRotate(on: boolean) {
    this.controls.autoRotate = on
    this.needsRender = true
  }

  /** Fits the camera to the model, looking from the front and a little above. Not reported to `onCameraChange`. */
  frame() {
    const size = this.bounds.getSize(new Vector3())
    const centre = this.bounds.getCenter(new Vector3())
    const halfV = MathUtils.degToRad(this.camera.fov) / 2
    const aspect = this.camera.aspect > 0 && Number.isFinite(this.camera.aspect) ? this.camera.aspect : 1
    const halfH = Math.atan(Math.tan(halfV) * aspect)
    // The front of the box must fit in both directions (a narrow pane is limited by
    // its width); the camera then backs off by half the depth.
    const fit = Math.max(size.y / 2 / Math.tan(halfV), size.x / 2 / Math.tan(halfH))
    const distance = fit * FRAME_MARGIN + size.z / 2
    const lift = MathUtils.degToRad(FRAME_ELEVATION)

    this.stopGliding()
    this.controls.target.copy(centre)
    this.camera.position.set(centre.x, centre.y + Math.sin(lift) * distance, centre.z + Math.cos(lift) * distance)
    this.camera.near = Math.max(distance / 100, 0.001)
    this.camera.far = distance * 100
    this.camera.updateProjectionMatrix()
    this.camera.lookAt(centre)
    this.needsRender = true
  }

  cameraState(): CameraState {
    const p = this.camera.position
    const t = this.controls.target
    return { pos: [p.x, p.y, p.z], target: [t.x, t.y, t.z] }
  }

  /** Takes another pane's camera (camera lock). Not reported back to `onCameraChange`. */
  applyCamera(state: CameraState) {
    // The user is holding this pane: their hand wins.
    if (this.dragging) return
    this.stopGliding()
    this.camera.position.fromArray(state.pos)
    this.controls.target.fromArray(state.target)
    this.camera.lookAt(this.controls.target)
    this.needsRender = true
  }

  dispose() {
    if (this.disposed) return
    this.disposed = true
    cancelAnimationFrame(this.raf)
    this.observer.disconnect()
    this.onCameraChange = null
    this.onStats = null
    this.renderer.domElement.removeEventListener('pointerdown', this.onPointerDown)
    this.controls.removeEventListener('start', this.onStart)
    this.controls.removeEventListener('end', this.onEnd)
    this.controls.removeEventListener('change', this.onChange)
    this.controls.dispose()
    this.clearModel()
    this.envTarget?.dispose()
    this.pmrem?.dispose()
    this.renderer.dispose()
    // Browsers allow only so many live WebGL contexts; give this one back now.
    this.renderer.forceContextLoss()
    this.renderer.domElement.remove()
    viewerDisposed()
  }

  // ---------------------------------------------------------------- loop and input

  private readonly tick = (now: number) => {
    this.raf = requestAnimationFrame(this.tick)
    // Seconds since the last frame, so the spin keeps its speed on fast displays.
    const dt = this.lastFrame ? Math.min((now - this.lastFrame) / 1000, 0.1) : 1 / 60
    this.lastFrame = now
    const moved = this.controls.update(dt)
    if (this.glide > 0) this.glide = moved ? this.glide - 1 : 0
    if (moved || this.needsRender) this.render()
  }

  private render() {
    this.needsRender = false
    this.renderer.render(this.scene, this.camera)
  }

  private resize() {
    const w = this.container.clientWidth
    const h = this.container.clientHeight
    if (!w || !h) return
    this.renderer.setSize(w, h, false)
    this.camera.aspect = w / h
    this.camera.updateProjectionMatrix()
    // Resizing clears the canvas: draw again before the browser paints it empty.
    this.render()
  }

  private readonly onStart = () => {
    this.dragging = true
    this.glide = 0
  }

  private readonly onEnd = () => {
    this.dragging = false
    this.glide = GLIDE_FRAMES
  }

  private readonly onChange = () => {
    this.needsRender = true
    if (this.dragging || this.glide > 0) this.onCameraChange?.(this.cameraState())
  }

  /** Grabbing the model stops its spin (a wheel zoom does not). */
  private readonly onPointerDown = () => {
    this.controls.autoRotate = false
  }

  /**
   * Ends a glide before the camera is set from outside: stops reporting it, and spends
   * the orbit's leftover momentum so it cannot carry the new camera away. With damping
   * off, one update() applies whatever is left and clears it; the caller then
   * overwrites the camera anyway.
   */
  private stopGliding() {
    this.glide = 0
    this.controls.enableDamping = false
    this.controls.update()
    this.controls.enableDamping = true
  }

  // ---------------------------------------------------------------- lights and modes

  private buildLights() {
    const hemisphere = new HemisphereLight()
    hemisphere.groundColor.setScalar(0.35)
    hemisphere.intensity = 1.4
    const key = new DirectionalLight()
    key.intensity = 2.2
    key.position.set(3, 5, 4)
    const fill = new DirectionalLight()
    fill.intensity = 0.7
    fill.position.set(-4, 2, -3)
    this.rig.add(hemisphere, key, fill)

    const ambient = new AmbientLight()
    ambient.intensity = 0.25
    const sun = new DirectionalLight()
    sun.intensity = 1.2
    sun.position.set(3, 5, 4)
    const back = new DirectionalLight()
    back.intensity = 0.5
    back.position.set(-3, 3, -4)
    this.pbrLights.add(ambient, sun, back)

    this.scene.add(this.rig, this.pbrLights)
  }

  /** A room lit by area lights, pre-filtered once for reflections: no HDRI to download. */
  private environment(): Texture {
    if (!this.envTarget) {
      this.pmrem = new PMREMGenerator(this.renderer)
      const room = new RoomEnvironment()
      this.envTarget = this.pmrem.fromScene(room, 0.04)
      room.dispose()
    }
    return this.envTarget.texture
  }

  private own<M extends Material>(material: M): M {
    this.modeMaterials.push(material)
    return material
  }

  /** Puts the loaded materials back and frees what the last mode made (never the loaded assets). */
  private releaseMode() {
    for (const o of this.overlays) o.removeFromParent()
    this.overlays = []
    for (const [mesh, material] of this.originals) mesh.material = material
    for (const m of this.modeMaterials) m.dispose()
    this.modeMaterials = []
  }

  private applyMode(mode: ShadingMode) {
    const meshes = [...this.originals.keys()]
    switch (mode) {
      case 'pbr':
        return
      case 'solid': {
        const clay = this.own(new MeshStandardMaterial({ color: themeColor('--fg-muted', 0.62), metalness: 0, roughness: 0.85, side: DoubleSide }))
        for (const mesh of meshes) mesh.material = clay
        return
      }
      case 'normals': {
        const normals = this.own(new MeshNormalMaterial({ side: DoubleSide }))
        for (const mesh of meshes) mesh.material = normals
        return
      }
      case 'wire': {
        // The body only hides what is behind it; the offset pushes it back so the
        // lines on its surface win the depth test.
        const body = this.own(
          new MeshBasicMaterial({
            color: themeColor('--bg', 0.12),
            side: DoubleSide,
            polygonOffset: true,
            polygonOffsetFactor: 1,
            polygonOffsetUnits: 1,
            toneMapped: false,
          }),
        )
        const line = this.own(new LineBasicMaterial({ color: themeColor('--fg', 0.88), toneMapped: false }))
        for (const mesh of meshes) {
          mesh.material = body
          const lines = new LineSegments(this.edgesOf(mesh), line)
          mesh.add(lines)
          this.overlays.push(lines)
        }
        return
      }
      default: {
        // Channel views read the first material of each mesh; meshes sharing it share the view.
        const views = new Map<Material, Material>()
        for (const mesh of meshes) {
          const source = materialsOf(this.originals.get(mesh) ?? mesh.material)[0]
          let view = views.get(source)
          if (!view) {
            view = this.own(this.channelMaterial(mode, source))
            views.set(source, view)
          }
          mesh.material = view
        }
      }
    }
  }

  private channelMaterial(mode: 'albedo' | 'normalMap' | 'rough' | 'metal', source: Material): Material {
    const s = source as Partial<MeshStandardMaterial>
    switch (mode) {
      case 'albedo': {
        // The map as authored (under the default white tint), else the flat colour.
        const albedo = new MeshBasicMaterial({ side: source.side, alphaTest: source.alphaTest, toneMapped: false })
        if (s.map) albedo.map = s.map
        else if (s.color) albedo.color.copy(s.color)
        return albedo
      }
      case 'normalMap':
        // No map: the flat "straight up" blue every tangent-space normal map starts from.
        return s.normalMap ? dataMapMaterial(s.normalMap, null, 1) : dataValueMaterial(0.5, 0.5, 1)
      case 'rough': {
        const roughness = s.roughness ?? 1
        return s.roughnessMap ? dataMapMaterial(s.roughnessMap, GREEN, roughness) : dataValueMaterial(roughness, roughness, roughness)
      }
      case 'metal': {
        const metalness = s.metalness ?? 0
        return s.metalnessMap ? dataMapMaterial(s.metalnessMap, BLUE, metalness) : dataValueMaterial(metalness, metalness, metalness)
      }
    }
  }

  private edgesOf(mesh: Mesh): BufferGeometry {
    let geometry = this.edges.get(mesh)
    if (!geometry) {
      geometry = this.ngon ? outlineGeometry(mesh.geometry) : new WireframeGeometry(mesh.geometry)
      this.edges.set(mesh, geometry)
    }
    return geometry
  }

  // ---------------------------------------------------------------- model

  private stats(): ViewerStats {
    const s: ViewerStats = {
      vertices: 0,
      triangles: 0,
      meshes: 0,
      materials: 0,
      hasBaseMap: false,
      hasNormalMap: false,
      hasRoughMap: false,
      hasMetalMap: false,
      textureSize: 0,
    }
    const materials = new Set<Material>()
    for (const [mesh, material] of this.originals) {
      s.meshes++
      const position = mesh.geometry.getAttribute('position')
      if (position) {
        s.vertices += position.count
        s.triangles += Math.floor((mesh.geometry.index ? mesh.geometry.index.count : position.count) / 3)
      }
      for (const m of materialsOf(material)) materials.add(m)
    }
    s.materials = materials.size
    for (const m of materials) {
      const std = m as Partial<MeshStandardMaterial>
      s.hasBaseMap ||= !!std.map
      s.hasNormalMap ||= !!std.normalMap
      s.hasRoughMap ||= !!std.roughnessMap
      s.hasMetalMap ||= !!std.metalnessMap
      for (const t of texturesOf(m)) {
        const image = t.image as { width?: number; height?: number } | null | undefined
        s.textureSize = Math.max(s.textureSize, image?.width ?? 0, image?.height ?? 0)
      }
    }
    return s
  }

  private clearModel() {
    this.releaseMode()
    for (const g of this.edges.values()) g.dispose()
    this.edges.clear()
    if (this.model) {
      this.scene.remove(this.model)
      disposeTree(this.model)
    }
    this.model = null
    this.originals.clear()
    this.needsRender = true
  }
}
