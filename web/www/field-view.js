// Colours a section's values for the screen: on the GPU (WebGL2) where there is one, at the
// screen's full resolution, or else on the page's own thread through its WebAssembly
// (config.js's colourSection: the solver's own colouring). Either way the colours are the
// solver's: the signed square root of value / clip, through the colour map's 256 colours, the
// model's shade under it as a change of lightness that fades as the wavefield grows
// (image.rs's `Map::over`), values interpolated bilinearly between the nodes as `upsample`
// does. So a change of gain or colour map recolours what the page holds, asking the solver for
// nothing, and so does the replay. In 3D (GlBox), the same colouring on three slices in a box
// the page turns (box.js), drawn with depth so each hides what is behind it, and the particle
// speed |v| in the volume, marched through ray by ray in front of the slices.

import { colourModel, colourSection, colourMaps, lut } from "./config.js";
import { edges, sliceCorners, toWorld } from "./box.js";

const VERTEX = `#version 300 es
in vec2 corner;
out vec2 uv;
void main() {
  // uv from (0, 0) at the top left to (1, 1) at the bottom right.
  uv = corner;
  gl_Position = vec4(corner.x * 2.0 - 1.0, 1.0 - corner.y * 2.0, 0.0, 1.0);
}`;

// Each pixel's value and shade, bilinear between the four nodes around it (texelFetch: float
// textures needn't be filterable), then image.rs's colouring, rounded as Rust rounds it, so
// the colour of a node is the solver's to the unit.
const FRAGMENT = `#version 300 es
precision highp float;
precision highp int;
uniform highp sampler2D values;
uniform highp sampler2D shade;
uniform highp sampler2D lut;
uniform vec2 size;
uniform float clip;
uniform float centre;
uniform float underlay;
uniform bool sqrtScale;
in vec2 uv;
out vec4 colour;

float bilinear(highp sampler2D t, vec2 p) {
  vec2 last = size - 1.0;
  p = clamp(p, vec2(0.0), last);
  vec2 c0 = min(floor(p), max(last - 1.0, vec2(0.0)));
  vec2 c1 = min(c0 + 1.0, last);
  vec2 f = p - c0;
  ivec2 a = ivec2(c0);
  ivec2 b = ivec2(c1);
  float top = texelFetch(t, a, 0).r * (1.0 - f.x) + texelFetch(t, ivec2(b.x, a.y), 0).r * f.x;
  float bottom = texelFetch(t, ivec2(a.x, b.y), 0).r * (1.0 - f.x) + texelFetch(t, b, 0).r * f.x;
  return top * (1.0 - f.y) + bottom * f.y;
}

void main() {
  vec2 p = uv * (size - 1.0);
  // A wavefield's centre is 0, a model's its range's middle (model-view.js).
  float c = (bilinear(values, p) - centre) / clip;
  if (sqrtScale) c = sign(c) * sqrt(abs(c));
  if (isnan(c)) c = 0.0;
  c = clamp(c, -1.0, 1.0);
  int i = int(floor((c + 1.0) * 127.5 + 0.5));
  vec3 rgb = texelFetch(lut, ivec2(i, 0), 0).rgb * 255.0;
  float lift = underlay * 255.0 * (1.0 - bilinear(shade, p)) * (1.0 - abs(c));
  colour = vec4(clamp(floor(rgb + lift + 0.5), 0.0, 255.0) / 255.0, 1.0);
}`;

// A slice of the box: each corner's place in the world, and its texture place, which the
// fragment shader above takes as `uv`, as it takes a section's. Parallel projection: across
// the screen and up it, metres times `frame.xy` from the box's centre at `frame.zw`; depth
// from the viewer, within the box's reach.
const VERTEX_BOX = `#version 300 es
in vec3 position;
in vec2 corner;
uniform vec3 right;
uniform vec3 up;
uniform vec3 toward;
uniform vec4 frame;
uniform float reach;
out vec2 uv;
void main() {
  uv = corner;
  gl_Position = vec4(dot(position, right) * frame.x + frame.z, dot(position, up) * frame.y + frame.w,
    -dot(position, toward) / (reach * 1.01), 1.0);
}`;

