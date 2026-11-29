// SPDX-License-Identifier: AGPL-3.0-only
// Draws a prepared frame with three.js: a depth buffer, an orthographic
// camera, and two renderings.
//
// line: every face gets one of three flat tones by where it faces relative
//   to the camera, and the outlines of `outline.js` are drawn as ribbons of
//   constant width that the depth buffer hides behind what is in front.
// lit: shaded materials under one light that casts soft shadows.
//
// `renderOrder` gives the passes:
//   opaque:      faces · flat things in push order · the solids' lines
//   transparent: the ground's shadow · depth of fading solids · their faces ·
//                fading flat things · the fading solids' lines
// Flat things (plates, discs, lines, decals) never write depth: a fill and
// the lines pushed after it layer as they were pushed, so a filled plate
// covers the drawing under it on the same face, as paint would.
// A fading solid writes its depth first and its color after, so it fades as
// one picture and never shows its own far side.

import {
  BufferGeometry,
  Color,
  CustomBlending,
  DirectionalLight,
  DoubleSide,
  DynamicDrawUsage,
  Float32BufferAttribute,
  FrontSide,
  Group,
  HemisphereLight,
  InstancedBufferGeometry,
  InstancedInterleavedBuffer,
  InterleavedBufferAttribute,
  LessEqualDepth,
  Matrix3,
  Mesh,
  MeshStandardMaterial,
  OneFactor,
  OneMinusSrcAlphaFactor,
  OrthographicCamera,
  PCFShadowMap,
  PlaneGeometry,
  Scene,
  ShaderMaterial,
  ShadowMaterial,
  SRGBColorSpace,
  SrcAlphaFactor,
  Vector2,
  Vector3,
  WebGLRenderer,
} from "three";

import { SU, projRest } from "./camera.js";
import { GeometryCache } from "./geometry.js";
import { LIGHT } from "./light.js";
import { outline } from "./outline.js";
import { bodyTones, custom, fill, mix, solidTones, stroke } from "../palette.js";
import { inkFor } from "./prepare.js";
import { plane } from "./resolve.js";

/** The line width in CSS pixels, as the engine before the kit drew it. */
export const LINE_WIDTH = 1.25;

const SOLID = 0;
const BODY = 1;
const FLAT = 2;
const SHADOW = 3;

const FACE_VERTEX = /* glsl */ `
uniform mat3 uNormalMat;
varying vec3 vN;
varying float vH;
varying vec3 vLocal;
void main() {
  vN = uNormalMat * normal;
  vH = uv.y;
  vLocal = position;
  gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
}`;

// Colors are sRGB and written as they are, so a tone on screen is the
// palette's number and blends the way a browser blends CSS colors.
const FACE_FRAGMENT = /* glsl */ `
uniform vec3 uC0;
uniform vec3 uC1;
uniform vec3 uC2;
uniform float uAlpha;
uniform int uKind;
uniform float uSoft;
uniform vec3 uRight;
uniform vec3 uBack;
uniform vec3 uLight;
varying vec3 vN;
varying float vH;
varying vec3 vLocal;
void main() {
  vec3 n = normalize(vN);
  vec3 c = uC0;
  float a = uAlpha;
  if (uKind == ${SOLID}) {
    if (n.z < -0.7) {
      c = uC2;
    } else if (n.z < 0.7) {
      // A wall: the left tone where it faces screen-left, the right tone
      // where it faces screen-right. A curved wall splits at its nearest
      // line, one pixel soft; a flat one turning past the camera crosses over.
      float s = dot(n, uRight);
      float w = max(fwidth(s), 0.02);
      c = mix(uC1, uC2, smoothstep(-w, w, s));
      // Soft: walls deepen toward the ground.
      c *= 1.0 - 0.12 * uSoft * (1.0 - vH);
    }
  } else if (uKind == ${BODY}) {
    float l = dot(n, uLight);
    if (uSoft > 0.5) {
      c = mix(uC1, uC0, smoothstep(-0.5, 0.8, l));
      c += 0.08 * pow(max(dot(n, normalize(uLight + uBack)), 0.0), 18.0);
    } else {
      float w = max(fwidth(l), 0.004);
      c = mix(uC1, uC0, smoothstep(-w, w, l));
    }
  } else if (uKind == ${SHADOW}) {
    float r = length(vLocal.xy);
    // Dense at the middle, 55% of it at 0.55 of the radius, gone at the rim.
    a *= r < 0.55 ? mix(1.0, 0.55, r / 0.55) : 0.55 * max(1.0 - (r - 0.55) / 0.45, 0.0);
  }
  gl_FragColor = vec4(c, a);
}`;

