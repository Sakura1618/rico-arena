// Crates, weapons, projectiles, mines, shields and laser sights (rulebook v2, chapters 6 and
// 7), drawn the same way by every theme with the theme's colours. The icons are the
// project's own: simple vector marks for each weapon. All drawing is in kernel units with
// the board transform already set; `px` converts device pixels to kernel units.
import { angleRad, bulletsAt, type DrawnBullet, type DrawnTank, type View } from '../kernel/geometry';
import type { Params } from '../kernel/wasm';
import { SHOT, WEAPON } from '../kernel/weapons';

export interface ArmsStyle {
  /** Seat colours. */
  seat: string[];
  /** Lines and icon strokes. */
  ink: string;
  /** Crate face. */
  face: string;
  /** Crate edge. */
  edge: string;
  /** Glow (neon): shadow blur in device pixels, 0 for none. */
  glow: number;
  /** Additive blending for light (neon). */
  light: boolean;
}

type Ctx = CanvasRenderingContext2D;

/** Per-projectile recent positions, one point per tick, for laser trails and missile smoke. */
export class Trails {
  private tick = -1;
  private pts = new Map<number, number[]>();
  record(view: View): void {
    const s = view.cur;
    if (s.tick === this.tick) return;
    if (s.tick < this.tick) this.pts.clear();
    this.tick = s.tick;
    const live = new Set<number>();
    for (const b of s.bullets) {
      if (b.kind !== SHOT.laser && b.kind !== SHOT.missile) continue;
      live.add(b.id);
      let p = this.pts.get(b.id);
      if (!p) this.pts.set(b.id, (p = []));
      p.push(b.x, b.y);
      if (p.length > 40) p.splice(0, 2);
    }
    for (const id of [...this.pts.keys()]) if (!live.has(id)) this.pts.delete(id);
  }
  get(id: number): number[] | undefined {
    return this.pts.get(id);
  }
  clear(): void {
    this.pts.clear();
    this.tick = -1;
  }
}

/** The icon of a weapon, centred on (0, 0), `r` the icon's half size. */
export function icon(g: Ctx, weapon: number, r: number, color: string, lw: number): void {
  g.save();
  g.strokeStyle = color;
  g.fillStyle = color;
  g.lineWidth = lw;
  g.lineCap = 'round';
  g.lineJoin = 'round';
  const dot = (x: number, y: number, rr: number) => {
    g.beginPath();
    g.arc(x, y, rr, 0, Math.PI * 2);
    g.fill();
  };
  switch (weapon) {
    case WEAPON.twin: // two barrels side by side
      g.beginPath();
      g.moveTo(-0.7 * r, -0.32 * r); g.lineTo(0.7 * r, -0.32 * r);
      g.moveTo(-0.7 * r, 0.32 * r); g.lineTo(0.7 * r, 0.32 * r);
      g.stroke();
      break;
    case WEAPON.shotgun: // a fan of short strokes
      g.beginPath();
      for (const a of [-0.55, -0.27, 0, 0.27, 0.55]) {
        g.moveTo(-0.6 * r, 0);
        g.lineTo(-0.6 * r + Math.cos(a) * 1.3 * r, Math.sin(a) * 1.3 * r);
      }
      g.stroke();
      break;
    case WEAPON.gatling: // six muzzles round a hub
      for (let k = 0; k < 6; k++) dot(Math.cos((k * Math.PI) / 3) * 0.6 * r, Math.sin((k * Math.PI) / 3) * 0.6 * r, 0.16 * r);
      dot(0, 0, 0.12 * r);
      break;
    case WEAPON.laser: // a beam ending in a diamond
      g.beginPath();
      g.moveTo(-0.8 * r, 0); g.lineTo(0.3 * r, 0);
      g.stroke();
      g.beginPath();
      g.moveTo(0.3 * r, 0); g.lineTo(0.55 * r, -0.25 * r); g.lineTo(0.8 * r, 0); g.lineTo(0.55 * r, 0.25 * r); g.closePath();
      g.fill();
      break;
    case WEAPON.missile: // a dart with fins
      g.beginPath();
      g.moveTo(0.8 * r, 0); g.lineTo(-0.2 * r, -0.3 * r); g.lineTo(-0.2 * r, 0.3 * r); g.closePath();
      g.fill();
      g.beginPath();
      g.moveTo(-0.2 * r, 0); g.lineTo(-0.75 * r, 0);
      g.moveTo(-0.45 * r, 0); g.lineTo(-0.75 * r, -0.4 * r);
      g.moveTo(-0.45 * r, 0); g.lineTo(-0.75 * r, 0.4 * r);
      g.stroke();
      break;
    case WEAPON.mine: // a disc with four studs
      dot(0, 0, 0.42 * r);
      g.beginPath();
      for (let k = 0; k < 4; k++) {
        const a = Math.PI / 4 + (k * Math.PI) / 2;
        g.moveTo(Math.cos(a) * 0.45 * r, Math.sin(a) * 0.45 * r);
        g.lineTo(Math.cos(a) * 0.8 * r, Math.sin(a) * 0.8 * r);
      }
      g.stroke();
      break;
    case WEAPON.shield: // two nested arcs
      g.beginPath();
      g.arc(0, 0, 0.75 * r, Math.PI * 0.75, Math.PI * 2.25);
      g.stroke();
      g.beginPath();
      g.arc(0, 0, 0.42 * r, Math.PI * 0.75, Math.PI * 2.25);
      g.stroke();
      break;
  }
  g.restore();
}