const FRAGMENT_LINE = `#version 300 es
precision mediump float;
uniform vec4 ink;
in vec2 uv;
out vec4 colour;
void main() {
  colour = ink;
}`;

// The volume: a rectangle over the whole canvas, each pixel's ray through the box marched
// front to back (a parallel projection's rays all go along -toward), through a 3D texture of
// |v| as bytes on a square-root scale (view::Volume), each step's colour from the colour map's
// upper half and its opacity growing as (|v| / clip)², so slow speeds are nearly clear. A ray
// stops at the first slice it meets, so the slices hide what is behind them; the result is
// premultiplied, blended over the slices.
const VERTEX_VOLUME = `#version 300 es
in vec2 corner;
out vec2 place;
void main() {
  place = corner * 2.0 - 1.0;
  gl_Position = vec4(place, 0.0, 1.0);
}`;

const FRAGMENT_VOLUME = `#version 300 es
precision highp float;
precision highp sampler3D;
uniform highp sampler3D speed;
uniform highp sampler2D lut;
uniform vec3 right;
uniform vec3 up;
uniform vec3 toward;
uniform vec4 frame;
uniform float reach;
uniform vec3 halves;
uniform vec3 texScale;
uniform vec3 texOffset;
uniform vec3 cuts;
uniform bool stopAtSlices;
uniform float lift;
uniform float density;
uniform float stepLength;
in vec2 place;
out vec4 colour;

float away(float d) {
  return abs(d) < 1e-6 ? (d < 0.0 ? -1e-6 : 1e-6) : d;
}

void main() {
  vec3 origin = right * ((place.x - frame.z) / frame.x) + up * ((place.y - frame.w) / frame.y) + toward * reach * 1.01;
  vec3 d = -toward;
  d = vec3(away(d.x), away(d.y), away(d.z));
  vec3 t0 = (-halves - origin) / d;
  vec3 t1 = (halves - origin) / d;
  vec3 lo = min(t0, t1);
  vec3 hi = max(t0, t1);
  float enter = max(max(lo.x, lo.y), lo.z);
  float leave = min(min(hi.x, hi.y), hi.z);
  if (leave <= enter) discard;
  if (stopAtSlices) {
    vec3 t = (cuts - origin) / d;
    for (int a = 0; a < 3; a++) {
      if (t[a] > enter) leave = min(leave, t[a]);
    }
  }
  vec3 sum = vec3(0.0);
  float alpha = 0.0;
  for (int i = 0; i < 1024; i++) {
    float t = enter + (float(i) + 0.5) * stepLength;
    if (t >= leave || alpha > 0.99) break;
    vec3 p = origin + d * t;
    float c = min(1.0, texture(speed, vec3(p.x, p.z, p.y) * texScale + texOffset).r * lift);
    float a = 1.0 - exp(-density * c * c * c * c * min(stepLength, leave - t + 0.5 * stepLength));
    vec3 rgb = texelFetch(lut, ivec2(int(floor((c + 1.0) * 127.5 + 0.5)), 0), 0).rgb;
    sum += (1.0 - alpha) * a * rgb;
    alpha += (1.0 - alpha) * a;
  }
  if (alpha <= 0.0) discard;
  colour = vec4(sum, alpha);
}`;

/// The volume's opacity: |v| at its clip all along this share of the box's longest side lets
/// through e^-2 of what is behind it; the opacity per length goes as (|v| / clip)², so a
/// wavefront shows and what trails it, weaker, stays nearly clear.
const OPAQUE_ACROSS = 1 / 3;

/// A linked program of `vertex` and `fragment` shaders, its `attributes` at their index.
function link(gl, vertex, fragment, attributes = []) {
  const program = gl.createProgram();
  attributes.forEach((name, i) => gl.bindAttribLocation(program, i, name));
  for (const [kind, source] of [
    [gl.VERTEX_SHADER, vertex],
    [gl.FRAGMENT_SHADER, fragment],
  ]) {
    const shader = gl.createShader(kind);
    gl.shaderSource(shader, source);
    gl.compileShader(shader);
    if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) throw new Error(`a shader didn't compile: ${gl.getShaderInfoLog(shader)}`);
    gl.attachShader(program, shader);
  }
  gl.linkProgram(program);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) throw new Error(`the shaders didn't link: ${gl.getProgramInfoLog(program)}`);
  return program;
}

