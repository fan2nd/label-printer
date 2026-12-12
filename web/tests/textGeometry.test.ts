import assert from "node:assert/strict";
import test from "node:test";
import { textGeometry, type EditLine } from "../src/textGeometry.ts";

const p0 = { w: 240, h: 96, turns: 0 };
const p2 = { w: 240, h: 320, turns: 1 };

test("centered P2 text uses measured glyph advances after opposing rotations", () => {
  const row: EditLine = {
    start: 0,
    end: 3,
    size: 12,
    rect: [112, 148, 12, 24],
    carets: [0, 0.5, 0.75, 1],
  };
  const g = textGeometry([row], 270, p2, "中3V");
  assert.deepEqual(g.caret(1), { x1: 160, y1: 112, x2: 160, y2: 124 });
  assert.equal(g.hit({ x: 157, y: 113 }), 1);
  assert.deepEqual(g.selection(3, 1), [{ x: 160, y: 112, w: 12, h: 12 }]);
});

test("hit testing and selection follow each physical printing direction", () => {
  const source = { start: 0, end: 2, size: 12, carets: [0, 0.6, 1] };
  for (const [rotation, w, h, selected] of [
    [0, 20, 10, { x: 32, y: 8, w: 8, h: 10 }],
    [90, 10, 20, { x: 20, y: 20, w: 10, h: 8 }],
    [180, 20, 10, { x: 20, y: 8, w: 8, h: 10 }],
    [270, 10, 20, { x: 20, y: 8, w: 10, h: 8 }],
  ] as const) {
    const line: EditLine = { ...source, rect: [20, 8, w, h] };
    assert.deepEqual(textGeometry([line], rotation, p0, "A1").selection(1, 2), [
      selected,
    ]);
    for (const turns of [0, 1, 2, 3]) {
      const g = textGeometry([line], rotation, { ...p0, turns }, "A1");
      for (const index of [0, 1, 2]) {
        const c = g.caret(index);
        assert.equal(
          g.hit({ x: (c.x1 + c.x2) / 2, y: (c.y1 + c.y2) / 2 }),
          index,
        );
      }
    }
  }
});

test("soft breaks use the next row, vertical moves respect centered line widths", () => {
  const g = textGeometry(
    [
      {
        start: 0,
        end: 4,
        size: 12,
        rect: [10, 10, 24, 10],
        carets: [0, 0.25, 0.5, 0.75, 1],
      },
      {
        start: 4,
        end: 6,
        size: 12,
        rect: [16, 22, 12, 10],
        carets: [0, 0.5, 1],
      },
    ],
    0,
    p0,
    "CW32L0",
  );
  assert.deepEqual(g.caret(4), { x1: 16, y1: 22, x2: 16, y2: 32 });
  assert.equal(g.vertical(2, 1), 5);
  assert.equal(g.vertical(6, -1), 3);
  assert.equal(g.hit({ x: 8, y: 23 }), 4);
  assert.deepEqual(g.selection(2, 5), [
    { x: 22, y: 10, w: 12, h: 10 },
    { x: 16, y: 22, w: 6, h: 10 },
  ]);
});

test("an Up arrow never gets stuck at a shared soft-wrap boundary", () => {
  const g = textGeometry(
    [
      { start: 0, end: 2, size: 12, rect: [4, 2, 24, 12], carets: [0, 0.5, 1] },
      {
        start: 2,
        end: 4,
        size: 12,
        rect: [4, 16, 24, 12],
        carets: [0, 0.5, 1],
      },
    ],
    0,
    p0,
    "稳压芯片",
  );
  assert.equal(g.caret(g.vertical(4, -1)).y1, 2);
  assert.equal(g.caret(g.vertical(1, 1)).y1, 16);
});

test("hard breaks, empty lines and trimmed gaps retain UTF-16 positions", () => {
  const g = textGeometry(
    [
      { start: 0, end: 1, size: 12, rect: [15, 0, 10, 10], carets: [0, 1] },
      { start: 2, end: 2, size: 12, rect: [0, 12, 40, 12], carets: [0.5] },
      { start: 5, end: 6, size: 12, rect: [15, 26, 10, 10], carets: [0, 1] },
      { start: 7, end: 7, size: 12, rect: [0, 38, 40, 12], carets: [0.5] },
    ],
    0,
    p0,
    "A\n\n  B\n",
  );
  assert.equal(g.hit({ x: 24, y: 19 }), 2);
  assert.deepEqual(g.caret(3), g.caret(2));
  assert.deepEqual(g.caret(4), g.caret(5));
  assert.deepEqual(g.caret(7), { x1: 20, y1: 38, x2: 20, y2: 50 });
  assert.deepEqual(g.selection(2, 3), [{ x: 20, y: 12, w: 1, h: 12 }]);
});

test("UTF-16 hit targets never split emoji or combining marks", () => {
  const g = textGeometry(
    [
      {
        start: 0,
        end: 5,
        size: 14,
        rect: [5, 4, 40, 12],
        carets: [0, 0.1, 0.25, 0.5, 0.75, 1],
      },
    ],
    0,
    p0,
    "e\u0301😀X",
  );
  assert.equal(g.hit({ x: 9, y: 5 }), 0);
  assert.equal(g.hit({ x: 26, y: 5 }), 4);
  assert.deepEqual(g.selection(1, 3), [{ x: 5, y: 4, w: 30, h: 12 }]);
});
