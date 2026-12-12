import assert from "node:assert/strict";
import test from "node:test";
import {
  aligned,
  paperArea,
  areaView,
  rotateArea,
  bounds,
  distributed,
  fieldBox,
  lineEnds,
  place,
  regions,
  resized,
  snap,
  toPaper,
  toView,
} from "../src/geometry.ts";

const p2 = { w: 240, h: 320, turns: 1 };
const p0 = { w: 240, h: 96, turns: 0 };

test("P2 coordinates follow the screen even when ink extends off the paper", () => {
  const rect = { x: -6, y: 32, w: 50, h: 12 };
  assert.deepEqual(toPaper(rect, p2), { x: 32, y: 276, w: 12, h: 50 });
  for (const turns of [0, 1, 2, 3]) {
    const view = { ...p2, turns };
    assert.deepEqual(toView(toPaper(rect, view), view), rect);
  }
});

test("growing a centered P2 part number and dragging the measured ink never applies its offset twice", () => {
  const field = {
    kind: "Text",
    text: "TLV75533PDBVR",
    x: 112,
    y: 130,
    w: 60,
    h: 16,
    rotation: 270,
    center_anchor: true,
  };
  const resolved = { w: 95, h: 11 };
  const ink = fieldBox(field, p2, resolved);
  assert.deepEqual(ink, { x: 113, y: 114, w: 95, h: 11 });
  const dragged = { ...ink, x: 159, y: 67 };
  const moved = place(field, dragged, p2);
  assert.deepEqual(fieldBox(moved, p2, resolved), dragged);
  assert.deepEqual(fieldBox(moved, p2, { ...resolved, x: 0, y: 0 }), dragged);
});

test("align left and center to the printable part of P0's 18 mm window, even rotated", () => {
  const box = { x: 0, y: 0, w: 60, h: 20 };
  const margins = [1, 1, 1, 1];
  const area = [0, 0, 144, 96];
  const { effective } = regions(p0, margins, area);
  assert.deepEqual(effective, { x: 8, y: 8, w: 136, h: 80 });
  assert.equal(aligned(box, effective, 0).x, 8);
  assert.equal(aligned(box, effective, 1).x, 46);
  assert.equal(aligned(box, effective, 2).x, 84);
  assert.deepEqual(regions({ ...p0, turns: 1 }, margins, area).effective, {
    x: 8,
    y: 8,
    w: 80,
    h: 136,
  });
});

test("resizing a line moves one endpoint without turning its bounding box into ink", () => {
  for (const turns of [0, 1, 2, 3]) {
    const view = { ...p0, turns };
    const f = { kind: "Line", x: 20, y: 10, w: 50, h: 2, rotation: 90 };
    const box = fieldBox(f, view);
    const old = lineEnds(f, box, view);
    const r = resized(f, box, view, "end", 9, -12);
    assert.equal(r.field.stroke_dots, 2);
    assert.deepEqual(fieldBox(r.field, view), r.box);
    assert.deepEqual(lineEnds(r.field, r.box, view), {
      ...old,
      x2: old.x2 + 9,
      y2: old.y2 - 12,
    });
  }
});

test("resize handles keep the opposite corner and quantize codes to their actual modules", () => {
  const qr = {
    kind: "Qr",
    text: "a",
    x: 30,
    y: 25,
    w: 58,
    h: 58,
    rotation: 0,
    module_size: 2,
  };
  const measured = { w: 42, h: 42, module_size: 2 };
  const q = resized(
    qr,
    fieldBox(qr, p0, measured),
    p0,
    "nw",
    -13,
    -8,
    measured,
  );
  assert.equal(q.field.module_size, 3);
  assert.deepEqual(q.box, { x: 9, y: 4, w: 63, h: 63 });
  const bar = { ...qr, kind: "Barcode", w: 114, h: 20, rotation: 90 };
  const r = resized(bar, fieldBox(bar, p0), p0, "se", 13, 60);
  assert.equal(r.field.module_size, 3);
  assert.deepEqual(r.box, { x: 30, y: 25, w: 33, h: 171 });
  const image = { kind: "Image", x: 0, y: 0, w: 100, h: 50 };
  const scaled = resized(image, fieldBox(image, p0), p0, "nw", -20, -5);
  assert.deepEqual(scaled.box, { x: -20, y: -10, w: 120, h: 60 });
});