/// The colour maps' underlays, by name (colourMaps()).
let underlays = null;
const underlayOf = (map) => (underlays ??= new Map(colourMaps().map((m) => [m.name, m.underlay]))).get(map) ?? 0;

/// A shade of 1 everywhere: no model under the values (one not yet sent).
const plain = (n) => new Float32Array(n).fill(1);

/// Draws on the GPU: one WebGL2 context, on a canvas of its own off the page, whatever it
/// draws for; the page copies its picture onto the canvas it shows, under the axes.
export class GlRenderer {
  constructor() {
    this.canvas = document.createElement("canvas");
    const gl = this.canvas.getContext("webgl2", {
      alpha: false,
      antialias: false,
      depth: false,
      stencil: false,
      premultipliedAlpha: false,
      preserveDrawingBuffer: true,
    });
    if (!gl) throw new Error("no WebGL2");
    this.gl = gl;
    this.lost = false;
    this.canvas.addEventListener("webglcontextlost", (e) => {
      e.preventDefault();
      this.lost = true;
    });
    const program = link(gl, VERTEX, FRAGMENT);
    gl.useProgram(program);
    this.program = program;
    this.uniform = Object.fromEntries(
      ["values", "shade", "lut", "size", "clip", "centre", "underlay", "sqrtScale"].map((n) => [n, gl.getUniformLocation(program, n)]),
    );
    const vao = gl.createVertexArray();
    gl.bindVertexArray(vao);
    const buffer = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, buffer);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([0, 0, 1, 0, 0, 1, 1, 1]), gl.STATIC_DRAW);
    const corner = gl.getAttribLocation(program, "corner");
    gl.enableVertexAttribArray(corner);
    gl.vertexAttribPointer(corner, 2, gl.FLOAT, false, 0, 0);
    this.textures = {};
    for (const [unit, name] of ["values", "shade", "lut"].entries()) {
      const t = gl.createTexture();
      gl.activeTexture(gl.TEXTURE0 + unit);
      gl.bindTexture(gl.TEXTURE_2D, t);
      for (const p of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D, p, gl.NEAREST);
      for (const p of [gl.TEXTURE_WRAP_S, gl.TEXTURE_WRAP_T]) gl.texParameteri(gl.TEXTURE_2D, p, gl.CLAMP_TO_EDGE);
      gl.uniform1i(this.uniform[name], unit);
      this.textures[name] = t;
    }
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
    this.maxSize = gl.getParameter(gl.MAX_TEXTURE_SIZE);
    // What the shade and colour map textures hold, so they are sent once.
    this.shadeOf = null;
    this.lutOf = null;
  }

  get kind() {
    return "webgl2";
  }

  /// A float texture of `values`, width × height, in texture unit `unit`.
  upload(unit, name, values, width, height) {
    const gl = this.gl;
    gl.activeTexture(gl.TEXTURE0 + unit);
    gl.bindTexture(gl.TEXTURE_2D, this.textures[name]);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.R32F, width, height, 0, gl.RED, gl.FLOAT, values);
  }

  /// `picture` ({values, width, height, shade?, clip, centre?, map, scale}) at `pixels`
  /// [width, height] device pixels: this renderer's canvas, to copy from at once. A model
  /// (model-view.js's modelPicture) has map "model", its range's middle as `centre`.
  draw(picture, [pw, ph]) {
    const { values, width, height, clip, map } = picture;
    if (this.lost || this.gl.isContextLost()) throw new Error("the WebGL2 context was lost");
    if (width > this.maxSize || height > this.maxSize) throw new Error(`a section of ${width} × ${height} is larger than a texture may be here`);
    const gl = this.gl;
    if (this.canvas.width !== pw || this.canvas.height !== ph) [this.canvas.width, this.canvas.height] = [pw, ph];
    gl.viewport(0, 0, pw, ph);
    this.upload(0, "values", values, width, height);
    const shade = picture.shade ?? null;
    if (this.shadeOf?.shade !== shade || this.shadeOf?.width !== width || this.shadeOf?.height !== height) {
      this.upload(1, "shade", shade ?? plain(width * height), width, height);
      this.shadeOf = { shade, width, height };
    }
    if (this.lutOf !== map) {
      gl.activeTexture(gl.TEXTURE2);
      gl.bindTexture(gl.TEXTURE_2D, this.textures.lut);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, 256, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, lut(map));
      this.lutOf = map;
    }
    gl.uniform2f(this.uniform.size, width, height);
    gl.uniform1f(this.uniform.clip, clip > 0 ? clip : 1);
    gl.uniform1f(this.uniform.centre, picture.centre ?? 0);
    gl.uniform1f(this.uniform.underlay, picture.shade ? underlayOf(map) : 0);
    gl.uniform1i(this.uniform.sqrtScale, picture.scale === "linear" ? 0 : 1);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
    return this.canvas;
  }
}

