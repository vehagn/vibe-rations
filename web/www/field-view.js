// Colours a section's values for the screen: on the GPU (WebGL2) where there is one, at the
// screen's full resolution, or else on the page's own thread through its WebAssembly
// (config.js's colourSection: the solver's own colouring). Either way the colours are the
// solver's: the signed square root of value / clip, through the colour map's 256 colours, the
// model's shade under it as a change of lightness that fades as the wavefield grows
// (image.rs's `Map::over`), values interpolated bilinearly between the nodes as `upsample`
// does. So a change of gain or colour map recolours what the page holds, asking the solver for
// nothing, and so does the replay.

import { colourSection, colourMaps, lut } from "./config.js";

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
  float c = bilinear(values, p) / clip;
  if (sqrtScale) c = sign(c) * sqrt(abs(c));
  if (isnan(c)) c = 0.0;
  c = clamp(c, -1.0, 1.0);
  int i = int(floor((c + 1.0) * 127.5 + 0.5));
  vec3 rgb = texelFetch(lut, ivec2(i, 0), 0).rgb * 255.0;
  float lift = underlay * 255.0 * (1.0 - bilinear(shade, p)) * (1.0 - abs(c));
  colour = vec4(clamp(floor(rgb + lift + 0.5), 0.0, 255.0) / 255.0, 1.0);
}`;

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
    const program = gl.createProgram();
    for (const [kind, source] of [
      [gl.VERTEX_SHADER, VERTEX],
      [gl.FRAGMENT_SHADER, FRAGMENT],
    ]) {
      const shader = gl.createShader(kind);
      gl.shaderSource(shader, source);
      gl.compileShader(shader);
      if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) throw new Error(`a shader didn't compile: ${gl.getShaderInfoLog(shader)}`);
      gl.attachShader(program, shader);
    }
    gl.linkProgram(program);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) throw new Error(`the shaders didn't link: ${gl.getProgramInfoLog(program)}`);
    gl.useProgram(program);
    this.program = program;
    this.uniform = Object.fromEntries(
      ["values", "shade", "lut", "size", "clip", "underlay", "sqrtScale"].map((n) => [n, gl.getUniformLocation(program, n)]),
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

  /// `picture` ({values, width, height, shade?, clip, map, scale}) at `pixels` [width, height]
  /// device pixels: this renderer's canvas, to copy from at once.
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
    gl.uniform1f(this.uniform.underlay, picture.shade ? underlayOf(map) : 0);
    gl.uniform1i(this.uniform.sqrtScale, picture.scale === "linear" ? 0 : 1);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
    return this.canvas;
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
    const frame = colourSection(values, width, height, picture.shade ?? null, clip, map);
    const [w, h] = [frame.width, frame.height];
    const rgba = new Uint8ClampedArray(frame.rgba.buffer, frame.rgba.byteOffset, frame.rgba.length);
    if (this.canvas.width !== w || this.canvas.height !== h) [this.canvas.width, this.canvas.height] = [w, h];
    this.canvas.getContext("2d").putImageData(new ImageData(rgba, w, h), 0, 0);
    return this.canvas;
  }
}

/// The renderer to draw sections with: WebGL2 unless `gl` is false or the browser hasn't got
/// it, which falls back to the CPU; and the CPU from then on if the GPU's draw ever fails (a
/// lost context, a section larger than a texture), saying why once on the console.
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
  return {
    get kind() {
      return gpu ? gpu.kind : "cpu";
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
  };
}
