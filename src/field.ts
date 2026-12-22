/** Grid of cells that fills as a job progresses. Each cell keeps the speed at
 *  which its share was copied: deeper means faster. */
const CELL = 10;
const GAP = 3;
const still = matchMedia("(prefers-reduced-motion: reduce)");

type Rgb = [number, number, number];

function rgb(host: Element, name: string): Rgb {
  const probe = document.createElement("i");
  probe.style.color = `var(${name})`;
  host.append(probe);
  const c = getComputedStyle(probe).color.match(/[\d.]+/g)!.slice(0, 3).map(Number) as Rgb;
  probe.remove();
  return c;
}
const mix = (a: Rgb, b: Rgb, t: number) => `rgb(${a.map((v, i) => Math.round(v + (b[i] - v) * t)).join()})`;

/** Stable pseudo-random value per cell. */
const noise = (n: number) => {
  const x = Math.sin(n * 127.1 + 11.7) * 43758.5453;
  return x - Math.floor(x);
};

export class Field {
  private cols = 0;
  private rows = 0;
  private order: number[] = [];
  private tone: number[] = [];
  private born: number[] = [];
  private filled = 0;
  private raf = 0;
  private cell!: Rgb;
  private ink!: Rgb;
  private tip!: Rgb;
  private pointer: { x: number; y: number } | null = null;

  constructor(private cv: HTMLCanvasElement, private idle = false) {
    new ResizeObserver(() => this.layout()).observe(cv);
    matchMedia("(prefers-color-scheme: dark)").addEventListener("change", () => this.layout());
    addEventListener("look", () => this.layout());
  }

  private layout() {
    const { clientWidth: w, clientHeight: h } = this.cv;
    if (!w || !h) return;
    const d = devicePixelRatio;
    this.cv.width = w * d;
    this.cv.height = h * d;
    this.cell = rgb(this.cv.parentElement!, "--cell");
    this.ink = rgb(this.cv.parentElement!, "--accent");
    this.tip = rgb(this.cv.parentElement!, "--clay");
    const share = this.order.length ? this.filled / this.order.length : 0;
    const old = this.tone;
    this.cols = Math.floor((w + GAP) / (CELL + GAP));
    this.rows = Math.floor((h + GAP) / (CELL + GAP));
    const n = this.cols * this.rows;
    // Left to right, with a ragged front.
    const key = Array.from({ length: n }, (_, i) => Math.floor(i / this.rows) + noise(i) * 5);
    this.order = [...key.keys()].sort((a, b) => key[a] - key[b]);
    this.tone = Array.from({ length: n }, (_, i) => old[Math.floor((i / n) * old.length)] ?? 0.6);
    this.born = new Array(n).fill(-1e9);
    this.filled = Math.round(share * n);
    this.draw();
  }

  /** `share` and `speed` are both 0 to 1. */
  set(share: number, speed: number) {
    const n = Math.min(this.order.length, Math.floor(share * this.order.length));
    const now = performance.now();
    for (let i = this.filled; i < n; i++) {
      this.tone[i] = speed;
      this.born[i] = now + ((i - this.filled) / Math.max(1, n - this.filled)) * 80;
    }
    if (n !== this.filled) {
      this.filled = n;
      this.wake();
    }
  }

  hover(p: { x: number; y: number } | null) {
    this.pointer = p;
    this.wake();
  }

  private wake() {
    if (!this.raf) this.raf = requestAnimationFrame(() => this.draw());
  }

  private draw() {
    this.raf = 0;
    const g = this.cv.getContext("2d")!;
    const d = devicePixelRatio;
    const step = CELL + GAP;
    const w = this.cv.width / d;
    const left = (w - this.cols * step + GAP) / 2;
    g.setTransform(d, 0, 0, d, 0, 0);
    g.clearRect(0, 0, w, this.cv.height / d);
    const now = performance.now();
    let moving = false;
    const paint = (i: number, color: string, size = CELL) => {
      const o = (CELL - size) / 2;
      const x = left + Math.floor(i / this.rows) * step + o;
      const y = (i % this.rows) * step + o;
      g.fillStyle = color;
      g.beginPath();
      g.roundRect(x, y, size, size, 2.5);
      g.fill();
    };

    if (this.idle) {
      for (let i = 0; i < this.order.length; i++) {
        const cx = Math.floor(i / this.rows) / this.cols;
        const cy = (i % this.rows) / this.rows;
        // A quiet wave that thins out towards the right.
        const wave = 0.5 + 0.5 * Math.sin(cx * 5.2 + Math.sin(cy * 4 + cx * 3) * 1.1);
        let t = Math.max(0, wave * (1.05 - cx) * 0.95 - noise(i) * 0.42);
        if (this.pointer) {
          const x = left + Math.floor(i / this.rows) * step - this.pointer.x;
          const y = (i % this.rows) * step - this.pointer.y;
          const r = Math.hypot(x, y);
          const ring = still.matches ? 0 : Math.max(0, Math.sin(r / 22 - now / 170)) * 0.35;
          t = Math.min(1, t + Math.max(0, 1 - r / 190) * (0.55 + ring));
        }
        paint(i, mix(this.cell, this.ink, t));
      }
      moving = !!this.pointer && !still.matches;
    } else {
      this.order.forEach((i, rank) => {
        if (rank >= this.filled) return paint(i, mix(this.cell, this.cell, 0));
        const body = 0.4 + 0.6 * this.tone[rank];
        const age = still.matches ? 1 : (now - this.born[rank]) / 420;
        if (age >= 1) return paint(i, mix(this.cell, this.ink, body));
        moving = true;
        if (age < 0) return paint(i, mix(this.cell, this.cell, 0));
        // New cells arrive in clay and settle into the accent.
        const c: Rgb = this.tip.map((v, k) => v + (this.ink[k] - v) * age) as Rgb;
        paint(i, mix(this.cell, c, 0.75 + (body - 0.75) * age), CELL * (0.7 + 0.3 * Math.min(1, age * 3)));
      });
    }
    if (moving) this.wake();
  }
}
