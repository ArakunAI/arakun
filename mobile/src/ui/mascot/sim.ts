// The raccoon's motion: a port of core/src/mascot.rs as ios/Arakun/Mascot.swift
// and android/app/.../Mascot.kt cut it down for a phone. Springs follow one
// pose per mood, the eyes blink and look around, and each mood has one symbol.
// Times are in seconds.

/** What the agent behind the raccoon is doing. */
export type Mood = "idle" | "thinking" | "working" | "waiting" | "done" | "error" | "sleeping";

export type Eyes = "open" | "happy" | "cross";
export type Prop = "dots" | "ask" | "bang" | "check" | "zzz";

/** One frame's intent, as on the desktop. */
interface Pose {
  /** x, y, rotation in degrees, scale x, scale y. */
  head: number[];
  look: number[];
  /** Eye width and height factors, and tilt in degrees (mirrored per eye). */
  eye: number[];
  eyes: Eyes;
  blink: boolean;
  prop: Prop | null;
}

/** What one frame draws. */
export interface Frame {
  head: number[];
  look: number[];
  eye: number[];
  eyes: Eyes;
  /** 1 open, down to near 0 mid-blink. */
  blink: number;
  prop: Prop | null;
  propAlpha: number;
  /** Seconds into the mood, which the symbols animate by. */
  t: number;
}

/** Idle this long and it falls asleep, until a tap or a new mood. */
const DOZE_AFTER = 120;

const rand = (lo: number, hi: number) => lo + Math.random() * (hi - lo);

class Spring {
  v = 0;
  constructor(public x: number) {}
  step(target: number, dt: number, stiffness = 170, damping = 16) {
    this.v += (stiffness * (target - this.x) - damping * this.v) * dt;
    this.x += this.v * dt;
  }
}

function rest(): Pose {
  return { head: [0, 0, 0, 1, 1], look: [0, 0], eye: [1, 1, 0], eyes: "open", blink: true, prop: null };
}

/** The springs and clocks behind one raccoon, kept across frames. */
export class MascotSim {
  private head = [0, 0, 0, 1, 1].map((x) => new Spring(x));
  private look = [0, 0].map((x) => new Spring(x));
  private eye = [1, 1, 0].map((x) => new Spring(x));
  private propAlpha = 0;
  private prop: Prop | null = null;
  private mood: Mood;
  /** The mood last asked for, apart from `mood`, which plays `done` in between. */
  private requested: Mood;
  private moodStart: number;
  private last: number | null = null;
  private nextBlink: number;
  private blinkStart: number | null = null;
  private nextGlance: number;
  private glance = [0, 0];
  private hopStart: number | null = null;

  constructor(mood: Mood, now: number) {
    this.mood = mood;
    this.requested = mood;
    this.moodStart = now;
    this.nextBlink = now + 1.5;
    this.nextGlance = now + 2;
  }

  /** A tap: one hop with happy eyes. */
  tap(now: number) {
    this.hopStart = now;
    if (this.mood === "idle") this.moodStart = now;
  }

  /** A mood that was busy and turns idle plays `done` first. */
  private enter(m: Mood, now: number) {
    if (m === this.requested) return;
    this.requested = m;
    const busy = this.mood === "working" || this.mood === "thinking" || this.mood === "waiting";
    this.mood = m === "idle" && busy ? "done" : m;
    this.moodStart = now;
  }