/// The slices' texture units: each slice's values and shade, then the colour map's.
const SLICES = ["yz", "xz", "xy"];

/// Draws a 3D view on the GPU: the three slices, coloured as a section is, in a box turned as
/// box.js's projection says, |v| in the volume in front of them (or alone), its edges and the
/// slices' outlines over them; on a canvas of its own (with a depth buffer, and clear where
/// there is no box), the size of the picture's canvas, for the page to copy under its axes.
/// Each slice's values and the volume go to the GPU only when they change, so turning the box
/// sends nothing.
export class GlBox {
  constructor() {
    this.canvas = document.createElement("canvas");
    const gl = this.canvas.getContext("webgl2", { alpha: true, antialias: true, depth: true, stencil: false, preserveDrawingBuffer: true });
    if (!gl) throw new Error("no WebGL2");
    this.gl = gl;
    this.lost = false;
    this.canvas.addEventListener("webglcontextlost", (e) => {
      e.preventDefault();
      this.lost = true;
    });
    // Both programs take a corner's place and texture place at the same attributes.
    this.slices = link(gl, VERTEX_BOX, FRAGMENT, ["position", "corner"]);
    this.lines = link(gl, VERTEX_BOX, FRAGMENT_LINE, ["position", "corner"]);
    this.volume = link(gl, VERTEX_VOLUME, FRAGMENT_VOLUME, ["corner"]);
    const names = [
      ...["values", "shade", "lut", "size", "clip", "centre", "underlay", "sqrtScale", "right", "up", "toward", "frame", "reach", "ink"],
      ...["speed", "halves", "texScale", "texOffset", "cuts", "stopAtSlices", "lift", "density", "stepLength"],
    ];
    this.uniform = new Map(
      [this.slices, this.lines, this.volume].map((p) => [p, Object.fromEntries(names.map((n) => [n, gl.getUniformLocation(p, n)]))]),
    );
    // The volume's rectangle over the canvas, in a vertex array of its own.
    this.quad = gl.createVertexArray();
    gl.bindVertexArray(this.quad);
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([0, 0, 1, 0, 0, 1, 1, 1]), gl.STATIC_DRAW);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
    this.vao = gl.createVertexArray();
    gl.bindVertexArray(this.vao);
    this.buffer = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buffer);
    gl.enableVertexAttribArray(0);
    gl.enableVertexAttribArray(1);
    gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 20, 0);
    gl.vertexAttribPointer(1, 2, gl.FLOAT, false, 20, 12);
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
    const texture = () => {
      const t = gl.createTexture();
      gl.bindTexture(gl.TEXTURE_2D, t);
      for (const p of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D, p, gl.NEAREST);
      for (const p of [gl.TEXTURE_WRAP_S, gl.TEXTURE_WRAP_T]) gl.texParameteri(gl.TEXTURE_2D, p, gl.CLAMP_TO_EDGE);
      return t;
    };
    this.textures = Object.fromEntries(SLICES.map((name) => [name, { values: texture(), shade: texture(), valuesOf: null, shadeOf: null }]));
    this.lut = texture();
    this.lutOf = null;
    this.maxSize = gl.getParameter(gl.MAX_TEXTURE_SIZE);
    // |v| in the volume, a byte a block, filtered between them.
    this.speed = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_3D, this.speed);
    for (const p of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_3D, p, gl.LINEAR);
    for (const p of [gl.TEXTURE_WRAP_S, gl.TEXTURE_WRAP_T, gl.TEXTURE_WRAP_R]) gl.texParameteri(gl.TEXTURE_3D, p, gl.CLAMP_TO_EDGE);
    this.speedOf = null;
    this.max3d = gl.getParameter(gl.MAX_3D_TEXTURE_SIZE);
  }

  get kind() {
    return "webgl2";
  }

  /// Sends `values` (width × height) to `texture` unless it holds them already.
  upload(slot, which, values, width, height) {
    const gl = this.gl;
    const of = `${which}Of`;
    const held = slot[of];
    gl.bindTexture(gl.TEXTURE_2D, slot[which]);
    if (held?.values === values && held.width === width && held.height === height) return;
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.R32F, width, height, 0, gl.RED, gl.FLOAT, values);
    slot[of] = { values, width, height };
  }

  /// The view `scene` at `pixels` [width, height] device pixels: {project (box.js's projection,
  /// in the canvas's CSS pixels), dpr, at (grid metres the slices go through), slices {yz, xz,
  /// xy: {values, width, height, shade?}} or null, clip, centre? (a model's, as a section's),
  /// volume (protocol.js's Volume with the grid's `spacing` and its `clip` at the page's gain)
  /// or null, map, scale, ink and outline ([r, g, b, a], 0 to 1: the box's edges and the
  /// slices'), and lines ([[p, q], …] in grid metres, the interfaces on the slices) drawn in
  /// `lineInk`}. This renderer's canvas, to copy from at once.
  draw(scene, [pw, ph]) {
    if (this.lost || this.gl.isContextLost()) throw new Error("the WebGL2 context was lost");
    const gl = this.gl;
    const { project, dpr, at, clip, map, volume } = scene;
    const { extents } = project;
    for (const name of scene.slices ? SLICES : []) {
      const { width, height } = scene.slices[name];
      if (width > this.maxSize || height > this.maxSize) throw new Error(`a slice of ${width} × ${height} is larger than a texture may be here`);
    }
    if (volume && Math.max(volume.width, volume.height, volume.depth) > this.max3d) {
      throw new Error(`a volume of ${volume.width} × ${volume.height} × ${volume.depth} is larger than a 3D texture may be here`);
    }
    if (this.canvas.width !== pw || this.canvas.height !== ph) [this.canvas.width, this.canvas.height] = [pw, ph];
    gl.viewport(0, 0, pw, ph);
    gl.clearColor(0, 0, 0, 0);
    gl.clearDepth(1);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    gl.enable(gl.DEPTH_TEST);
    gl.depthFunc(gl.LEQUAL);
    const s = project.scale * dpr;
    const frame = [(2 * s) / pw, (2 * s) / ph, (2 * dpr * project.centre[0]) / pw - 1, 1 - (2 * dpr * project.centre[1]) / ph];
    const camera = (program) => {
      const u = this.uniform.get(program);
      gl.useProgram(program);
      gl.uniform3fv(u.right, project.right);
      gl.uniform3fv(u.up, project.up);
      gl.uniform3fv(u.toward, project.toward);
      gl.uniform4fv(u.frame, frame);
      gl.uniform1f(u.reach, project.reach);
      return u;
    };
    gl.bindVertexArray(this.vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buffer);

    gl.activeTexture(gl.TEXTURE2);
    gl.bindTexture(gl.TEXTURE_2D, this.lut);
    if (this.lutOf !== map) {
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, 256, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, lut(map));
      this.lutOf = map;
    }
    const corners = sliceCorners(at, extents);
    if (scene.slices) this.drawSlices(scene, camera, corners);
    if (volume) this.drawVolume(scene, camera);
    gl.bindVertexArray(this.vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buffer);

    // The box's edges, then each slice's outline.
    const l = camera(this.lines);
    const segments = (list, colour) => {
      gl.uniform4fv(l.ink, colour);
      const vertices = list.flatMap(([p, q]) => [...toWorld(p, extents), 0, 0, ...toWorld(q, extents), 0, 0]);
      gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(vertices), gl.STREAM_DRAW);
      gl.drawArrays(gl.LINES, 0, vertices.length / 5);
    };
    segments(
      edges(extents).map((e) => e.ends),
      scene.ink,
    );
    // Over the slices they lie on, hidden by those in front (the slices are pushed back).
    if (scene.slices && scene.lines?.length) segments(scene.lines, scene.lineInk ?? scene.outline);
    if (scene.slices) {
      segments(
        SLICES.flatMap((name) => {
          const [a, b, c, d] = corners[name];
          return [
            [a, b],
            [b, d],
            [d, c],
            [c, a],
          ];
        }),
        scene.outline,
      );
    }
    gl.disable(gl.DEPTH_TEST);
    return this.canvas;
  }

  /// The three slices of `scene`, through `corners` (box.js's sliceCorners), the camera's
  /// uniforms set by `camera(program)`.
  drawSlices(scene, camera, corners) {
    const gl = this.gl;
    const { extents } = scene.project;
    const { clip, map } = scene;
    // The slices, pushed a little away so that their outlines, at the same depth, show.
    const u = camera(this.slices);
    gl.uniform1i(u.values, 0);
    gl.uniform1i(u.shade, 1);
    gl.uniform1i(u.lut, 2);
    gl.uniform1f(u.clip, clip > 0 ? clip : 1);
    gl.uniform1f(u.centre, scene.centre ?? 0);
    gl.uniform1i(u.sqrtScale, scene.scale === "linear" ? 0 : 1);
    gl.enable(gl.POLYGON_OFFSET_FILL);
    gl.polygonOffset(1, 1);
    for (const name of SLICES) {
      const slice = scene.slices[name];
      const slot = this.textures[name];
      gl.activeTexture(gl.TEXTURE0);
      this.upload(slot, "values", slice.values, slice.width, slice.height);
      gl.activeTexture(gl.TEXTURE1);
      this.upload(slot, "shade", slice.shade ?? plain(slice.width * slice.height), slice.width, slice.height);
      if (!slice.shade) slot.shadeOf = null;
      gl.uniform2f(u.size, slice.width, slice.height);
      gl.uniform1f(u.underlay, slice.shade ? underlayOf(map) : 0);
      const uv = [
        [0, 0],
        [1, 0],
        [0, 1],
        [1, 1],
      ];
      const vertices = corners[name].flatMap((p, i) => [...toWorld(p, extents), ...uv[i]]);
      gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(vertices), gl.STREAM_DRAW);
      gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
    }
    gl.disable(gl.POLYGON_OFFSET_FILL);
  }

  /// |v| in the volume of `scene`, blended over what is drawn, each ray stopping at the first
  /// slice it meets when the scene has slices.
  drawVolume(scene, camera) {
    const gl = this.gl;
    const { project, at, volume } = scene;
    const [ex, ey, ez] = project.extents;
    const { width, height, depth, stride, spacing, values, max } = volume;
    gl.activeTexture(gl.TEXTURE3);
    gl.bindTexture(gl.TEXTURE_3D, this.speed);
    const held = this.speedOf;
    if (held?.values !== values || held.width !== width || held.height !== height || held.depth !== depth) {
      gl.texImage3D(gl.TEXTURE_3D, 0, gl.R8, width, height, depth, 0, gl.RED, gl.UNSIGNED_BYTE, values);
      this.speedOf = { values, width, height, depth };
    }
    const u = camera(this.volume);
    gl.uniform1i(u.speed, 3);
    gl.uniform1i(u.lut, 2);
    gl.uniform3f(u.halves, ex / 2, ez / 2, ey / 2);
    // A node at grid metres x is at (x / dx + 1/2) / stride blocks along its axis, which the
    // texture spans from 0 to `width`; the world's axes are x, -z and -y (box.js's toWorld),
    // and the shader hands them over in the texture's order, x, y, z.
    const scale = [width, height, depth].map((n, a) => 1 / (spacing[a] * stride * n));
    const offset = [width, height, depth].map((n, a) => (0.5 + [ex, ey, ez][a] / 2 / spacing[a]) / (stride * n));
    gl.uniform3f(u.texScale, scale[0], -scale[1], -scale[2]);
    gl.uniform3fv(u.texOffset, offset);
    const [wx, wy, wz] = toWorld(at, project.extents);
    gl.uniform3f(u.cuts, wx, wy, wz);
    gl.uniform1i(u.stopAtSlices, scene.slices ? 1 : 0);
    // A byte b is √(|v| / max) · 255, the colour √(|v| / clip): b / 255 times √(max / clip).
    gl.uniform1f(u.lift, volume.clip > 0 && max > 0 ? Math.sqrt(max / volume.clip) : 0);
    gl.uniform1f(u.density, 2 / (OPAQUE_ACROSS * Math.max(ex, ey, ez, 1e-9)));
    // A step of about a block: what a block holds, filtered between them.
    gl.uniform1f(u.stepLength, 0.8 * stride * Math.min(...spacing));
    gl.disable(gl.DEPTH_TEST);
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
    gl.bindVertexArray(this.quad);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
    gl.disable(gl.BLEND);
    gl.enable(gl.DEPTH_TEST);
  }
}

