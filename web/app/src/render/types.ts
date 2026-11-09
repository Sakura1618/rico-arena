import type { GameEvent, Layout, View } from '../kernel/geometry';

/** A theme's canvas renderer: draws the board, tanks, bullets and effects. Page structure
 * and controls are shared React components; a theme is design tokens plus one of these. */
export interface Renderer {
  frame(view: View): void;
  event(e: GameEvent): void;
  /** Where the board sits on the canvas, for overlays and tests. */
  layout(): Layout;
  dispose(): void;
}

export type ThemeName = 'blueprint' | 'neon' | 'diorama';

export interface RendererOptions {
  /** Reads a design token (CSS custom property without the leading dashes). */
  tok: (name: string) => string;
  reducedMotion: boolean;
}

export type RendererFactory = (canvas: HTMLCanvasElement, o: RendererOptions) => Renderer;

/** Fits the board into a canvas, leaving `margin` CSS pixels around it. */
export function fitBoard(cols: number, rows: number, cell: number, W: number, H: number, margin: number, dy = 0) {
  // a canvas not laid out yet can be smaller than its margins: the scale must stay positive,
  // or the renderers' grid loops would never end
  const m = Math.min(margin, W / 4, H / 4);
  const S = Math.max(1e-6, Math.min((W - 2 * m) / (cols * cell), (H - 2 * m) / (rows * cell)));
  return { S, ox: (W - cols * cell * S) / 2, oy: (H - rows * cell * S) / 2 + dy };
}

/** Sizes the canvas's backing store to its displayed size times the device pixel ratio;
 * true when that changed. */
export function sizeCanvas(canvas: HTMLCanvasElement, cur: { W: number; H: number; dpr: number }): boolean {
  const r = canvas.getBoundingClientRect();
  const dpr = devicePixelRatio || 1;
  const w = Math.max(1, Math.round(r.width * dpr));
  const h = Math.max(1, Math.round(r.height * dpr));
  cur.dpr = dpr;
  if (w === cur.W && h === cur.H) return false;
  cur.W = canvas.width = w;
  cur.H = canvas.height = h;
  return true;
}
