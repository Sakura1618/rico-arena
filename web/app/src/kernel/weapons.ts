// Weapon and projectile codes of the kernel (rulebook v2, chapters 6 and 7), with the names
// the page shows. Codes match crates/arena-core's `weapon` and `shot` modules.
import type { Params } from './wasm';

export const WEAPON = { none: 0, twin: 1, shotgun: 2, gatling: 3, laser: 4, missile: 5, mine: 6, shield: 7 } as const;
export const SHOT = { bullet: 0, twin: 1, pellet: 2, gatling: 3, laser: 4, missile: 5, fragment: 6 } as const;

/** Display names, indexed by weapon code. */
export const WEAPON_NAME = ['', '双管', '散弹', '加特林', '激光', '追踪导弹', '地雷', '护盾'];

/** Uses of a fresh weapon (R-WPN-004 .. R-WPN-009), for the HUD's ammo bars. */
export const WEAPON_AMMO = [0, 5, 3, 20, 1, 1, 3, 0];

/** Radius of a projectile kind, kernel units. */
export function shotRadius(kind: number, P: Params): number {
  switch (kind) {
    case SHOT.pellet: return P.pelletR;
    case SHOT.gatling: return P.gatlingR;
    case SHOT.laser: return P.laserR;
    case SHOT.missile: return P.missileR;
    case SHOT.fragment: return P.fragmentR;
    default: return P.bulletR;
  }
}

/** A tank's weapon in use, 0 for none. */
export const inUse = (t: { held: number[] }) => t.held[0] ?? 0;