// A segment as a screen-space ribbon: constant width in pixels, round ends
// where a line ends or turns sharply, dashes measured in pixels along it.
const LINE_VERTEX = /* glsl */ `
attribute vec3 iA;
attribute vec3 iB;
attribute vec4 iColor;
attribute vec4 iMisc;
uniform vec2 uRes;
uniform float uWidth;
uniform float uBias;
varying vec4 vColor;
varying vec2 vPos;
varying float vLen;
varying vec2 vDash;
void main() {
  vec4 a = projectionMatrix * modelViewMatrix * vec4(iA, 1.0);
  vec4 b = projectionMatrix * modelViewMatrix * vec4(iB, 1.0);
  vec2 pa = a.xy * 0.5 * uRes;
  vec2 pb = b.xy * 0.5 * uRes;
  vec2 d = pb - pa;
  float len = length(d);
  vec2 dir = len > 1e-4 ? d / len : vec2(1.0, 0.0);
  vec2 nrm = vec2(-dir.y, dir.x);
  float hw = uWidth * 0.5 + 1.0;
  float capA = mod(iMisc.w, 2.0);
  float capB = floor(iMisc.w * 0.5);
  float ext = position.x < 0.5 ? -hw * capA : hw * capB;
  vec2 p = mix(pa, pb, position.x) + dir * ext + nrm * position.y * hw;
  float along = position.x + (len > 1e-4 ? ext / len : 0.0);
  vPos = vec2(position.x * len + ext, position.y * hw);
  vLen = len;
  vColor = iColor;
  vDash = vec2(mix(iMisc.x, iMisc.y, along), iMisc.z);
  gl_Position = vec4(p / (0.5 * uRes), mix(a.z, b.z, position.x) - uBias, 1.0);
}`;

const LINE_FRAGMENT = /* glsl */ `
uniform float uWidth;
uniform float uDash;
varying vec4 vColor;
varying vec2 vPos;
varying float vLen;
varying vec2 vDash;
void main() {
  float dx = vPos.x - clamp(vPos.x, 0.0, vLen);
  if (vDash.y > 0.5) {
    // 2 on, 3 off, with round ends: the old stroke-dasharray. The distance
    // along the line to the nearest dash stands in for the distance to the
    // segment.
    float q = mod(vDash.x, 5.0 * uDash);
    if (q > 3.5 * uDash) q -= 5.0 * uDash;
    dx = max(max(-q, q - 2.0 * uDash), 0.0);
  }
  float alpha = clamp(uWidth * 0.5 + 0.5 - length(vec2(dx, vPos.y)), 0.0, 1.0);
  alpha *= vColor.a;
  if (alpha < 0.004) discard;
  gl_FragColor = vec4(vColor.rgb, alpha);
}`;

const STRIDE = 14;

/** All the lines of one pass in one instanced draw. */
class LineBatch {
  constructor(material, order, capacity = 2048) {
    this.material = material;
    this.order = order;
    this.capacity = 0;
    this.count = 0;
    this.data = new Float32Array(0);
    this.mesh = new Mesh(new BufferGeometry(), material);
    this.mesh.frustumCulled = false;
    this.mesh.renderOrder = order;
    this.mesh.matrixAutoUpdate = false;
    this._grow(capacity);
  }