/// Draws on the page's own thread, through its WebAssembly: the solver's pictures, scaled up
/// to about 600 pixels along their longer side (`view::colour_section`), which the page draws
/// smoothed. For a browser without WebGL2, or `?gl=0`.
export class CpuRenderer {
  constructor() {
    this.canvas = document.createElement("canvas");
  }

  get kind() {
    return "cpu";
  }

  draw(picture) {
    const { values, width, height, clip, map } = picture;
    const centre = picture.centre ?? 0;
    const frame =
      map === "model"
        ? colourModel(values, width, height, centre - clip, centre + clip)
        : colourSection(values, width, height, picture.shade ?? null, clip, map);
    const [w, h] = [frame.width, frame.height];
    const rgba = new Uint8ClampedArray(frame.rgba.buffer, frame.rgba.byteOffset, frame.rgba.length);
    if (this.canvas.width !== w || this.canvas.height !== h) [this.canvas.width, this.canvas.height] = [w, h];
    this.canvas.getContext("2d").putImageData(new ImageData(rgba, w, h), 0, 0);
    return this.canvas;
  }
}

/// The renderer to draw sections with: WebGL2 unless `gl` is false or the browser hasn't got
/// it, which falls back to the CPU; and the CPU from then on if the GPU's draw ever fails (a
/// lost context, a section larger than a texture), saying why once on the console. The 3D
/// view's box is the GPU's alone: `boxes` says whether it can be drawn here.
export function renderer({ gl = true } = {}) {
  let gpu = null;
  if (gl) {
    try {
      gpu = new GlRenderer();
    } catch (e) {
      console.info(`Colouring sections without WebGL2 (${e.message})`);
    }
  }
  let cpu = null;
  const fallback = () => (cpu ??= new CpuRenderer());
  let box = null;
  let boxes = Boolean(gpu);
  return {
    get kind() {
      return gpu ? gpu.kind : "cpu";
    },
    get boxes() {
      return boxes;
    },
    /// `picture` at `pixels` [width, height] device pixels, as a canvas to copy from at once,
    /// and whether to smooth it when it is copied (the CPU's is smaller than the screen).
    draw(picture, pixels) {
      if (gpu) {
        try {
          return { image: gpu.draw(picture, pixels), smooth: false };
        } catch (e) {
          console.info(`Colouring sections without WebGL2 from now on (${e.message})`);
          gpu = null;
        }
      }
      return { image: fallback().draw(picture), smooth: true };
    },
    /// A 3D view (GlBox's draw) at `pixels`, as a canvas to copy from at once; throws where it
    /// can't be drawn, and from then on `boxes` is false.
    box(scene, pixels) {
      if (!boxes) throw new Error("the 3D view needs WebGL2");
      try {
        box ??= new GlBox();
        return box.draw(scene, pixels);
      } catch (e) {
        console.info(`No 3D view from now on (${e.message})`);
        boxes = false;
        throw e;
      }
    },
  };
}
