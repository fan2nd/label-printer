import { sheet, toPaper, toView, type Rect, type View } from "./geometry.ts";

export type EditLine = {
  start: number;
  end: number;
  rect: [number, number, number, number];
  carets: number[];
  size: number;
};

const graphemes = new Intl.Segmenter(undefined, { granularity: "grapheme" });

// Equal distances prefer the later stop. At a soft wrap the same UTF-16
// offset belongs to both rows, and its caret goes on the following row.
function nearest<T>(items: T[], distance: (item: T) => number): T {
  return items.reduce((a, b) => (distance(a) < distance(b) ? a : b));
}

export function textGeometry(
  lines: EditLine[],
  rotation: number,
  view: View,
  text: string,
) {
  // Undo the element rotation once. Work in reading order for all line and
  // character comparisons, then apply the combined rotation for display.
  const reading = { ...view, turns: (4 - rotation / 90) % 4 };
  const display = {
    ...sheet(reading),
    turns: (view.turns + rotation / 90) % 4,
  };
  const boundaries = new Set([text.length]);
  for (const part of graphemes.segment(text)) boundaries.add(part.index);
  const rows = lines.map(({ start, end, rect: [x, y, w, h], carets }, i) => {
    const box = toView({ x, y, w, h }, reading);
    const stops = [];
    for (let index = start; index <= end; index++) {
      if (boundaries.has(index))
        stops.push({ index, x: box.x + box.w * carets[index - start] });
    }
    return { ...box, i, start, end, stops };
  });
  type Row = (typeof rows)[number];
  function locate(index: number) {
    const row = nearest(rows, (r) =>
      Math.max(0, r.start - index, index - r.end),
    );
    const stop = nearest(row.stops, (s) => Math.abs(s.index - index));
    return { row, x: stop.x };
  }
  function atX(row: Row, x: number) {
    // Trailing spaces can share the same position in a tight ink box.
    if (x < row.stops[0].x) return row.stops[0].index;
    return nearest(row.stops, (s) => Math.abs(s.x - x)).index;
  }
  function hit(p: { x: number; y: number }) {
    const { x, y } = toPaper({ ...p, w: 0, h: 0 }, display);
    const row = nearest(rows, (r) => Math.max(0, r.y - y, y - r.y - r.h));
    return atX(row, x);
  }
  function vertical(index: number, delta: number) {
    const { row, x } = locate(index);
    const target = rows[row.i + delta];
    if (!target) return delta < 0 ? 0 : text.length;
    const next = atX(target, x);
    // The last offset of a soft-wrapped row would place the caret at the
    // start of the following row, possibly trapping an Up arrow there.
    if (next === rows[target.i + 1]?.start && target.stops.length > 1)
      return target.stops.at(-2)!.index;
    return next;
  }
  function caret(index: number) {
    const { row, x } = locate(index);
    const r = toView({ x, y: row.y, w: 0, h: row.h }, display);
    return { x1: r.x, y1: r.y, x2: r.x + r.w, y2: r.y + r.h };
  }
  function selection(start: number, end: number): Rect[] {
    if (start === end) return [];
    const from = Math.min(start, end),
      to = Math.max(start, end);
    const rects: Rect[] = [];
    for (const r of rows) {
      if (to <= (r.i ? r.start : 0)) break;
      if (from >= (rows[r.i + 1]?.start ?? text.length)) continue;
      let left = r.stops[0].x,
        right = left;
      for (const stop of r.stops) {
        if (stop.index <= from) left = stop.x;
        right = stop.x;
        if (stop.index >= to) break;
      }
      // A selected newline or a trimmed space has no ink, but still needs
      // a visible selection marker.
      rects.push(
        toView(
          {
            x: Math.min(left, right),
            y: r.y,
            w: Math.max(1, Math.abs(right - left)),
            h: r.h,
          },
          display,
        ),
      );
    }
    return rects;
  }
  return { hit, caret, selection, vertical };
}
