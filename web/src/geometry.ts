import type { Obj } from "./api";

export type Rect = { x: number; y: number; w: number; h: number };
export type View = { w: number; h: number; turns: number };
export type Guide = { x1: number; y1: number; x2: number; y2: number };

// Rectangles refer to dot boundaries. A 1-dot object at x=0 ends at x=1.
export function toView({ x, y, w, h }: Rect, v: View): Rect {
  switch (v.turns) {
    case 1:
      return { x: v.h - y - h, y: x, w: h, h: w };
    case 2:
      return { x: v.w - x - w, y: v.h - y - h, w, h };
    case 3:
      return { x: y, y: v.w - x - w, w: h, h: w };
    default:
      return { x, y, w, h };
  }
}

export function sheet(v: View): Rect {
  return { x: 0, y: 0, w: v.turns % 2 ? v.h : v.w, h: v.turns % 2 ? v.w : v.h };
}

export function toPaper(r: Rect, v: View): Rect {
  return toView(r, { ...sheet(v), turns: (4 - v.turns) % 4 });
}

function odd(f: Obj, v: View) {
  return ((f.rotation ?? 0) / 90 + v.turns) % 2 === 1;
}

// Some older templates allocate a code box including its quiet zone.
// Rust centers the ink inside that allocation before applying rotation.
function legacyInset(f: Obj, w: number, h: number) {
  if (f.module_size != null || (f.kind !== "Qr" && f.kind !== "Barcode"))
    return { dx: 0, dy: 0 };
  return {
    dx: Math.floor(Math.max(0, f.w - w) / 2),
    dy: Math.floor(Math.max(0, f.h - h) / 2),
  };
}

export function fieldBox(f: Obj, v: View, resolved?: Obj): Rect {
  // Positions follow the live gesture. Only measured content needs the server's dimensions.
  const measured =
    ["Text", "Qr", "Barcode"].includes(f.kind) &&
    !f.auto_size &&
    !f.detail_fields?.length &&
    (f.text || (f.kind === "Text" && resolved?.text)) &&
    resolved;
  let { w, h } = measured || f;
  // Module counts only change with contents. Let a fresh module size or
  // barcode height take effect before the next measured raster arrives.
  if (
    measured &&
    measured.module_size &&
    f.module_size &&
    (f.kind === "Qr" || f.kind === "Barcode")
  ) {
    w = Math.round(measured.w / measured.module_size) * f.module_size;
    h = f.kind === "Qr" ? w : f.h;
  }
  const swapped = (f.rotation ?? 0) % 180 !== 0;
  const shift = (orig: number, actual: number) =>
    f.center_anchor ? Math.floor((orig - actual) / 2) : 0;
  const { dx, dy } = legacyInset(f, w, h);
  const x = f.x + dx + shift(swapped ? f.h : f.w, swapped ? h : w);
  const y = f.y + dy + shift(swapped ? f.w : f.h, swapped ? w : h);
  return toView({ x, y, w: swapped ? h : w, h: swapped ? w : h }, v);
}

export function place(f: Obj, box: Rect, v: View): Obj {
  const { x, y } = toPaper(box, v);
  const w = odd(f, v) ? box.h : box.w,
    h = odd(f, v) ? box.w : box.h;
  const { dx, dy } = legacyInset(f, w, h);
  return {
    ...f,
    x: Math.round(x) - dx,
    y: Math.round(y) - dy,
    ...(f.center_anchor ? { w, h } : {}),
  };
}

export function regions(
  v: View,
  margins: number[],
  area?: number[],
  dpi = 203,
) {
  const [l, r, t, b] = margins.map((mm) => Math.round((mm * dpi) / 25.4));
  const safe = toView(
    { x: l, y: t, w: Math.max(0, v.w - l - r), h: Math.max(0, v.h - t - b) },
    v,
  );
  const paper = sheet(v);
  const print = area
    ? toView({ x: area[0], y: area[1], w: area[2], h: area[3] }, v)
    : paper;
  const x = Math.max(print.x, safe.x),
    y = Math.max(print.y, safe.y);
  const w = Math.max(0, Math.min(print.x + print.w, safe.x + safe.w) - x);
  const h = Math.max(0, Math.min(print.y + print.h, safe.y + safe.h) - y);
  // Advisory margins may consume the full range. Keep its actual center in that case.
  const effective = w && h ? { x, y, w, h } : print;
  return { sheet: paper, safe, area: print, effective };
}

