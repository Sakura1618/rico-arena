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
    const switched = r.current !== null;
    r.current?.dispose();
    r.current = next;
    next.event({ type: 'roundStart', round: round(), switched });
    return () => {
      next.dispose();
      if (r.current === next) r.current = null;
    };
    // the round is read once per switch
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
  return [v.match.round, scores.join(','), b ? `${b.kind}:${b.kind === 'countdown' ? b.seconds : b.text}` : '', v.paused ? 'p' : '', v.match.names.join('|')].join(';');
}