  _grow(capacity) {
    const data = new Float32Array(capacity * STRIDE);
    data.set(this.data.subarray(0, this.count * STRIDE));
    this.data = data;
    this.capacity = capacity;
    // A buffer cannot grow in place: replace the geometry, free the old one.
    this.mesh.geometry.dispose();
    const g = new InstancedBufferGeometry();
    g.setAttribute("position", new Float32BufferAttribute([0, -1, 0, 1, -1, 0, 1, 1, 0, 0, 1, 0], 3));
    g.setIndex([0, 1, 2, 0, 2, 3]);
    this.buffer = new InstancedInterleavedBuffer(data, STRIDE, 1);
    this.buffer.setUsage(DynamicDrawUsage);
    g.setAttribute("iA", new InterleavedBufferAttribute(this.buffer, 3, 0));
    g.setAttribute("iB", new InterleavedBufferAttribute(this.buffer, 3, 3));
    g.setAttribute("iColor", new InterleavedBufferAttribute(this.buffer, 4, 6));
    g.setAttribute("iMisc", new InterleavedBufferAttribute(this.buffer, 4, 10));
    this.mesh.geometry = g;
  }

  begin() {
    this.count = 0;
  }

  /**
   * A polyline of flat `[x, y, z, …]` points.
   * @param {number[]} pts
   * @param {boolean} closed
   * @param {number[]} color rgb, 0..1
   * @param {number} alpha
   * @param {boolean} dashed
   * @param {number} flow dash periods the pattern has travelled
   * @param {{ right: number[], up: number[], k: number, dash: number }} screen the view's axes, pixels per world unit and pixels per dash unit: dashes are measured on screen
   */
  add(pts, closed, color, alpha, dashed, flow, screen) {
    const n = pts.length / 3;
    const segs = closed ? n : n - 1;
    if (segs < 1) return;
    if (this.count + segs > this.capacity) this._grow(Math.max(this.capacity * 2, this.count + segs));
    const data = this.data;
    // Unit directions, to tell smooth joints (butted, so a faded curve has
    // no beads) from corners (round, so they have no notch).
    const dirs = new Float32Array(segs * 3);
    const lens = new Float32Array(segs);
    for (let k = 0; k < segs; k++) {
      const [i, j] = [k * 3, ((k + 1) % n) * 3];
      const [dx, dy, dz] = [pts[j] - pts[i], pts[j + 1] - pts[i + 1], pts[j + 2] - pts[i + 2]];
      const l = Math.hypot(dx, dy, dz);
      lens[k] = l;
      const inv = l > 1e-9 ? 1 / l : 0;
      dirs[k * 3] = dx * inv;
      dirs[k * 3 + 1] = dy * inv;
      dirs[k * 3 + 2] = dz * inv;
      if (dashed) {
        const { right: r, up: u } = screen;
        lens[k] = Math.hypot(dx * r[0] + dy * r[1] + dz * r[2], dx * u[0] + dy * u[1] + dz * u[2]) * screen.k;
      }
    }
    const sharp = (a, b) =>
      dirs[a * 3] * dirs[b * 3] + dirs[a * 3 + 1] * dirs[b * 3 + 1] + dirs[a * 3 + 2] * dirs[b * 3 + 2] < 0.9;
    let travelled = -flow * 5 * screen.dash;
    for (let k = 0; k < segs; k++) {
      const [i, j] = [k * 3, ((k + 1) % n) * 3];
      const o = (this.count + k) * STRIDE;
      data[o] = pts[i];
      data[o + 1] = pts[i + 1];
      data[o + 2] = pts[i + 2];
      data[o + 3] = pts[j];
      data[o + 4] = pts[j + 1];
      data[o + 5] = pts[j + 2];
      data[o + 6] = color[0];
      data[o + 7] = color[1];
      data[o + 8] = color[2];
      data[o + 9] = alpha;
      data[o + 10] = travelled;
      travelled += lens[k];
      data[o + 11] = travelled;
      data[o + 12] = dashed ? 1 : 0;
      const capA = k > 0 || closed ? sharp((k + segs - 1) % segs, k) : true;
      const capB = k < segs - 1 || closed ? sharp(k, (k + 1) % segs) : true;
      data[o + 13] = (capA ? 1 : 0) + (capB ? 2 : 0);
    }
    this.count += segs;
  }

  end() {
    this.mesh.geometry.instanceCount = this.count;
    this.mesh.visible = this.count > 0;
    this.buffer.clearUpdateRanges();
    this.buffer.addUpdateRange(0, this.count * STRIDE);
    this.buffer.needsUpdate = true;
  }
}

/** World `[x, y, z]` to three's axes: y is up there, and the swap mirrors. */
const toThree = (v, p) => v.set(p[0], p[2], p[1]);

