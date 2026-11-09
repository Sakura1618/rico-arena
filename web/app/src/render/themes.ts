import { blueprint } from './blueprint';
import { diorama } from './diorama';
import { neon } from './neon';
import type { Renderer, RendererFactory, ThemeName } from './types';

export const THEMES: { name: ThemeName; label: string; blurb: string; factory: RendererFactory }[] = [
  { name: 'blueprint', label: '蓝图', blurb: '工程制图：铅笔弹道、修订标注', factory: blueprint },
  { name: 'neon', label: '霓虹', blurb: '夜间街机：灯管、火花、拖尾', factory: neon },
  { name: 'diorama', label: '沙盘', blurb: '桌面玩具：木块、珐琅、纸屑', factory: diorama },
];

export const themeLabel = (t: ThemeName) => THEMES.find((x) => x.name === t)!.label;

/** Reads a token from the document root, where the active theme's tokens live. */
export function tok(name: string): string {
  return getComputedStyle(document.documentElement).getPropertyValue(`--${name}`).trim();
}

export function makeRenderer(theme: ThemeName, canvas: HTMLCanvasElement): Renderer {
  const t = THEMES.find((x) => x.name === theme) ?? THEMES[0];
  return t.factory(canvas, { tok, reducedMotion: matchMedia('(prefers-reduced-motion: reduce)').matches });
}