export function bounds(boxes: Rect[]): Rect {
  if (!boxes.length) return { x: 0, y: 0, w: 0, h: 0 };
  const x = Math.min(...boxes.map((b) => b.x)),
    y = Math.min(...boxes.map((b) => b.y));
  return {
    x,
    y,
    w: Math.max(...boxes.map((b) => b.x + b.w)) - x,
    h: Math.max(...boxes.map((b) => b.y + b.h)) - y,
  };
}

export function aligned(box: Rect, target: Rect, index: number): Rect {
  const axis = index < 3 ? "x" : "y",
    span = index < 3 ? "w" : "h";
  return {
    ...box,
    [axis]:
      target[axis] + Math.round(((target[span] - box[span]) * (index % 3)) / 2),
  };
}

export function distributed(boxes: Rect[], horizontal: boolean): Rect[] {
  const axis = horizontal ? "x" : "y",
    span = horizontal ? "w" : "h";
  const output = boxes.map((b) => ({ ...b }));
  if (output.length < 3) return output;
  const order = [...output].sort((a, b) => a[axis] - b[axis]);
  const first = order[0],
    last = order[order.length - 1];
  const space =
    last[axis] +
    last[span] -
    first[axis] -
    order.reduce((sum, b) => sum + b[span], 0);
  const gap = space / (order.length - 1);
  let cursor = first[axis] + first[span];
  for (const r of order.slice(1, -1)) {
    cursor += gap;
    r[axis] = Math.round(cursor);
    cursor += r[span];
  }
  return output;
}

function thickness(f: Obj) {
  return f.diagonal ? f.stroke_dots : Math.min(f.w, f.h);
}

export function lineEnds(f: Obj, box: Rect, v: View): Guide {
  const inset = thickness(f) / 2;
  const rising = (f.diagonal === "up") !== odd(f, v);
  const top = box.y + inset,
    bottom = box.y + box.h - inset;
  return {
    x1: box.x + inset,
    y1: rising ? bottom : top,
    x2: box.x + box.w - inset,
    y2: rising ? top : bottom,
  };
}

function resizeLine(
  f: Obj,
  box: Rect,
  v: View,
  handle: string,
  dx: number,
  dy: number,
) {
  const stroke = thickness(f);
  let r: Rect;
  let diagonal = f.diagonal ?? "down";
  if (handle === "start" || handle === "end") {
    let { x1, y1, x2, y2 } = lineEnds(f, box, v);
    if (handle === "start") {
      x1 += dx;
      y1 += dy;
    } else {
      x2 += dx;
      y2 += dy;
    }
    r = {
      x: Math.min(x1, x2) - stroke / 2,
      y: Math.min(y1, y2) - stroke / 2,
      w: Math.abs(x2 - x1) + stroke,
      h: Math.abs(y2 - y1) + stroke,
    };
    const rising = (x2 - x1) * (y2 - y1) < 0;
    diagonal = rising !== odd(f, v) ? "up" : "down";
  } else {
    // Width/height entries keep the frame origin (not a diagonal endpoint) fixed.
    r = {
      ...box,
      w: Math.max(stroke, box.w + dx),
      h: Math.max(stroke, box.h + dy),
    };
  }
  const field = place(f, r, v);
  field.w = odd(f, v) ? r.h : r.w;
  field.h = odd(f, v) ? r.w : r.h;
  field.stroke_dots = stroke;
  field.diagonal = diagonal;
  return { field, box: r };
}