  private pose(now: number): Pose {
    const p = rest();
    const t = now - this.moodStart;
    switch (this.mood) {
      case "idle":
        if (t > DOZE_AFTER && this.hopStart == null) {
          // Nothing has happened for a while: it dozes off.
          const b = Math.sin(t * 1.3);
          p.eye = [1.2, 0.13, 0];
          p.head[1] = 7 + 1.5 * b;
          p.head[2] = -3;
          p.look = [0, 0.5];
          p.blink = false;
          p.prop = "zzz";
          break;
        }
        if (now > this.nextGlance) {
          this.glance = Math.random() < 0.5 ? [rand(-0.8, 0.8), rand(-0.5, 0.4)] : [0, 0];
          this.nextGlance = now + rand(1.6, 4.2);
        }
        p.look = this.glance;
        p.head[1] = 1.2 * Math.sin(now * 1.6);
        break;
      case "thinking": {
        const side = Math.floor(t / 3.2) % 2 === 1 ? -1 : 1;
        p.head[2] = 8 * side;
        p.head[1] = -1;
        p.eye[1] = 0.92;
        p.look = [0.75 * side + 0.1 * Math.sin(now * 1.3), -0.95];
        p.prop = "dots";
        break;
      }
      case "working": {
        // Head down, narrowed eyes reading line after line.
        const line = (t % 1.6) / 1.6;
        const lx = -0.75 + 1.5 * Math.min(1, line / 0.85);
        if (Math.floor(t / 1.6) % 5 === 4 && line > 0.2) {
          p.look = [0, -0.1];
        } else {
          p.look = [lx, 0.85];
          p.eye = [1, 0.55, -9];
          p.head[1] = 4;
          p.head[2] = lx * 1.5;
        }
        break;
      }
      case "waiting": {
        // Big eyes on you and a hop that keeps coming back.
        const c = t % 2;
        p.head[2] = Math.floor(t / 2) % 2 === 1 ? -5 : 5;
        if (c < 0.12) p.head = [p.head[0], 2, p.head[2], 1.05, 0.92];
        else if (c < 0.45) p.head = [p.head[0], -12, p.head[2], 0.97, 1.05];
        else if (c < 0.58) p.head = [p.head[0], 1, p.head[2], 1.04, 0.94];
        p.eye = [1.12, 1.15, 0];
        p.prop = "ask";
        break;
      }
      case "done":
        if (t > 2.8) {
          this.mood = "idle";
          this.moodStart = now;
          return this.pose(now);
        }
        p.prop = "check";
        if (t < 0.18) {
          p.head = [0, 3, 0, 1.07, 0.88];
          p.eye = [1.15, 1.2, 0];
        } else if (t < 0.55) {
          p.head = [0, -16, 0, 0.96, 1.06];
          p.eyes = "happy";
        } else if (t < 0.7) {
          p.head = [0, 1, 0, 1.05, 0.93];
          p.eyes = "happy";
        } else if (t < 2.5) {
          p.eyes = "happy";
          p.head[2] = 5 * Math.sin((t - 0.7) * 6);
        }
        break;
      case "error":
        // A shake with crossed eyes, then a sad look down.
        p.prop = "bang";
        if (t < 0.8) {
          p.head[0] = 8 * Math.sin(t * 42) * Math.exp(-3.5 * t);
          p.eyes = "cross";
        } else {
          p.eye = [1, 0.72, 17];
          p.head[1] = 6;
          p.look = [0, 0.75];
        }
        break;
      case "sleeping": {
        const b = Math.sin(t * 1.3);
        p.eye = [1.2, 0.13, 0];
        p.head[1] = 7 + 1.5 * b;
        p.head[2] = -3;
        p.head[4] = 1 + 0.03 * b;
        p.look = [0, 0.5];
        p.blink = false;
        p.prop = "zzz";
        break;
      }
    }
    if (this.hopStart != null) {
      const u = now - this.hopStart;
      if (u > 0.75) this.hopStart = null;
      else if (u < 0.12) p.head = [p.head[0], 3, p.head[2], 1.06, 0.9];
      else if (u < 0.45) {
        p.head = [p.head[0], -14, p.head[2], 0.97, 1.05];
        p.eyes = "happy";
      } else p.eyes = "happy";
    }
    return p;
  }

  /** The next frame, at `now`, for the mood asked for. With `still` it is the mood's resting pose. */
  step(mood: Mood, now: number, still: boolean): Frame {
    this.enter(mood, now);
    const dt = Math.min(0.05, now - (this.last ?? now - 1 / 60));
    this.last = now;
    if (still) return this.settle(mood);
    const p = this.pose(now);
    this.head.forEach((s, i) => s.step(p.head[i], dt, i === 0 ? 400 : 190, i === 0 ? 14 : 15));
    this.look.forEach((s, i) => s.step(p.look[i], dt, 260, 24));
    this.eye.forEach((s, i) => s.step(p.eye[i], dt, 300, 24));
    if (this.prop !== p.prop) {
      this.propAlpha = Math.max(0, this.propAlpha - dt * 6);
      if (this.propAlpha === 0) this.prop = p.prop;
    } else if (p.prop) {
      this.propAlpha = Math.min(1, this.propAlpha + dt * 4);
    }
    let blink = 1;
    if (p.blink) {
      if (now > this.nextBlink && this.blinkStart == null) {
        this.blinkStart = now;
        this.nextBlink = now + rand(2.2, 5.5);
      }
      if (this.blinkStart != null) {
        const u = (now - this.blinkStart) / 0.2;
        if (u >= 1) this.blinkStart = null;
        else blink = Math.max(0.08, Math.abs(1 - 2 * u));
      }
    }
    return this.frame(p.eyes, blink, now - this.moodStart);
  }

  /**
   * Reduce Motion: the mood's resting pose at once, symbol and all, with no
   * springs to wait out and no clock to follow.
   */
  private settle(mood: Mood): Frame {
    // No `done` interlude: nothing would end it.
    this.mood = mood;
    this.hopStart = null;
    this.glance = [0, 0];
    this.nextGlance = Infinity;
    // Far enough in that the mood's opening moves are over, short of the doze.
    const p = this.pose(this.moodStart + 1);
    // Due at once when motion comes back; Infinity only kept this pose from glancing.
    this.nextGlance = 0;
    this.head = p.head.map((x) => new Spring(x));
    this.look = p.look.map((x) => new Spring(x));
    this.eye = p.eye.map((x) => new Spring(x));
    this.prop = p.prop;
    this.propAlpha = p.prop ? 1 : 0;
    // The symbols' own motion is drawn at a fixed moment too.
    return this.frame(p.eyes, 1, 1);
  }

  private frame(eyes: Eyes, blink: number, t: number): Frame {
    return {
      head: this.head.map((s) => s.x),
      look: this.look.map((s) => s.x),
      eye: this.eye.map((s) => s.x),
      eyes,
      blink,
      prop: this.prop,
      propAlpha: this.propAlpha,
      t,
    };
  }
}