export function makeArms(st: ArmsStyle) {
  const trails = new Trails();

  function glow(g: Ctx, color: string, dpr: number) {
    if (st.glow) {
      g.shadowColor = color;
      g.shadowBlur = st.glow * dpr;
    }
  }

  /** Crates, under everything that moves. */
  function crates(g: Ctx, view: View, px: (n: number) => number) {
    const P = view.P, r = P.crateR, now = view.now;
    for (const c of view.cur.crates) {
      const x = (c.col + 0.5) * P.cell, y = (c.row + 0.5) * P.cell;
      // a slow bob so a crate reads as a pickup, not a fixture
      const bob = Math.sin(now / 420 + c.col * 1.7 + c.row) * r * 0.05;
      g.save();
      g.translate(x, y + bob);
      g.fillStyle = st.face;
      g.strokeStyle = st.edge;
      g.lineWidth = px(1.5);
      const k = r * 0.92;
      g.beginPath();
      g.roundRect(-k, -k, 2 * k, 2 * k, k * 0.28);
      g.fill();
      g.stroke();
      icon(g, c.weapon, k * 0.62, st.ink, px(1.8));
      g.restore();
    }
  }

  /** Mines: visible ones in the owner's colour; hidden ones only for spectators, faintly. */
  function mines(g: Ctx, view: View, px: (n: number) => number) {
    const P = view.P;
    for (const m of view.cur.mines) {
      if (!m.visible && !view.spectator) continue;
      g.save();
      g.translate(m.x, m.y);
      g.globalAlpha = m.visible ? 1 : 0.28;
      const color = st.seat[m.owner] ?? st.ink;
      const armed = m.state === 2;
      // stepped on: blinks fast
      if (armed && Math.floor(view.now / 120) % 2 === 0) g.globalAlpha *= 0.55;
      g.fillStyle = color;
      g.strokeStyle = st.ink;
      g.lineWidth = px(1.2);
      if (!m.visible) g.setLineDash([px(3), px(3)]);
      g.beginPath();
      g.arc(0, 0, P.mineR * 0.62, 0, Math.PI * 2);
      if (m.visible) g.fill();
      g.stroke();
      g.setLineDash([]);
      icon(g, WEAPON.mine, P.mineR, st.ink, px(1.4));
      g.restore();
    }
  }

  /** Weapon projectiles (bullets and twin bullets are the theme's own). */
  function shot(g: Ctx, view: View, b: DrawnBullet, px: (n: number) => number, dpr: number) {
    const P = view.P;
    const color = st.seat[b.owner] ?? st.ink;
    if (st.light) g.globalCompositeOperation = 'lighter';
    switch (b.kind) {
      case SHOT.pellet:
      case SHOT.gatling: {
        const r = b.kind === SHOT.pellet ? P.pelletR : P.gatlingR;
        glow(g, color, dpr);
        g.fillStyle = color;
        g.beginPath();
        g.arc(b.x, b.y, r * 1.15, 0, Math.PI * 2);
        g.fill();
        break;
      }
      case SHOT.fragment: {
        glow(g, '#ffb347', dpr);
        g.fillStyle = st.light ? '#ffd38a' : st.ink;
        g.beginPath();
        // a jagged shard along its travel
        const r = P.fragmentR;
        g.moveTo(b.x + Math.cos(b.rad) * r * 1.4, b.y + Math.sin(b.rad) * r * 1.4);
        g.lineTo(b.x + Math.cos(b.rad + 2.3) * r, b.y + Math.sin(b.rad + 2.3) * r);
        g.lineTo(b.x + Math.cos(b.rad - 2.3) * r, b.y + Math.sin(b.rad - 2.3) * r);
        g.closePath();
        g.fill();
        break;
      }
      case SHOT.laser: {
        // the beam: the head and the last few ticks of its path, bounces included
        const tr = trails.get(b.id) ?? [];
        const pts = tr.slice(-12);
        g.strokeStyle = color;
        g.lineCap = 'round';
        g.lineJoin = 'round';
        glow(g, color, dpr * 1.5);
        g.lineWidth = Math.max(px(2.5), P.laserR * 2);
        g.beginPath();
        if (pts.length >= 2) g.moveTo(pts[0], pts[1]);
        for (let k = 2; k < pts.length; k += 2) g.lineTo(pts[k], pts[k + 1]);
        g.lineTo(b.x, b.y);
        g.stroke();
        g.shadowBlur = 0;
        g.strokeStyle = '#ffffff';
        g.lineWidth = Math.max(px(1), P.laserR * 0.8);
        g.stroke();
        break;
      }
      case SHOT.missile: {
        const tr = trails.get(b.id) ?? [];
        // smoke: puffs along the recent path, oldest faintest
        g.fillStyle = st.light ? 'rgba(200,200,255,0.18)' : 'rgba(120,120,120,0.22)';
        for (let k = 0; k + 1 < tr.length - 2; k += 4) {
          const q = k / tr.length;
          g.beginPath();
          g.arc(tr[k], tr[k + 1], P.missileR * (0.5 + 0.6 * q), 0, Math.PI * 2);
          g.fill();
        }
        g.save();
        g.translate(b.x, b.y);
        g.rotate(b.rad);
        glow(g, color, dpr);
        g.fillStyle = color;
        g.strokeStyle = st.ink;
        g.lineWidth = px(1);
        const L = P.missileR * 1.45, Wd = P.missileR;
        g.beginPath();
        g.moveTo(L, 0);
        g.lineTo(L * 0.3, -Wd * 0.7);
        g.lineTo(-L, -Wd * 0.7);
        g.lineTo(-L * 0.8, 0);
        g.lineTo(-L, Wd * 0.7);
        g.lineTo(L * 0.3, Wd * 0.7);
        g.closePath();
        g.fill();
        g.stroke();
        g.restore();
        break;
      }
    }
    g.shadowBlur = 0;
    g.globalCompositeOperation = 'source-over';
  }

  /** Every projectile that is not a plain or twin bullet. */
  function shots(g: Ctx, view: View, px: (n: number) => number, dpr: number) {
    trails.record(view);
    for (const b of bulletsAt(view)) if (b.kind > SHOT.twin) shot(g, view, b, px, dpr);
  }

  /** Shield circles, after the tanks so they sit on top. */
  function shields(g: Ctx, view: View, px: (n: number) => number, tanks: (DrawnTank | null)[]) {
    const P = view.P;
    view.cur.tanks.forEach((t, i) => {
      const d = tanks[i];
      if (!d || !d.alive || t.shield <= 0) return;
      // the last second blinks
      if (t.shield < 60 && Math.floor(view.now / 100) % 2 === 0) return;
      const color = st.seat[i] ?? st.ink;
      g.save();
      if (st.light) g.globalCompositeOperation = 'lighter';
      g.globalAlpha = 0.18;
      g.fillStyle = color;
      g.beginPath();
      g.arc(d.x, d.y, P.shieldR, 0, Math.PI * 2);
      g.fill();
      g.globalAlpha = 0.85;
      g.strokeStyle = color;
      g.lineWidth = px(2);
      g.stroke();
      g.restore();
    });
  }

  /** The weapon in use, as a small mark on the turret (the page's stand-in for the original's
   * turret shapes). Called with the tank's transform: origin at its center, +x along the
   * barrel. */
  function turret(g: Ctx, P: Params, weapon: number, px: (n: number) => number) {
    if (!weapon || weapon === WEAPON.shield) return;
    g.save();
    g.fillStyle = st.face;
    g.strokeStyle = st.edge;
    g.lineWidth = px(1);
    const r = P.halfWidth * 0.62;
    g.beginPath();
    g.arc(-P.halfLength * 0.45, 0, r, 0, Math.PI * 2);
    g.fill();
    g.stroke();
    g.translate(-P.halfLength * 0.45, 0);
    icon(g, weapon, r * 0.8, st.ink, px(1.3));
    g.restore();
  }

  /** Laser sights of tanks holding a laser. */
  function sights(g: Ctx, view: View, px: (n: number) => number) {
    for (const s of view.sights ?? []) {
      const color = st.seat[s.seat] ?? st.ink;
      g.save();
      g.strokeStyle = color;
      g.globalAlpha = 0.55;
      g.lineWidth = px(1.2);
      g.setLineDash([px(2), px(5)]);
      g.beginPath();
      g.moveTo(s.pts[0], s.pts[1]);
      for (let k = 2; k < s.pts.length; k += 2) g.lineTo(s.pts[k], s.pts[k + 1]);
      g.stroke();
      g.restore();
    }
  }

  return { crates, mines, shots, shields, turret, sights, reset: () => trails.clear() };
}

/** Radians of a tank's barrel, for callers that only have the snapshot. */
export const tankRad = (angle: number) => angleRad(angle);
