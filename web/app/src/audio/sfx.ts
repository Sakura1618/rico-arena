// Sound effects synthesized with WebAudio (plan: no third-party sound assets). Each theme
// has its own timbre: pencil clicks and paper for 蓝图, synth zaps for 霓虹, wooden knocks
// and pops for 沙盘. Audio starts only after the first user gesture (browser policy).
import type { GameEvent } from '../kernel/geometry';
import type { ThemeName } from '../render/types';

interface Voice {
  wave: OscillatorType;
  /** Start and end frequency (Hz) of the fire sound. */
  fire: [number, number];
  bounce: number;
  /** Noise filter centre for explosions. */
  boom: number;
  tick: number;
  gain: number;
}

const VOICES: Record<ThemeName, Voice> = {
  blueprint: { wave: 'triangle', fire: [1400, 700], bounce: 2200, boom: 900, tick: 1600, gain: 0.5 },
  neon: { wave: 'sawtooth', fire: [1800, 220], bounce: 1300, boom: 420, tick: 880, gain: 0.32 },
  diorama: { wave: 'sine', fire: [520, 300], bounce: 760, boom: 300, tick: 660, gain: 0.7 },
};

const KEY = 'rico-arena-muted';

export class Sfx {
  private ctx: AudioContext | null = null;
  private master: GainNode | null = null;
  private noise: AudioBuffer | null = null;
  theme: ThemeName = 'blueprint';
  muted: boolean;
  private lastCount = -1;

  constructor() {
    let m = false;
    try {
      m = localStorage.getItem(KEY) === '1';
    } catch {
      /* storage unavailable */
    }
    this.muted = m;
    const unlock = () => {
      this.ensure();
      void this.ctx?.resume();
    };
    addEventListener('pointerdown', unlock, { once: false, passive: true });
    addEventListener('keydown', unlock, { once: false });
  }

  setMuted(m: boolean): void {
    this.muted = m;
    try {
      localStorage.setItem(KEY, m ? '1' : '0');
    } catch {
      /* storage unavailable */
    }
  }

  private ensure(): AudioContext | null {
    if (this.ctx) return this.ctx;
    const AC = window.AudioContext;
    if (!AC) return null;
    this.ctx = new AC();
    this.master = this.ctx.createGain();
    this.master.gain.value = 0.35;
    this.master.connect(this.ctx.destination);
    const n = this.ctx.sampleRate;
    this.noise = this.ctx.createBuffer(1, n, n);
    const d = this.noise.getChannelData(0);
    for (let i = 0; i < n; i++) d[i] = Math.random() * 2 - 1;
    return this.ctx;
  }

  private live(): AudioContext | null {
    if (this.muted || !this.ctx || this.ctx.state !== 'running') return null;
    return this.ctx;
  }

  private tone(f0: number, f1: number, dur: number, gain: number, wave: OscillatorType, pan = 0) {
    const c = this.live();
    if (!c || !this.master) return;
    const t = c.currentTime;
    const o = c.createOscillator();
    const g = c.createGain();
    const p = c.createStereoPanner();
    o.type = wave;
    o.frequency.setValueAtTime(f0, t);
    o.frequency.exponentialRampToValueAtTime(Math.max(20, f1), t + dur);
    g.gain.setValueAtTime(gain, t);
    g.gain.exponentialRampToValueAtTime(0.0001, t + dur);
    p.pan.value = pan;
    o.connect(g).connect(p).connect(this.master);
    o.start(t);
    o.stop(t + dur + 0.02);
  }

  private burst(freq: number, dur: number, gain: number, pan = 0) {
    const c = this.live();
    if (!c || !this.master || !this.noise) return;
    const t = c.currentTime;
    const s = c.createBufferSource();
    s.buffer = this.noise;
    const f = c.createBiquadFilter();
    f.type = 'lowpass';
    f.frequency.setValueAtTime(freq * 2, t);
    f.frequency.exponentialRampToValueAtTime(Math.max(40, freq / 4), t + dur);
    const g = c.createGain();
    g.gain.setValueAtTime(gain, t);
    g.gain.exponentialRampToValueAtTime(0.0001, t + dur);
    const p = c.createStereoPanner();
    p.pan.value = pan;
    s.connect(f).connect(g).connect(p).connect(this.master);
    s.start(t, Math.random() * 0.5);
    s.stop(t + dur + 0.02);
  }

  /** Plays the sound of a game event; `pan` is the event's horizontal position, -1..1. */
  event(e: GameEvent, pan = 0): void {
    const v = VOICES[this.theme];
    switch (e.type) {
      case 'fire':
        this.tone(v.fire[0], v.fire[1], 0.09, 0.25 * v.gain, v.wave, pan);
        if (this.theme === 'blueprint') this.burst(4000, 0.03, 0.12, pan);
        break;
      case 'bounce':
        this.tone(v.bounce, v.bounce * 0.92, 0.05, 0.12 * v.gain, this.theme === 'diorama' ? 'sine' : 'square', pan);
        break;
      case 'destroy':
        this.burst(v.boom, this.theme === 'neon' ? 0.55 : 0.4, 0.9 * v.gain, pan);
        this.tone(v.boom / 2, 40, 0.35, 0.4 * v.gain, 'sine', pan);
        if (this.theme === 'diorama') this.tone(900, 1800, 0.08, 0.2, 'triangle', pan); // the confetti pop
        break;
      case 'pickup':
        // a rising two-note chime
        this.tone(v.tick * 1.5, v.tick * 1.5, 0.07, 0.2 * v.gain, 'triangle', pan);
        setTimeout(() => this.tone(v.tick * 2, v.tick * 2, 0.1, 0.2 * v.gain, 'triangle', pan), 70);
        break;
      case 'blocked':
        this.tone(1800, 900, 0.08, 0.15 * v.gain, 'sine', pan);
        break;
      case 'explode':
        this.burst(v.boom * 1.3, 0.35, 0.7 * v.gain, pan);
        break;
      case 'roundStart':
        this.lastCount = -1;
        break;
      case 'roundEnd':
        [0, 4, 7].forEach((st, k) => setTimeout(() => this.tone(v.tick * Math.pow(2, st / 12), v.tick * Math.pow(2, st / 12), 0.18, 0.18 * v.gain, v.wave), k * 110));
        break;
      default:
        break;
    }
  }

  /** A tick for each countdown second, a higher one at "go". */
  countdown(seconds: number | null): void {
    if (seconds === this.lastCount) return;
    const v = VOICES[this.theme];
    if (seconds !== null) this.tone(v.tick, v.tick, 0.07, 0.15 * v.gain, v.wave);
    else if (this.lastCount !== null && this.lastCount > 0) this.tone(v.tick * 2, v.tick * 2, 0.16, 0.2 * v.gain, v.wave);
    this.lastCount = seconds ?? 0;
  }
}

export const sfx = new Sfx();