const rgb = (color, c) => color.setRGB(c[0], c[1], c[2], SRGBColorSpace);

export class SceneRenderer {
  /** @param {HTMLCanvasElement} canvas */
  constructor(canvas) {
    this.renderer = new WebGLRenderer({ canvas, antialias: true, alpha: false, powerPreference: "high-performance" });
    this.renderer.shadowMap.type = PCFShadowMap;
    this.renderer.shadowMap.enabled = false;
    this.scene = new Scene();
    // Shapes are written in world axes (z up, left-handed on screen). This
    // swap puts them in three's; three flips the winding for the mirror.
    this.root = new Group();
    this.root.matrixAutoUpdate = false;
    this.root.matrix.set(1, 0, 0, 0, 0, 0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 1);
    this.root.matrixWorldNeedsUpdate = true;
    this.scene.add(this.root);
    this.camera = new OrthographicCamera(-1, 1, 1, -1, 0.1, 10);
    this.camera.matrixAutoUpdate = false;
    this.geometry = new GeometryCache();
    this.slots = [];
    this.used = 0;
    this.size = new Vector2(1, 1);
    this.normal = new Matrix3();

    this.shared = {
      uRight: { value: new Vector3() },
      uBack: { value: new Vector3() },
      uLight: { value: new Vector3(...LIGHT) },
      uSoft: { value: 0 },
    };
    this.faceMaterial = new ShaderMaterial({
      vertexShader: FACE_VERTEX,
      fragmentShader: FACE_FRAGMENT,
      uniforms: {
        uC0: { value: new Vector3() },
        uC1: { value: new Vector3() },
        uC2: { value: new Vector3() },
        uAlpha: { value: 1 },
        uKind: { value: 0 },
        uNormalMat: { value: new Matrix3() },
        ...this.shared,
      },
    });
    // The depth of a fading solid, drawn before its color. Each rendering
    // uses its own shader here too, so both passes compute the same depth;
    // one more unit back, so the color pass never loses a tie.
    const depthOnly = (material) =>
      Object.assign(material, {
        colorWrite: false,
        transparent: true,
        polygonOffset: true,
        polygonOffsetFactor: 1.5,
        polygonOffsetUnits: 3,
      });
    this.depthOnly = {
      line: depthOnly(this.faceMaterial.clone()),
      lit: depthOnly(new MeshStandardMaterial()),
    };

    const lineUniforms = { uRes: { value: this.size }, uWidth: { value: LINE_WIDTH }, uDash: { value: 1 }, uBias: { value: 0 } };
    const lineMaterial = (transparent) =>
      new ShaderMaterial({
        vertexShader: LINE_VERTEX,
        fragmentShader: LINE_FRAGMENT,
        uniforms: lineUniforms,
        depthWrite: false,
        // The opaque pass still blends (the ribbons' soft edges) but must
        // sort with the opaque things.
        transparent,
        blending: CustomBlending,
        blendSrc: SrcAlphaFactor,
        blendDst: OneMinusSrcAlphaFactor,
        blendSrcAlpha: OneFactor,
        blendDstAlpha: OneMinusSrcAlphaFactor,
        side: DoubleSide,
      });
    this.lineUniforms = lineUniforms;
    this.lines = [new LineBatch(lineMaterial(false), 1e6), new LineBatch(lineMaterial(true), 1e6)];
    for (const batch of this.lines) this.root.add(batch.mesh);
    // The lines of flat things, in runs between one fill and the next.
    this.runs = [];
    this.runsUsed = 0;

    // The lit rendering's light and the ground its shadows fall on.
    this.sun = new DirectionalLight(0xffffff, 2.4);
    this.sun.castShadow = true;
    this.sun.shadow.mapSize.set(2048, 2048);
    this.sun.shadow.radius = 5;
    this.sun.shadow.bias = -0.0006;
    this.sun.shadow.normalBias = 0.6;
    this.sky = new HemisphereLight(0xffffff, 0xffffff, 1.1);
    this.ground = new Mesh(new PlaneGeometry(1, 1), new ShadowMaterial({ opacity: 0.2 }));
    this.ground.rotation.x = -Math.PI / 2;
    this.ground.receiveShadow = true;
    this.ground.renderOrder = -1;
    this.lit = new Group();
    this.lit.add(this.sun, this.sun.target, this.sky, this.ground);
    this.lit.visible = false;
    this.scene.add(this.lit);
  }

