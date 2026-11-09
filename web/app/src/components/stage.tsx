import { WEAPON_NAME } from '../kernel/weapons';
import { useEffect, useRef, type RefObject } from 'react';
import type { Banner, View } from '../kernel/geometry';
import { makeRenderer } from '../render/themes';
import type { Renderer, ThemeName } from '../render/types';

/** Keeps a renderer of the current theme on a canvas. Switching theme replaces it; the new
 * one starts from a clean slate, as at a round start (decision 0006). */
export function useRenderer(canvas: RefObject<HTMLCanvasElement>, theme: ThemeName, round: () => number): RefObject<Renderer | null> {
  const r = useRef<Renderer | null>(null);
  useEffect(() => {
    if (!canvas.current) return;
    const next = makeRenderer(theme, canvas.current);
    r.current = next;
    next.event({ type: 'roundStart', round: round() });
    return () => {
      next.dispose();
      if (r.current === next) r.current = null;
    };
  }, [theme, canvas]);
  return r;
}

export function BannerView({ banner, paused, round }: { banner: Banner | null; paused: boolean; round: number }) {
  if (banner?.kind === 'countdown') {
    return (
      <div className="banner" data-testid="banner">
        <div className="count">{banner.seconds}</div>
      </div>
    );
  }
  if (banner?.kind === 'result') {
    return (
      <div className="banner" data-testid="banner">
        <div className="result">
          <small>第 {round + 1} 回合</small>
          <strong>{banner.text}</strong>
        </div>
      </div>
    );
  }
  if (paused) {
    return (
      <div className="banner" data-testid="banner">
        <div className="result">
          <small>暂停</small>
          <strong>按 P 继续</strong>
        </div>
      </div>
    );
  }
  return null;
}

/** A key that changes only when what the HUD shows changes, so React re-renders rarely. */
export function hudKey(v: View, scores: number[]): string {
  const b = v.banner;
  const arms = v.cur.tanks.map((t) => `${t.held.join('')}${t.shield > 0 ? 's' : ''}`).join(',');
  return [v.match.round, scores.join(','), b ? `${b.kind}:${b.kind === 'countdown' ? b.seconds : b.text}` : '', v.paused ? 'p' : '', v.match.names.join('|'), arms].join(';');
}

/** A seat's weapons for the HUD: the stored ones in order, then the shield if it is up. */
export function armsText(t: { held: number[]; ammo: number[]; shield: number } | undefined): string {
  if (!t) return '';
  const parts = t.held.filter((w) => w > 0).map((w) => WEAPON_NAME[w]);
  if (t.shield > 0) parts.push('护盾');
  return parts.join(' · ');
}