// Scale from the original box, not from the rounded dimensions of the previous frame.
export function resized(
  f: Obj,
  box: Rect,
  v: View,
  handle: string,
  dx: number,
  dy: number,
  resolved?: Obj,
): { field: Obj; box: Rect } {
  dx = Math.round(dx);
  dy = Math.round(dy);
  if (f.kind === "Line") return resizeLine(f, box, v, handle, dx, dy);
  if (f.kind === "Text" && !f.auto_size && !f.detail_fields?.length)
    return { field: f, box };
  const left = handle.includes("w"),
    right = handle.includes("e"),
    top = handle.includes("n"),
    bottom = handle.includes("s");
  const dw = left ? -dx : right ? dx : 0,
    dh = top ? -dy : bottom ? dy : 0;
  const swapped = odd(f, v);
  let w = box.w + dw,
    h = box.h + dh;
  const next = { ...f };
  if (f.kind === "Image") {
    const scale =
      Math.abs(dw / box.w) >= Math.abs(dh / box.h) ? w / box.w : h / box.h;
    const factor = Math.min(
      Math.max(scale, 1 / box.w, 1 / box.h),
      (swapped ? 384 : 1600) / box.w,
      (swapped ? 1600 : 384) / box.h,
    );
    w = box.w * factor;
    h = box.h * factor;
  } else if (f.kind === "Qr" || f.kind === "Barcode") {
    const size = f.module_size ?? resolved?.module_size ?? 1;
    const columns = Math.max(1, Math.round((swapped ? box.h : box.w) / size));
    const delta =
      f.kind === "Qr"
        ? Math.abs(dw) >= Math.abs(dh)
          ? dw
          : dh
        : swapped
          ? dh
          : dw;
    const module = Math.max(
      1,
      Math.min(384, Math.round(size + delta / columns)),
    );
    next.module_size = module;
    if (f.kind === "Qr" || !swapped) w = module * columns;
    if (f.kind === "Qr" || swapped) h = module * columns;
  }
  w = Math.max(1, Math.round(w));
  h = Math.max(1, Math.round(h));
  const r = {
    x: box.x + Math.round((box.w - w) * (left ? 1 : right ? 0 : 0.5)),
    y: box.y + Math.round((box.h - h) * (top ? 1 : bottom ? 0 : 0.5)),
    w,
    h,
  };
  next.w = swapped ? h : w;
  next.h = swapped ? w : h;
  return { field: place(next, r, v), box: r };
}

// Project each axis independently so an x guide can come from a different object than a y guide.
function snapAxis(
  box: Rect,
  targets: Rect[],
  others: Rect[],
  tolerance: number,
  horizontal: boolean,
) {
  const pos = horizontal ? "x" : "y",
    size = horizontal ? "w" : "h",
    cross = horizontal ? "y" : "x",
    breadth = horizontal ? "h" : "w";
  const guide = (a: number, b: number, c: number, d: number): Guide =>
    horizontal
      ? { x1: a, y1: b, x2: c, y2: d }
      : { x1: b, y1: a, x2: d, y2: c };
  let distance = Infinity,
    delta = 0,
    guides: Guide[] = [];
  function consider(offset: number, lines: Guide[]) {
    if (Math.abs(offset) > tolerance || Math.abs(offset) >= distance) return;
    distance = Math.abs(offset);
    delta = Math.round(offset);
    guides = lines;
  }
  for (const ref of [...targets, ...others]) {
    // Edges align with edges. Centers align with centers.
    for (const [from, to] of [
      [0, 0],
      [1, 1],
      [0.5, 0.5],
      [0, 1],
      [1, 0],
    ]) {
      const anchor = ref[pos] + ref[size] * to;
      const offset = anchor - box[pos] - box[size] * from;
      if (Math.abs(offset) > tolerance) continue;
      consider(offset, [
        guide(
          anchor,
          Math.min(box[cross], ref[cross]),
          anchor,
          Math.max(box[cross] + box[breadth], ref[cross] + ref[breadth]),
        ),
      ]);
    }
  }
  // Only immediate neighbors on the same row or column define repeated gaps.
  const neighbors = others
    .filter(
      (b) =>
        b[cross] < box[cross] + box[breadth] &&
        box[cross] < b[cross] + b[breadth],
    )
    .sort((a, b) => a[pos] - b[pos]);
  const mid = box[cross] + box[breadth] / 2;
  const gap = (a: number, b: number) => guide(a, mid, b, mid);
  for (let i = 1; i < neighbors.length; ++i) {
    const a = neighbors[i - 1],
      b = neighbors[i];
    const start = a[pos] + a[size],
      end = b[pos],
      space = end - start;
    if (space <= 0) continue;
    const between = (space - box[size]) / 2;
    if (between >= 0)
      consider(start + between - box[pos], [
        gap(start, start + between),
        gap(end - between, end),
      ]);
    const before = a[pos] - space,
      after = b[pos] + b[size];
    consider(before - box[size] - box[pos], [
      gap(before, a[pos]),
      gap(start, end),
    ]);
    consider(after + space - box[pos], [
      gap(start, end),
      gap(after, after + space),
    ]);
  }
  return { delta, guides };
}