  /** Sizes the drawing buffer in device pixels. */
  setSize(width, height) {
    if (this.size.x === width && this.size.y === height) return;
    this.size.set(width, height);
    this.renderer.setSize(width, height, false);
  }

  _slot() {
    let slot = this.slots[this.used];
    if (!slot) {
      const mesh = new Mesh(this.geometry.box(), this.faceMaterial);
      mesh.matrixAutoUpdate = false;
      const face = this.faceMaterial.clone();
      // Per-frame values stay shared: one write reaches every mesh.
      Object.assign(face.uniforms, this.shared);
      face.polygonOffset = true;
      slot = { mesh, face, lit: null, pre: null };
      this.root.add(mesh);
      this.slots[this.used] = slot;
    }
    this.used++;
    return slot;
  }

  /** A batch for the flat lines pushed from `order` on, until the next fill. */
  _run(order, fading) {
    let batch = this.runs[this.runsUsed];
    if (!batch) {
      batch = new LineBatch(this.lines[0].material, 0, 64);
      this.root.add(batch.mesh);
      this.runs[this.runsUsed] = batch;
    }
    this.runsUsed++;
    batch.mesh.material = this.lines[fading ? 1 : 0].material;
    // After the fill pushed at `order`, before the next one.
    batch.mesh.renderOrder = 10 + order + 0.5;
    batch.begin();
    return batch;
  }

  /**
   * Puts a mesh in the frame.
   * @param {BufferGeometry} geometry
   * @param {number[]} m the mesh's axes and origin: `[xx,xy,xz, yx,yy,yz, zx,zy,zz, ox,oy,oz]`
   * @param {{ kind: number, tones: number[][], alpha: number, order: number, lit: number[] }} paint
   */
  _mesh(geometry, m, paint, mode) {
    const slot = this._slot();
    const mesh = slot.mesh;
    mesh.geometry = geometry;
    mesh.matrix.set(m[0], m[3], m[6], m[9], m[1], m[4], m[7], m[10], m[2], m[5], m[8], m[11], 0, 0, 0, 1);
    mesh.matrixWorldNeedsUpdate = true;
    mesh.visible = true;
    const flat = paint.kind === FLAT || paint.kind === SHADOW || paint.flat === true;
    const fading = paint.alpha < 0.999 || paint.kind === SHADOW;
    if (flat) this.filled = true;
    let material;
    if (mode === "lit" && paint.kind !== SHADOW) {
      material = slot.lit ??= new MeshStandardMaterial({ roughness: 0.85, metalness: 0, polygonOffset: true });
      rgb(material.color, paint.lit);
      material.opacity = paint.alpha;
      // The built-in shader compiles opaque and fading as two programs.
      if (material.transparent !== fading) material.needsUpdate = true;
    } else {
      material = slot.face;
      const u = material.uniforms;
      u.uC0.value.fromArray(paint.tones[0]);
      u.uC1.value.fromArray(paint.tones[1] ?? paint.tones[0]);
      u.uC2.value.fromArray(paint.tones[2] ?? paint.tones[1] ?? paint.tones[0]);
      u.uAlpha.value = paint.alpha;
      u.uKind.value = paint.kind;
      u.uNormalMat.value.getNormalMatrix(mesh.matrix);
    }
    mesh.material = material;
    material.transparent = fading;
    material.side = flat ? DoubleSide : FrontSide;
    // Faces sit a little behind their own outlines; flat fills sit between
    // the two and never write depth, so they layer in push order.
    material.polygonOffsetFactor = flat ? 0.75 : 1.5;
    material.polygonOffsetUnits = flat ? 1 : 2;
    material.depthWrite = !flat && !fading;
    material.depthFunc = LessEqualDepth;
    mesh.renderOrder = flat ? 10 + paint.order : fading ? 1 : 0;
    mesh.castShadow = !flat && paint.alpha > 0.5;
    mesh.receiveShadow = true;
    if (fading && !flat) {
      const pre = (slot.pre ??= this._twin());
      pre.material = this.depthOnly[material === slot.face ? "line" : "lit"];
      pre.geometry = geometry;
      pre.matrix.copy(mesh.matrix);
      pre.matrixWorldNeedsUpdate = true;
      pre.visible = true;
    } else if (slot.pre) {
      slot.pre.visible = false;
    }
  }

