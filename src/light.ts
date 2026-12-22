/** Light and colour of a picture, worked out on the graphics card. */

export interface Light { light: number; contrast: number; high: number; shadow: number; warm: number; colour: number; sharp: number; edge: number }
export const PLAIN: Light = { light: 0, contrast: 0, high: 0, shadow: 0, warm: 0, colour: 0, sharp: 0, edge: 0 };
export const isPlain = (l: Light) => Object.values(l).every((v) => !v);

const CODE = `#version 300 es
precision highp float;
uniform sampler2D pic; uniform vec2 px; uniform float light, contrast, high, shadow, warm, colour, sharp, edge;
uniform vec4 part; // which piece of the whole this is
in vec2 at; out vec4 o;
float lum(vec3 c) { return dot(c, vec3(.2126, .7152, .0722)); }
void main() {
  vec4 t = texture(pic, at);
  vec3 c = t.rgb;
  if (sharp != 0.) {
    vec3 n = vec3(0.);
    for (int a = -1; a <= 1; a++) for (int b = -1; b <= 1; b++) n += texture(pic, at + vec2(a, b) * px).rgb;
    c = clamp(c + (c - n / 9.) * sharp * 1.8, 0., 1.);
  }
  c = pow(c, vec3(2.2));
  // Brighter keeps white as white, so nothing in the sky breaks off.
  float k = exp2(light * 1.6);
  c = light > 0. ? 1. - pow(1. - c, vec3(k)) : c * k;
  c = pow(c * vec3(1. + warm * .22, 1. + warm * .02, 1. - warm * .26), vec3(1. / 2.2));
  float l = lum(c);
  c += shadow * .55 * l * pow(max(1. - l, 0.), 2.5) * 1.8 * (c / max(l, .001) * .6 + .4);
  c += high * .45 * pow(clamp(l, 0., 1.), 2.) * (1.15 - clamp(l, 0., 1.));
  vec3 s = clamp(c, 0., 1.);
  c = contrast >= 0. ? mix(c, s * s * (3. - 2. * s), contrast * .9) : mix(c, vec3(.5), -contrast * .55);
  l = lum(c);
  c = mix(vec3(l), c, 1. + (colour > 0. ? colour * .9 : colour));
  vec2 m = (part.xy + at * part.zw - .5) * 1.414;
  c *= 1. - edge * .75 * smoothstep(.35, 1.05, length(m));
  o = vec4(clamp(c, 0., 1.), t.a);
}`;

/** Draws one picture with any light, very fast once it was loaded. */
export class Lamp {
  canvas = document.createElement("canvas");
  private gl: WebGL2RenderingContext;
  private prog!: WebGLProgram;
  private w = 0;
  private h = 0;
  max: number;
  /** Called when the graphics card lost everything and the picture has to be loaded again. */
  lost = () => {};
  constructor() {
    const gl = this.canvas.getContext("webgl2", { premultipliedAlpha: false, preserveDrawingBuffer: true });
    if (!gl) throw new Error("no graphics card");
    this.gl = gl;
    this.max = Math.min(4096, gl.getParameter(gl.MAX_TEXTURE_SIZE));
    this.setup();
    this.canvas.addEventListener("webglcontextlost", (e) => e.preventDefault());
    this.canvas.addEventListener("webglcontextrestored", () => (this.setup(), this.lost()));
  }
  private setup() {
    const gl = this.gl;
    const p = (this.prog = gl.createProgram()!);
    for (const [kind, code] of [[gl.VERTEX_SHADER, "#version 300 es\nin vec2 p; out vec2 at; void main() { at = p * .5 + .5; gl_Position = vec4(p.x, -p.y, 0., 1.); }"], [gl.FRAGMENT_SHADER, CODE]] as const) {
      const s = gl.createShader(kind)!;
      gl.shaderSource(s, code);
      gl.compileShader(s);
      if (!gl.getShaderParameter(s, gl.COMPILE_STATUS) && !gl.isContextLost()) throw new Error(gl.getShaderInfoLog(s) ?? "");
      gl.attachShader(p, s);
    }
    gl.linkProgram(p);
    gl.useProgram(p);
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
    const a = gl.getAttribLocation(p, "p");
    gl.enableVertexAttribArray(a);
    gl.vertexAttribPointer(a, 2, gl.FLOAT, false, 0, 0);
    gl.bindTexture(gl.TEXTURE_2D, gl.createTexture());
    for (const [k, v] of [[gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE], [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE], [gl.TEXTURE_MIN_FILTER, gl.LINEAR], [gl.TEXTURE_MAG_FILTER, gl.LINEAR]]) gl.texParameteri(gl.TEXTURE_2D, k, v);
  }
  load(pic: HTMLCanvasElement) {
    const gl = this.gl;
    [this.w, this.h] = [pic.width, pic.height];
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, pic);
  }
  /** `step` is how many of these pixels make one at full size; `part` says which piece this is. */
  draw(l: Light, step = 1, part = [0, 0, 1, 1]) {
    const gl = this.gl;
    if (this.canvas.width !== this.w || this.canvas.height !== this.h) (this.canvas.width = this.w), (this.canvas.height = this.h);
    gl.viewport(0, 0, this.w, this.h);
    const u = (n: string) => gl.getUniformLocation(this.prog, n);
    gl.uniform2f(u("px"), step / this.w, step / this.h);
    gl.uniform4f(u("part"), part[0], part[1], part[2], part[3]);
    for (const [k, v] of Object.entries(l)) gl.uniform1f(u(k), v);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    return this.canvas;
  }
}