test("group distribution preserves layer order, outer positions and equivalent spacing", () => {
  const a = { x: 0, y: 1, w: 10, h: 10 };
  const b = { ...a, x: 15, w: 20 };
  const c = { ...a, x: 60 };
  const boxes = [c, b, a];
  assert.deepEqual(bounds(boxes), { x: 0, y: 1, w: 70, h: 10 });
  assert.deepEqual(distributed(boxes, true), [c, { ...b, x: 25 }, a]);
  const spacing = snap({ ...b, x: 26 }, [], [a, c], 2);
  assert.equal(spacing.dx, -1);
  assert.equal(spacing.guides.filter((g) => g.y1 === g.y2).length, 3);
  assert.equal(snap({ ...b, x: 29 }, [], [a, c], 2).dx, 0);
  assert.equal(snap({ ...b, x: 7 }, [{ ...a, x: 8 }], [], 2).dx, 1);
});

test("aligning a legacy barcode preserves its original quiet-zone allocation", () => {
  const f = { kind: "Barcode", text: "123", x: 20, y: 8, w: 300, h: 24 };
  const ink = { w: 171, h: 24, module_size: 3 };
  const box = fieldBox(f, p0, ink);
  assert.equal(box.x, 84);
  const moved = place(f, { ...box, x: 8 }, p0);
  assert.equal(fieldBox(moved, p0, ink).x, 8);
  assert.equal(moved.w, 300);
});

test("a fitted text frame can be resized immediately without stale preview bounds", () => {
  const f = {
    kind: "Text",
    text: "{型号}",
    x: 0,
    y: 0,
    w: 144,
    h: 96,
    detail_fields: ["品牌", "类型"],
  };
  const frame = fieldBox(f, p0);
  const moved = resized(f, frame, p0, "nw", 8, 8);
  assert.deepEqual(fieldBox(moved.field, p0, f), { x: 8, y: 8, w: 136, h: 88 });
});

test("print windows follow the rotated view, with P2 and P0 using different reading defaults", () => {
  const p0Media = { width_mm: 12, length_mm: 30 },
    p2Media = { width_mm: 40, length_mm: 30 };
  const edge = { kind: "edge", edge: "left", mm: 18 };
  assert.equal(rotateArea(edge, areaView(p0Media, "P0", 1)).edge, "top");
  assert.equal(rotateArea(edge, areaView(p2Media, "P2", 1)).edge, "left");
  assert.equal(rotateArea(edge, areaView(p2Media, "P2", 0)).edge, "bottom");
  const r = {
    kind: "rect",
    x_mm: 1.2,
    y_mm: 0.9,
    width_mm: 15.3,
    height_mm: 7.8,
  };
  assert.deepEqual(rotateArea(r, areaView(p0Media, "P0", 1)), {
    kind: "rect",
    x_mm: 3.3,
    y_mm: 1.2,
    width_mm: 7.8,
    height_mm: 15.3,
  });
  for (const turns of [0, 1, 2, 3]) {
    for (const orientation of [
      areaView(p0Media, "P0", turns),
      areaView(p2Media, "P2", turns),
    ]) {
      for (const value of [r, edge])
        assert.deepEqual(
          rotateArea(rotateArea(value, orientation), orientation, true),
          value,
        );
    }
  }
});

test("paperArea rounds clipped endpoints in canonical reading orientation regardless of canvas turn", () => {
  for (const turns of [0, 1, 2, 3]) {
    const a = { kind: "edge", edge: "left", mm: 18 };
    assert.deepEqual(
      paperArea(a, { ...p0, turns }, "P0", 203),
      [0, 0, 144, 96],
    );
    assert.deepEqual(
      paperArea(a, { ...p2, turns }, "P2", 203),
      [0, 176, 240, 144],
    );
    const r = {
      kind: "rect",
      x_mm: 0.2,
      y_mm: -1,
      width_mm: 0.2,
      height_mm: 6,
    };
    assert.deepEqual(
      paperArea(r, { ...p2, turns }, "P2", 203),
      [0, 317, 40, 1],
    );
  }
});

test("successive module changes use the live size while preview is in flight", () => {
  const code = {
    kind: "Qr",
    text: "A",
    x: 5,
    y: 7,
    w: 42,
    h: 42,
    module_size: 2,
    center_anchor: true,
  };
  const measured = { ...code };
  const resizedOnce = resized(
    code,
    fieldBox(code, p0, measured),
    p0,
    "se",
    21,
    21,
    measured,
  );
  const live = fieldBox(resizedOnce.field, p0, measured);
  assert.deepEqual(live, { x: 5, y: 7, w: 63, h: 63 });
  const next = resized(resizedOnce.field, live, p0, "se", 21, 21, measured);
  assert.equal(next.field.module_size, 4);
  assert.equal(next.box.w, 84);
});