  _twin() {
    const pre = new Mesh(this.geometry.box(), this.depthOnly.line);
    pre.matrixAutoUpdate = false;
    pre.renderOrder = 0;
    this.root.add(pre);
    return pre;
  }

  /**
   * Draws a frame.
   * @param {object} f
   * @param {import("./prepare.js").Item[]} f.items
   * @param {ReturnType<import("./camera.js").makeView>} f.view
   * @param {{ a: number, b: number[] }} f.map screen units to CSS pixels
   * @param {number} f.scale device pixels per CSS pixel
   * @param {import("../palette.js").Palette} f.palette
   * @param {"line"|"lit"} f.mode
   * @param {{ min: number[], max: number[] }} f.box the world the scene fills
   * @param {number} f.lineWidth device pixels
   */
  draw({ items, view, map, scale, palette, mode, box, lineWidth }) {
    const lit = mode === "lit";
    const [width, height] = [this.size.x / scale, this.size.y / scale];
    this.used = 0;
    for (const batch of this.lines) batch.begin();
    this.shared.uRight.value.fromArray(view.right);
    this.shared.uBack.value.fromArray(view.back);
    this.shared.uSoft.value = palette.soft ? 1 : 0;

    // Dashes are sized by the line, as the old stroke was: they scale with
    // the picture, never with the camera.
    const dash = lineWidth / LINE_WIDTH;
    const screen = { right: view.right, up: view.up, k: SU * map.a * scale, dash };
    this.lineUniforms.uDash.value = dash;
    this.runsUsed = 0;
    const open = [null, null];
    for (const item of items) {
      this.filled = false;
      this._shape(item, palette, mode);
      // A fill ends the runs: lines pushed before it lie under it.
      if (this.filled) open[0] = open[1] = null;
      const fading = item.s._alpha < 0.999;
      const k = item.d.kind;
      const flat = k === "plate" || k === "disc" || k === "line" || k === "decal" || item.d.flat === true;
      const batch = flat ? (open[fading ? 1 : 0] ??= this._run(item.order, fading)) : this.lines[fading ? 1 : 0];
      // Lit: the shading carries a solid's form, so its edges settle back.
      const quiet = lit && (item.d.kind === "slab" || item.d.kind === "cylinder" || item.d.kind === "tube" || item.d.kind === "ellipsoid");
      outline(
        item.d,
        view,
        (pts, closed, side) => {
          const ink = inkFor(item, side);
          if (!ink) return;
          batch.add(pts, closed, stroke(palette, ink), item.s._alpha * (quiet ? 0.35 : 1), item.s._dashed, item.s._flow, screen);
        },
        item.group,
      );
    }
    for (let i = this.used; i < this.slots.length; i++) {
      this.slots[i].mesh.visible = false;
      if (this.slots[i].pre) this.slots[i].pre.visible = false;
    }
    for (const batch of this.lines) batch.end();
    this.runs.forEach((batch, i) => (i < this.runsUsed ? batch.end() : (batch.mesh.visible = false)));

    // The camera: the view's axes, far enough back to hold the scene, and a
    // frustum that lands every world point on its pixel.
    const center = box.min.map((v, i) => (v + box.max[i]) / 2);
    const radius = Math.max(Math.hypot(...box.max.map((v, i) => v - box.min[i])) / 2, 1) * 1.5 + 10;
    const dist = radius * 2;
    const cam = this.camera;
    const [r, u, k] = [view.right, view.up, view.back];
    const eye = view.pivot.map((v, i) => v + k[i] * dist);
    cam.matrix.set(r[0], u[0], k[0], eye[0], r[2], u[2], k[2], eye[2], r[1], u[1], k[1], eye[1], 0, 0, 0, 1);
    const pc = projRest(view.pivot);
    const a = map.a * SU;
    const [bx, by] = [map.a * pc[0] + map.b[0], map.a * pc[1] + map.b[1]];
    cam.left = -bx / a;
    cam.right = (width - bx) / a;
    cam.top = by / a;
    cam.bottom = (by - height) / a;
    // Depth covers the scene's sphere wherever the pivot sits in it.
    const depth = center.reduce((s, v, i) => s + (v - view.pivot[i]) * k[i], 0);
    cam.near = dist - depth - radius;
    cam.far = dist - depth + radius;
    cam.updateProjectionMatrix();
    cam.updateMatrixWorld(true);

    this.lineUniforms.uWidth.value = lineWidth;
    // A hair toward the viewer, so a line on a face never ties with it.
    this.lineUniforms.uBias.value = (2 * 0.02) / (cam.far - cam.near);

    this.renderer.setClearColor(rgb(_color, palette.ground), 1);
    this.lit.visible = lit;
    this.renderer.shadowMap.enabled = lit;
    if (lit) this._light(palette, center, radius, box);
    this.renderer.render(this.scene, cam);
  }