/** The whole picture at full size, in pieces the graphics card can hold. */
export function develop(lamp: Lamp, pic: HTMLCanvasElement, l: Light) {
  const out = document.createElement("canvas");
  [out.width, out.height] = [pic.width, pic.height];
  const c = out.getContext("2d")!;
  const tile = document.createElement("canvas");
  const t = tile.getContext("2d")!;
  const step = sharpStep(pic.width, pic.height);
  const rim = Math.ceil(step) + 1; // neighbours that sharpening looks at
  const side = lamp.max - 2 * rim;
  for (let y = 0; y < pic.height; y += side)
    for (let x = 0; x < pic.width; x += side) {
      const [x0, y0] = [Math.max(0, x - rim), Math.max(0, y - rim)];
      const [x1, y1] = [Math.min(pic.width, x + side + rim), Math.min(pic.height, y + side + rim)];
      [tile.width, tile.height] = [x1 - x0, y1 - y0];
      t.drawImage(pic, x0, y0, x1 - x0, y1 - y0, 0, 0, x1 - x0, y1 - y0);
      lamp.load(tile);
      const d = lamp.draw(l, step, [x0 / pic.width, y0 / pic.height, (x1 - x0) / pic.width, (y1 - y0) / pic.height]);
      const [w, h] = [Math.min(side, pic.width - x), Math.min(side, pic.height - y)];
      c.drawImage(d, x - x0, y - y0, w, h, x, y, w, h);
    }
  return out;
}
/** Large photos need a wider reach for the same look. */
export const sharpStep = (w: number, h: number) => Math.max(1, Math.max(w, h) / 3000);

/** A good start for a dull, dark or pale picture. */
export function better(pic: HTMLCanvasElement): Light {
  const c = document.createElement("canvas");
  const k = Math.min(1, 200 / Math.max(pic.width, pic.height));
  [c.width, c.height] = [Math.max(1, Math.round(pic.width * k)), Math.max(1, Math.round(pic.height * k))];
  const x = c.getContext("2d", { willReadFrequently: true })!;
  x.drawImage(pic, 0, 0, c.width, c.height);
  const d = x.getImageData(0, 0, c.width, c.height).data;
  const l: number[] = [];
  let much = 0;
  for (let i = 0; i < d.length; i += 4) {
    if (d[i + 3] < 128) continue;
    l.push((0.2126 * d[i] + 0.7152 * d[i + 1] + 0.0722 * d[i + 2]) / 255);
    much += (Math.max(d[i], d[i + 1], d[i + 2]) - Math.min(d[i], d[i + 1], d[i + 2])) / 255;
  }
  if (!l.length) return { ...PLAIN };
  l.sort((a, b) => a - b);
  const q = (p: number) => l[Math.floor((l.length - 1) * p)];
  const [lo, mid, hi] = [q(0.02), q(0.5), q(0.98)];
  const cap = (v: number, a: number, b: number) => Math.round(Math.max(a, Math.min(b, v)) * 100) / 100;
  much /= l.length;
  return {
    ...PLAIN,
    light: cap(Math.min(Math.log2(0.46 / Math.max(mid, 0.05)), Math.log2(1.02 / Math.max(hi, 0.1)) + 0.35) * 0.65, -0.45, 0.6),
    contrast: cap((0.85 - (hi - lo)) * 0.9, 0, 0.45),
    shadow: cap((0.12 - lo) * 2 + (0.35 - mid), 0, 0.4),
    high: cap((0.9 - hi) * 0.8, -0.3, 0.2),
    colour: much < 0.03 ? 0 : cap((0.24 - much) * 1.1, 0, 0.25),
    sharp: 0.15,
  };
}