export function snap(
  box: Rect,
  targets: Rect[],
  others: Rect[],
  tolerance: number,
) {
  const x = snapAxis(box, targets, others, tolerance, true);
  const y = snapAxis(box, targets, others, tolerance, false);
  return { dx: x.delta, dy: y.delta, guides: [...x.guides, ...y.guides] };
}

// Print ranges are persisted in the model's reading orientation, unlike
// physical element coordinates. Keep the millimetre values until rendering.
export function areaView(media: Obj, model: string, turns: number): View {
  const reading = model === "P2" ? 1 : 0;
  const { w, h } = sheet({
    w: media.length_mm,
    h: media.width_mm,
    turns: reading,
  });
  return { w, h, turns: (turns + 4 - reading) % 4 };
}

export function rotateArea(area: Obj, view: View, inverse = false): Obj {
  if (area.kind === "edge") {
    const edges = ["left", "top", "right", "bottom"];
    const turn = inverse ? 4 - view.turns : view.turns;
    return { ...area, edge: edges[(edges.indexOf(area.edge) + turn) % 4] };
  }
  if (area.kind !== "rect") return { ...area };
  const { x, y, w, h } = (inverse ? toPaper : toView)(
    { x: area.x_mm, y: area.y_mm, w: area.width_mm, h: area.height_mm },
    view,
  );
  return {
    kind: "rect",
    x_mm: Number(x.toFixed(10)),
    y_mm: Number(y.toFixed(10)),
    width_mm: w,
    height_mm: h,
  };
}

// Mirror Rust PrintArea::reading_rect: round both endpoints, not the width.
// This gives the same clipping edge during live edits as in the committed preview.
export function paperArea(
  area: Obj,
  view: View,
  model: string,
  dpi: number,
): number[] {
  const reading = { ...view, turns: model === "P2" ? 1 : 0 };
  const total = sheet(reading);
  const dots = (mm: number, limit: number) =>
    Math.max(0, Math.min(limit, Math.round((mm * dpi) / 25.4)));
  const rect = { ...total };
  if (area.kind === "edge") {
    const { edge, mm } = area;
    if (edge === "left" || edge === "right") {
      rect.w = dots(mm, total.w);
      if (edge === "right") rect.x = total.w - rect.w;
    } else {
      rect.h = dots(mm, total.h);
      if (edge === "bottom") rect.y = total.h - rect.h;
    }
  } else if (area.kind === "rect") {
    rect.x = dots(area.x_mm, total.w);
    rect.y = dots(area.y_mm, total.h);
    rect.w = dots(area.x_mm + area.width_mm, total.w) - rect.x;
    rect.h = dots(area.y_mm + area.height_mm, total.h) - rect.y;
  }
  const { x, y, w, h } = toPaper(rect, reading);
  return [x, y, w, h];
}