  _light(palette, center, radius, box) {
    const sun = this.sun;
    toThree(sun.target.position, center);
    toThree(sun.position, center.map((v, i) => v + LIGHT[i] * radius * 2));
    const cam = sun.shadow.camera;
    cam.left = cam.bottom = -radius;
    cam.right = cam.top = radius;
    cam.near = radius * 0.5;
    cam.far = radius * 3.5;
    cam.updateProjectionMatrix();
    // The page is the ground: shadows fall on it, a little under the scene
    // so its own floor never ties with it.
    toThree(this.ground.position, [center[0], center[1], box.min[2] - 0.05]);
    this.ground.scale.set(radius * 8, radius * 8, 1);
    this.ground.material.opacity = palette.dark ? 0.42 : 0.16;
    rgb(this.sky.color, mix([1, 1, 1], palette.ground, 0.75));
    rgb(this.sky.groundColor, mix(palette.ground, [0.5, 0.5, 0.5], 0.6));
    this.sky.intensity = palette.dark ? 1.5 : 1.25;
    this.sun.intensity = palette.dark ? 2.6 : 2.2;
  }

  /** The meshes of one shape. Lines are added by the caller. */
  _shape(item, palette, mode) {
    const { s, d } = item;
    const alpha = s._alpha;
    const order = item.order;
    const look = { color: s._color, accent: s._accent, dark: s._dark, mid: s._mid };
    const g = this.geometry;
    const litBase = mode === "lit" ? litColor(palette, look) : null;
    const flatPaint = (tone) => ({
      kind: FLAT,
      tones: [tone],
      alpha,
      order,
      lit: tone,
    });
    // Under the light an accent fill is the accent itself: the tones that
    // stand for shading in the line rendering would only wash it out.
    const filled = (name) =>
      typeof name !== "string"
        ? custom(palette, name.custom, 0)
        : mode === "lit" && name.startsWith("accent")
          ? litColor(palette, { accent: true })
          : fill(palette, name);
    switch (d.kind) {
      case "slab": {
        const [w, dp, h] = [d.hi[0] - d.lo[0], d.hi[1] - d.lo[1], d.hi[2] - d.lo[2]];
        const tones = solidTones(palette, look);
        if (d.flat) {
          // A box of no height is its top, lying on whatever is under it.
          this._mesh(g.roundedPlate(w, dp, d.r), [1, 0, 0, 0, 1, 0, 0, 0, 1, ...d.lo], { ...flatPaint(tones[0]), lit: litBase ?? tones[0] }, mode);
          return;
        }
        const paint = { kind: SOLID, tones, alpha, order, lit: litBase };
        if (d.r > 1e-3) this._mesh(g.roundedBox(w, dp, d.r), [1, 0, 0, 0, 1, 0, 0, 0, h, ...d.lo], paint, mode);
        else this._mesh(g.box(), [w, 0, 0, 0, dp, 0, 0, 0, h, ...d.lo], paint, mode);
        return;
      }
      case "cylinder": {
        const tones = solidTones(palette, look);
        const at = [d.c[0], d.c[1], d.z0];
        if (d.flat) {
          this._mesh(g.disc(), [d.r, 0, 0, 0, d.r, 0, 0, 0, 1, ...at], { ...flatPaint(tones[0]), lit: litBase ?? tones[0] }, mode);
          return;
        }
        this._mesh(g.cylinder(), [d.r, 0, 0, 0, d.r, 0, 0, 0, d.z1 - d.z0, ...at], { kind: SOLID, tones, alpha, order, lit: litBase }, mode);
        return;
      }
      case "tube": {
        const tones = solidTones(palette, look);
        const at = [d.c[0], d.c[1], d.z0];
        this._mesh(g.tube(d.inner / d.r), [d.r, 0, 0, 0, d.r, 0, 0, 0, d.z1 - d.z0, ...at], { kind: SOLID, tones, alpha, order, lit: litBase }, mode);
        // The hollow's floor, lying on what the tube stands on.
        if (d.inner > 0) {
          this._mesh(g.disc(), [d.inner, 0, 0, 0, d.inner, 0, 0, 0, 1, ...at], flatPaint(fill(palette, "recess")), mode);
        }
        return;
      }
      case "plate": {
        if (!s._fill && !s._accent) return;
        const tone = filled(s._fill ?? "accent_top");
        const p = plane(d.face);
        const o = [0, 1, 2].map((i) => p.origin[i] + d.rect[0] * p.e1[i] + d.rect[1] * p.e2[i]);
        this._mesh(g.roundedPlate(d.rect[2] - d.rect[0], d.rect[3] - d.rect[1], d.r), [...p.e1, ...p.e2, ...p.n, ...o], flatPaint(tone), mode);
        return;
      }
      case "disc": {
        if (!s._fill && !s._accent) return;
        const tone = filled(s._fill ?? "accent");
        const p = plane(d.face);
        const o = [0, 1, 2].map((i) => p.origin[i] + d.c[0] * p.e1[i] + d.c[1] * p.e2[i]);
        this._mesh(g.disc(), [...p.e1.map((v) => v * d.r), ...p.e2.map((v) => v * d.r), ...p.n, ...o], flatPaint(tone), mode);
        return;
      }
      case "ellipsoid": {
        const tones = bodyTones(palette, look);
        this._mesh(g.sphere(), [...d.axes[0], ...d.axes[1], ...d.axes[2], ...d.c], { kind: BODY, tones, alpha, order, lit: litBase }, mode);
        return;
      }
      case "decal": {
        const tone = s._fill
          ? filled(s._fill)
          : s._color
            ? custom(palette, s._color, 0)
            : fill(palette, s._accent ? "accent" : s._dark ? "dark_top" : s._mid ? "mid_top" : "top");
        const m = [...d.axes[0], ...d.axes[1], ...d.axes[2], ...d.c];
        // Soft: the patch takes the body's light, so it reads as painted on.
        const paint = palette.soft
          ? { kind: BODY, flat: true, tones: [tone, mix(tone, palette.dark ? palette.ground : [0, 0, 0], 0.78)], alpha, order, lit: tone }
          : flatPaint(tone);
        this._mesh(g.decal(d.dir, d.rect, d.r), m, paint, mode);
        return;
      }
      case "shadow": {
        // Only the soft style draws contact shadows; the lit rendering casts real ones.
        if (!palette.soft || mode === "lit") return;
        this._mesh(g.disc(), [d.r[0], 0, 0, 0, d.r[1], 0, 0, 0, 1, d.c[0], d.c[1], d.c[2]], { kind: SHADOW, tones: [[0, 0, 0]], alpha: d.alpha * alpha, order, lit: [0, 0, 0] }, mode);
        return;
      }
      default:
    }
  }

  dispose() {
    this.geometry.dispose();
    this.renderer.dispose();
  }
}

const _color = new Color();

/** A solid's surface color under the light. */
function litColor(palette, look) {
  if (look.color) return look.color;
  if (look.accent) return mix(palette.accent, palette.ground, palette.dark ? 0.9 : 0.85);
  if (look.dark) return mix(palette.ink, palette.ground, palette.dark ? 0.08 : 0.8);
  if (look.mid) return mix(palette.ink, palette.ground, palette.dark ? 0.5 : 0.3);
  return mix(palette.ink, palette.ground, palette.dark ? 0.34 : 0.02);
}
