// Human input, read every tick (R-TICK-001). Keyboard: 1P WASD + Space, 2P arrows + Enter;
// keys give -1, 0 or 1. Gamepads (standard mapping, from their first button press): left
// stick or d-pad, A or the right trigger fires; the first pad drives 1P, the second 2P. Analog values are multiplied by
// 1024 and rounded (R-TANK-006). A fire button produces one request per press: holding it
// does not repeat. Touch controls write into `virtualPad`.

export type Human = 'p1' | 'p2';

export interface HumanInput {
  mv: number;
  turn: number;
  fire: boolean;
  hold: boolean;
}

const KEYS: Record<Human, { up: string; down: string; left: string; right: string; fire: string[] }> = {
  p1: { up: 'KeyW', down: 'KeyS', left: 'KeyA', right: 'KeyD', fire: ['Space'] },
  p2: { up: 'ArrowUp', down: 'ArrowDown', left: 'ArrowLeft', right: 'ArrowRight', fire: ['Enter', 'NumpadEnter'] },
};
const GAME_KEYS = new Set(Object.values(KEYS).flatMap((k) => [k.up, k.down, k.left, k.right, ...k.fire]));
const DEADZONE = 0.15;

const down = new Set<string>();
const pendingFire: Record<Human, boolean> = { p1: false, p2: false };
const padWasFiring: boolean[] = [false, false];
/** On-screen controls: axes in -1..1 and a fire latch. */
export const virtualPad: Record<Human, { mv: number; turn: number; fire: boolean; holding: boolean }> = {
  p1: { mv: 0, turn: 0, fire: false, holding: false },
  p2: { mv: 0, turn: 0, fire: false, holding: false },
};

const typing = (t: EventTarget | null) =>
  (t instanceof HTMLInputElement && t.type !== 'range' && t.type !== 'checkbox') || t instanceof HTMLTextAreaElement || t instanceof HTMLSelectElement;

let installed = false;
/** Starts listening to the keyboard (once per page). */
export function installKeyboard(): void {
  if (installed) return;
  installed = true;
  addEventListener('keydown', (e) => {
    if (typing(e.target)) return;
    if (GAME_KEYS.has(e.code)) e.preventDefault();
    if (e.repeat) return;
    down.add(e.code);
    for (const who of ['p1', 'p2'] as Human[]) if (KEYS[who].fire.includes(e.code)) pendingFire[who] = true;
  });
  addEventListener('keyup', (e) => down.delete(e.code));
  addEventListener('blur', () => down.clear());
}

const axis = (neg: string, pos: string) => (down.has(pos) ? 1 : 0) - (down.has(neg) ? 1 : 0);
const dead = (v: number) => (Math.abs(v) < DEADZONE ? 0 : v);

/** Pads that pressed a button since the page opened, by Gamepad.index. Wheels, pedals and
 * headsets also show up as gamepads (without the standard mapping) and can hold an axis at
 * full deflection, so only standard pads count, and only once a button is pressed on them. */
const active = new Set<number>();

function usablePads(): Gamepad[] {
  const pads = typeof navigator !== 'undefined' && navigator.getGamepads ? navigator.getGamepads() : [];
  const standard = [...pads].filter((p): p is Gamepad => !!p && p.connected && p.mapping === 'standard');
  for (const p of standard) if (p.buttons.some((b) => b.pressed)) active.add(p.index);
  return standard.filter((p) => active.has(p.index));
}

function pad(index: number): HumanInput | null {
  const p = usablePads()[index];
  if (!p) return null;
  const b = (i: number) => !!p.buttons[i] && (p.buttons[i].pressed || p.buttons[i].value > 0.5);
  let mv = -dead(p.axes[1] ?? 0);
  let turn = dead(p.axes[0] ?? 0);
  if (b(12)) mv = 1;
  if (b(13)) mv = -1;
  if (b(14)) turn = -1;
  if (b(15)) turn = 1;
  const firing = b(0) || b(7);
  const fire = firing && !padWasFiring[index];
  padWasFiring[index] = firing;
  return { mv, turn, fire, hold: firing };
}

const clamp = (v: number) => Math.max(-1, Math.min(1, v));

/** The input of a human seat for this tick, already quantized to -1024..1024. Consumes the
 * pending fire request. */
export function readHuman(who: Human): HumanInput {
  const k = KEYS[who];
  const g = pad(who === 'p1' ? 0 : 1);
  const v = virtualPad[who];
  const mv = clamp(axis(k.down, k.up) + (g ? g.mv : 0) + v.mv);
  const turn = clamp(axis(k.left, k.right) + (g ? g.turn : 0) + v.turn);
  const fire = pendingFire[who] || (g ? g.fire : false) || v.fire;
  // the trigger held down, for the gatling (R-FIRE-001)
  const hold = fire || k.fire.some((c) => down.has(c)) || (g ? g.hold : false) || v.holding;
  pendingFire[who] = false;
  v.fire = false;
  return { mv: Math.round(mv * 1024), turn: Math.round(turn * 1024), fire, hold };
}

/** Gamepads in use (standard mapping, a button pressed), for the UI. */
export function gamepads(): number {
  return usablePads().length;
}

/** A phone or tablet with no mouse and, most likely, no keyboard. */
export const touchOnly = () =>
  typeof matchMedia !== 'undefined' && matchMedia('(pointer: coarse)').matches && !matchMedia('(any-pointer: fine)').matches;
