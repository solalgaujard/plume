/**
 * The Plume mark drawn in code, same geometry as the icon (PlumeGlyph.swift, scripts/logo/plume_logo.py), 7-barb
 * version for small sizes. Almond: two circles of radius R, each through the other's centre; barbs are capsules at
 * 32°, tip tangent to the almond, gap t/φ; quill below; the dot is the saffron witness.
 */
type Pt = [number, number];

interface Geometry {
  segs: [Pt, Pt][];
  t: number;
  quillTop: number;
  quillBottom: number;
  quillHalf: number;
  dotY: number;
  dotR: number;
}

function make(n = 7, beta = 32, k = 0.5, R = 300): Geometry {
  const phi = (1 + Math.sqrt(5)) / 2;
  const d = k * R;
  const h = Math.sqrt(R * R - d * d);
  const t = (2 * h * 0.8) / (n + (n - 1) / phi);
  const g = t / phi;
  const r = g / 2;
  const p = t + g;
  const b = (beta * Math.PI) / 180;
  const segs: [Pt, Pt][] = [];
  for (let i = 0; i < n; i++) {
    const s = (i - (n - 1) / 2) * p - t * Math.tan(b) * 0.5;
    for (const side of [-1, 1]) {
      const x0 = side * (r + t / 2);
      const y0 = s;
      const Rm = R - t / 2;
      const B = 2 * ((Math.abs(x0) + d) * Math.cos(b) + y0 * Math.sin(b));
      const C = (Math.abs(x0) + d) ** 2 + y0 * y0 - Rm * Rm;
      const disc = B * B - 4 * C;
      if (!(disc > 0 && C < 0)) continue;
      const ell = (-B + Math.sqrt(disc)) / 2;
      if (ell < t * 0.35) continue;
      segs.push([[x0, y0], [x0 + side * Math.cos(b) * ell, y0 + Math.sin(b) * ell]]);
    }
  }
  const bottom = Math.min(...segs.map(([a, c]) => Math.min(a[1], c[1]))) - t / 2;
  const quillTop = bottom - g;
  const quillBottom = quillTop - h / phi;
  const dotR = t * 0.5;
  return { segs, t, quillTop, quillBottom, quillHalf: g * 0.55, dotR, dotY: quillBottom - g - dotR };
}

const G = make();

/** The glyph laid out in a 100×100 box, y down, axis at 42°. Computed once. */
const drawing = (() => {
  const a = (42 * Math.PI) / 180;
  const rot = ([x, y]: Pt): Pt => [x * Math.cos(a) + y * Math.sin(a), -x * Math.sin(a) + y * Math.cos(a)];
  const pts = G.segs.flatMap(([p, q]) => [rot(p), rot(q)]);
  pts.push(rot([0, G.dotY - G.dotR]));
  const pad = G.t / 2;
  const minX = Math.min(...pts.map((p) => p[0])) - pad;
  const maxX = Math.max(...pts.map((p) => p[0])) + pad;
  const minY = Math.min(...pts.map((p) => p[1])) - pad;
  const maxY = Math.max(...pts.map((p) => p[1])) + pad;
  const size = 100;
  const margin = size * 0.04;
  const scale = (size - 2 * margin) / Math.max(maxX - minX, maxY - minY);
  const ox = (size - (maxX - minX) * scale) / 2 - minX * scale;
  const oy = (size - (maxY - minY) * scale) / 2 - minY * scale;
  // AppKit is y-up: flip to SVG's y-down.
  const T = (p: Pt): Pt => {
    const q = rot(p);
    return [ox + q[0] * scale, size - (oy + q[1] * scale)];
  };
  const f = (n: number) => n.toFixed(2);
  const barbs = G.segs.map(([p, q]) => {
    const [x1, y1] = T(p);
    const [x2, y2] = T(q);
    return `M${f(x1)} ${f(y1)}L${f(x2)} ${f(y2)}`;
  }).join('');
  const quill = [T([-G.quillHalf, G.quillTop]), T([G.quillHalf, G.quillTop]), T([0.1 * G.quillHalf, G.quillBottom]), T([-0.1 * G.quillHalf, G.quillBottom])]
    .map(([x, y], i) => `${i ? 'L' : 'M'}${f(x)} ${f(y)}`).join('') + 'Z';
  const [dx, dy] = T([0, G.dotY]);
  return { barbs, quill, width: G.t * scale, dot: { x: dx, y: dy, r: G.dotR * scale * 1.25 } };
})();

export function PlumeGlyph({ size = 40, dot = false, className }: { size?: number; dot?: boolean; className?: string }) {
  return (
    <svg width={size} height={size} viewBox="0 0 100 100" aria-hidden focusable={false} className={className}>
      <path d={drawing.barbs} stroke="currentColor" strokeWidth={drawing.width} strokeLinecap="round" fill="none" />
      <path d={drawing.quill} fill="currentColor" />
      {dot && <circle cx={drawing.dot.x} cy={drawing.dot.y} r={drawing.dot.r} fill="var(--dot)" />}
    </svg>
  );
}
