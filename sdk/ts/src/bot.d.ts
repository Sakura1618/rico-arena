// What a JavaScript or TypeScript bot sees. A bot is one script file defining `decide`
// (and optionally `start`); it runs in its own context with no imports, no `require`,
// no `process` and no `eval`, in strict mode. Work is metered with gas: a decision that
// runs out is skipped and the previous action holds. `Date.now()` and `performance.now()`
// advance with the gas spent and `Math.random()` is seeded per game, so a game replays
// exactly on the same Node version. TypeScript is accepted when it only uses erasable
// syntax (types, interfaces; no enums or namespaces).
import type { Start, State, params, Phase, Mode } from './protocol.ts';

/** The start message, field names in camelCase; 64-bit fields arrive as decimal strings. */
export type Game = Omit<Start, 'rulesHash' | 'seed'> & { rulesHash: string; seed: string };
/** One decision's view; `tanks` has `players` entries and `bullets` only those in flight. */
export type View = State;
/** move and turn: integers in -1024..=1024 (anything else forfeits the game). */
export interface Act { move: number; turn: number; fire?: boolean; special?: boolean }

declare global {
  /** Generated constants: kernel parameters (kernel units), phases and modes. */
  const rico: { apiVersion: number; params: typeof params; Phase: typeof Phase; Mode: typeof Mode };
  /** Leaves a line in the game log (256 characters kept per call). */
  function log(text: unknown): void;
}
