/**
 * A critically damped spring (no bounce), the web twin of SwiftUI's `.spring(duration: 0.3, bounce: 0)`:
 * stiffness (2π/d)², damping 4π/d, unit mass. Interruptible: a new target keeps the current position and velocity,
 * so a mouse that leaves mid-way makes the shape turn back from where it is.
 * With reduced motion it becomes a short ease-out tween (SwiftUI `.easeOut(duration: 0.12)`).
 */
export interface Vec {
  w: number;
  h: number;
}

export class SizeSpring {
  private pos: Vec;
  private vel: Vec = { w: 0, h: 0 };
  private target: Vec;
  private raf = 0;
  private last = 0;
  private tween: { from: Vec; start: number } | null = null;

  constructor(
    initial: Vec,
    private readonly onFrame: (v: Vec, moving: boolean) => void,
    private readonly duration = 0.3,
    private readonly reduced = () => false,
  ) {
    this.pos = { ...initial };
    this.target = { ...initial };
  }

  get value(): Vec {
    return { ...this.pos };
  }

  set(target: Vec): void {
    if (target.w === this.target.w && target.h === this.target.h) return;
    this.target = { ...target };
    if (this.reduced()) this.tween = { from: { ...this.pos }, start: performance.now() };
    else this.tween = null;
    if (!this.raf) {
      this.last = performance.now();
      this.raf = requestAnimationFrame(this.step);
    }
  }

  /** Jump without animating (first layout). */
  jump(target: Vec): void {
    cancelAnimationFrame(this.raf);
    this.raf = 0;
    this.pos = { ...target };
    this.target = { ...target };
    this.vel = { w: 0, h: 0 };
    this.onFrame(this.value, false);
  }

  private step = (now: number) => {
    const dt = Math.min(0.064, (now - this.last) / 1000);
    this.last = now;
    if (this.tween) {
      const p = Math.min(1, (now - this.tween.start) / 120);
      const e = 1 - (1 - p) ** 3;
      this.pos = { w: this.tween.from.w + (this.target.w - this.tween.from.w) * e, h: this.tween.from.h + (this.target.h - this.tween.from.h) * e };
      this.vel = { w: 0, h: 0 };
      if (p >= 1) return this.settle();
    } else {
      const k = (2 * Math.PI / this.duration) ** 2;
      const c = (4 * Math.PI) / this.duration;
      // Small fixed sub-steps keep the integration stable at any frame rate.
      const steps = Math.max(1, Math.ceil(dt / 0.004));
      const h = dt / steps;
      for (let i = 0; i < steps; i++) {
        for (const axis of ['w', 'h'] as const) {
          const a = -k * (this.pos[axis] - this.target[axis]) - c * this.vel[axis];
          this.vel[axis] += a * h;
          this.pos[axis] += this.vel[axis] * h;
        }
      }
      const near = Math.abs(this.pos.w - this.target.w) < 0.2 && Math.abs(this.pos.h - this.target.h) < 0.2;
      const slow = Math.abs(this.vel.w) < 2 && Math.abs(this.vel.h) < 2;
      if (near && slow) return this.settle();
    }
    this.onFrame(this.value, true);
    this.raf = requestAnimationFrame(this.step);
  };

  private settle() {
    this.pos = { ...this.target };
    this.vel = { w: 0, h: 0 };
    this.raf = 0;
    this.onFrame(this.value, false);
  }

  dispose(): void {
    cancelAnimationFrame(this.raf);
  }
}
