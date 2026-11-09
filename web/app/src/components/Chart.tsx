// A line chart (uPlot) coloured from the active theme's tokens.
import { useEffect, useRef } from 'react';
import uPlot from 'uplot';
import { tok } from '../render/themes';
import { useTheme } from '../state';

export interface Series {
  label: string;
  /** A theme token for the colour, such as `seat-1` or `accent`. */
  color: string;
  /** Draw points only (sparse series such as evaluations). */
  points?: boolean;
  scale?: string;
}

interface Props {
  title: string;
  xLabel: string;
  series: Series[];
  /** data[0] is x; data[i + 1] belongs to series[i]; nulls leave gaps. */
  data: (number | null)[][];
  height?: number;
  yRange?: [number, number];
  testId?: string;
}

export function Chart({ title, xLabel, series, data, height = 220, yRange, testId }: Props) {
  const box = useRef<HTMLDivElement>(null);
  const plot = useRef<uPlot | null>(null);
  const theme = useTheme();

  // (re)build when the theme or the series change
  useEffect(() => {
    if (!box.current) return;
    const fg = tok('fg-soft'), line = tok('line'), font = `11px ${tok('font-mono')}`;
    const axis = { stroke: fg, grid: { stroke: line, width: 1 }, ticks: { stroke: line, width: 1 }, font };
    const opts: uPlot.Options = {
      width: box.current.clientWidth || 400,
      height,
      title,
      legend: { show: true },
      cursor: { drag: { x: true, y: false } },
      scales: { x: { time: false }, y: yRange ? { range: yRange } : {} },
      axes: [
        { ...axis, label: xLabel, labelFont: font },
        { ...axis, size: 56 },
        // one more axis, on the right, for each extra scale
        ...[...new Set(series.map((s) => s.scale).filter((s): s is string => !!s))].map((scale) => ({ ...axis, scale, side: 1 as const, size: 56, grid: { show: false } })),
      ],
      series: [
        { label: xLabel },
        ...series.map((s) => ({
          label: s.label,
          stroke: tok(s.color),
          width: 1.6,
          points: s.points ? { show: true, size: 6, fill: tok(s.color) } : { show: false },
          paths: s.points ? () => null : undefined,
          spanGaps: !s.points,
          scale: s.scale ?? 'y',
        })),
      ],
    };
    plot.current = new uPlot(opts, data as uPlot.AlignedData, box.current);
    const ro = new ResizeObserver(() => {
      if (box.current && plot.current) plot.current.setSize({ width: box.current.clientWidth, height });
    });
    ro.observe(box.current);
    return () => {
      ro.disconnect();
      plot.current?.destroy();
      plot.current = null;
    };
    // data updates go through setData below
  }, [theme, title, xLabel, height, JSON.stringify(series), JSON.stringify(yRange)]);

  useEffect(() => {
    plot.current?.setData(data as uPlot.AlignedData);
  }, [data]);

  return <div className="chart" ref={box} data-testid={testId} />;
}
