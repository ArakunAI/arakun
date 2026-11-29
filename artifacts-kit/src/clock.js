// SPDX-License-Identifier: AGPL-3.0-only
// The two clocks of an animated artifact and the two ways to run them.
// `t` (0..1) is the story; `tau` (seconds) is the ambient clock that keeps
// what must stay alive moving. Video loops `t`; Guide stops it part-way
// into each step while `tau` runs on. No DOM: the page calls `tick(dt)`.

export class Clock {
  /**
   * @param {{ seconds?: number, steps?: number, hold?: number, snap?: boolean }} options
   *   `snap`: a step press lands on its stop at once instead of playing
   *   there, for artifacts whose steps are states and not a story
   */
  constructor({ seconds = 4, steps = 0, hold = 0.85, snap = false } = {}) {
    this.snap = Boolean(snap);
    this.seconds = Math.max(Number(seconds) || 4, 0.2);
    this.steps = Math.max(Math.floor(Number(steps) || 0), 0);
    this.hold = Math.min(Math.max(Number(hold) || 0.85, 0.05), 0.98);
    this.t = 0;
    this.tau = 0;
    this.playing = true;
    /** Guide mode: where the story is and where it stops next. Both run
     * past 1 and below 0 rather than wrapping. */
    this.guide = null;
  }

  get mode() {
    return this.guide ? "guide" : "video";
  }

  /** The step the guide is at or heading to, from 1. 0 in Video. */
  get step() {
    if (!this.guide || !this.steps) return 0;
    return (Math.floor(mod1(this.guide.to) * this.steps + 1e-6) % this.steps) + 1;
  }

  /** Whether a frame drawn now would differ from one drawn after `tick`. */
  get moving() {
    return this.playing || this.guide !== null;
  }

  /**
   * Turns the guide on (from where the video is) or off. A scene without
   * steps has no guide.
   */
  setMode(mode) {
    if (mode === "guide" && this.steps) {
      if (this.guide) return;
      const n = this.steps;
      const stop = (Math.floor(this.t * n) + this.hold) / n;
      // Past this step's stop already: settle there, never play backwards.
      this.guide = { at: Math.min(this.t, stop), to: stop };
    } else {
      this.guide = null;
      this.playing = true;
    }
  }

  /**
   * Guide: on to the next stop (`by` 1) or back to the start of the
   * previous step, which then plays to its stop (`by` -1).
   */
  stepBy(by) {
    if (!this.guide) return;
    const n = this.steps;
    const step = Math.floor(this.guide.to * n + 1e-6) + by;
    this.guide.to = (step + this.hold) / n;
    if (this.snap) this.guide.at = this.guide.to;
    else if (by < 0) this.guide.at = step / n;
  }

  /** Video: puts the story at `t` and holds it there. */
  seek(t) {
    this.guide = null;
    this.playing = false;
    this.t = Math.min(Math.max(t, 0), 1);
  }

  toggle() {
    if (this.guide) return;
    this.playing = !this.playing;
  }

  /** Advances both clocks by `dt` seconds. */
  tick(dt) {
    if (this.playing || this.guide) this.tau += dt;
    const g = this.guide;
    if (g) {
      if (g.to - g.at > 1e-5) {
        // The tail of a step (past its stop) goes by fast: the next step
        // is what the press asked for.
        const past = mod1(g.at * this.steps) > this.hold - 1e-4;
        g.at = Math.min(g.at + (dt / this.seconds) * (past ? 4 : 1), g.to);
      } else {
        // At the stop: keep the numbers small so they never drift far.
        const whole = Math.floor(g.at);
        g.at -= whole;
        g.to -= whole;
      }
      this.t = mod1(g.at);
    } else if (this.playing) {
      this.t = (this.t + dt / this.seconds) % 1;
    }
  }
}

function mod1(x) {
  return ((x % 1) + 1) % 1;
}
