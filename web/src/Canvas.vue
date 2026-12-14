<script setup lang="ts">
import {
  computed,
  nextTick,
  onMounted,
  onUnmounted,
  onBeforeUnmount,
  ref,
  shallowRef,
  watch,
} from "vue";
import { useViewport, type Point } from "./useViewport";
import type { Obj } from "./api";
import { useInlineText } from "./useInlineText";
import type { PreviewDraft } from "./usePreview";
import { newField, tools, contentHints as hints } from "./tools";
import {
  bounds,
  fieldBox,
  lineEnds,
  place,
  type regions,
  resized,
  snap,
  toPaper,
  type Rect,
  type View,
  type Guide,
} from "./geometry";

const p = defineProps<{
  template: Obj;
  art?: Obj;
  turns: number;
  selected: number;
  selection: number[];
  areas: ReturnType<typeof regions>;
  focus: boolean;
  guide: boolean;
  showArea: boolean;
  values: Obj;
  pending: boolean;
  pageIndex: number;
  previewError?: string;
  snap?: boolean;
}>();
const emit = defineEmits<{
  pick: [i: number, extend?: boolean];
  select: [indices: number[]];
  remove: [i: number];
  change: [changes: { i: number; patch: Obj }[]];
  insert: [kind: string, x: number, y: number];
  text: [i: number, value: string];
  preview: [edit?: PreviewDraft];
  rotate: [];
  drawLine: [field: Obj];
}>();

type Layer = { i: number; field: Obj; box: Rect; item?: Obj };
const view = computed<View>(() => ({
  w: p.template.media.printable_length_dots,
  h: p.template.media.printable_width_dots,
  turns: p.turns,
}));
const dpi = computed(() => p.template.media.dpi);
const radius = computed(() => {
  const cut = p.template.media.cut;
  // Unmeasured corners use a visual 1 mm radius; this never changes the print raster.
  return cut?.rounded === false
    ? 0
    : cut?.radius_dots || Math.round(dpi.value / 25.4);
});
const {
  surface,
  viewport,
  page,
  turn,
  ruler,
  zoom,
  pan,
  scale,
  origin,
  world,
  screen,
  pointer,
  dots,
  fitPage,
  magnify,
  wheel,
  horizontal,
  vertical,
} = useViewport(view, dpi);
const resolved = computed<Map<string, Obj>>(
  () => new Map((p.art?.items ?? []).map((item: Obj) => [item.field.id, item])),
);
const layers = computed<Layer[]>(() =>
  p.template.elements.map((field: Obj, i: number) => {
    const match = resolved.value.get(field.id);
    return {
      i,
      field,
      box: fieldBox(field, view.value, match?.field),
      item: match,
    };
  }),
);
const draft = shallowRef<Layer[]>([]);
const drawing = shallowRef<Layer>();
const shown = computed(() =>
  layers.value.map(
    (l) => draft.value.find((d) => d.field.id === l.field.id) ?? l,
  ),
);
const selected = computed(() =>
  shown.value.filter((x) => p.selection.includes(x.i)),
);
const single = computed(() =>
  selected.value.length === 1 ? selected.value[0] : undefined,
);
const frame = computed(() =>
  selected.value.length ? bounds(selected.value.map((l) => l.box)) : undefined,
);
const guides = shallowRef<Guide[]>([]);
const marquee = shallowRef<Rect>();
const space = ref(false),
  armed = ref(false),
  panning = ref(false);
function bitmapRect(l: Layer) {
  const { x, y, w, h } = toPaper(l.box, view.value);
  if (l.item?.overflow) {
    // The drag handles follow the box, but the raster may extend past it.
    const f = l.item.field;
    const [width, height] = f.rotation % 180 ? [f.h, f.w] : [f.w, f.h];
    return {
      x: x + Math.floor((w - width) / 2),
      y: y + Math.floor((h - height) / 2),
      width,
      height,
    };
  }
  return { x, y, width: w, height: h };
}
function handles(l: Layer) {
  const { field: f, box: b } = l;
  if (f.kind === "Line") {
    const { x1, y1, x2, y2 } = lineEnds(f, b, view.value);
    return [
      { name: "start", x: x1, y: y1, cursor: "crosshair" },
      { name: "end", x: x2, y: y2, cursor: "crosshair" },
    ];
  }
  if (f.kind === "Text" && !f.auto_size && !f.detail_fields?.length) return [];
  const dirs = ["nw", "n", "ne", "w", "e", "sw", "s", "se"];
  return dirs
    .filter((d) => {
      const width = b.w * scale.value,
        height = b.h * scale.value;
      if (width < 18 || height < 18) return d === "se";
      return d.length === 2 || (d === "n" || d === "s" ? width : height) > 30;
    })
    .map((name) => ({
      name,
      x: b.x + (name.includes("w") ? 0 : name.includes("e") ? b.w : b.w / 2),
      y: b.y + (name.includes("n") ? 0 : name.includes("s") ? b.h : b.h / 2),
      cursor: name + "-resize",
    }));
}
const knobs = computed(() => (single.value ? handles(single.value) : []));
const removePos = computed(() => {
  if (!single.value) return;
  const b = single.value.box,
    offset = knobs.value.length ? 14 / scale.value : 0;
  return { x: b.x + b.w + offset, y: b.y - offset };
});
const isFrame = (l: Layer) =>
  !l.field.filled && ["Rectangle", "Ellipse"].includes(l.field.kind);
function empty(l: Layer) {
  return (
    hints[l.field.kind] && !l.field.text && (!p.focus || p.selected !== l.i)
  );
}
const {
  inline,
  input,
  expression,
  composing,
  caret,
  ranges,
  syncSelection,
  editText,
  discardText,
  finishText,
  type,
  startSelection,
  moveSelection,
  endSelection,
} = useInlineText(
  p,
  view,
  surface,
  (edit) => emit("preview", edit),
  (i, value) => emit("text", i, value),
);
const resizeText = shallowRef<Layer>();
const textBox = computed(() =>
  inline.value ? layers.value[inline.value.i]?.box : resizeText.value?.box,
);
const resizeInfo = computed(() => {
  const id = resizeText.value?.field.id;
  const lines: Obj[] = id ? (resolved.value.get(id)?.lines ?? []) : [];
  const body = lines.filter((line) => !line.heading);
  if (body.length) return body[0].size + " 点 · " + body.length + " 行";
  return "—";
});
const updating = ref(false);
watch(
  () => p.pending,
  (waiting, _, cleanup) => {
    updating.value = false;
    if (waiting) {
      const timer = setTimeout(() => (updating.value = true), 240);
      cleanup(() => clearTimeout(timer));
    }
  },
);

// Keep native input anchored at the insertion point for the IME. Expressions
// have no one-to-one relation to the printed text and get a visible source bar.
const inputStyle = computed(() => {
  const point = caret.value;
  const b = textBox.value;
  const pos = point
    ? screen({ x: point.x1, y: point.y1 })
    : screen(b ? { x: b.x + b.w / 2, y: b.y + b.h / 2 } : { x: 0, y: 0 });
  return {
    left: Math.max(ruler, Math.min(pos.x, viewport.value.w - 4)) + "px",
    top: Math.max(ruler, Math.min(pos.y, viewport.value.h - 22)) + "px",
  };
});
const floating = computed(() => {
  const b = textBox.value;
  if (!b) return {};
  const pos = screen(b);
  const maxWidth = viewport.value.w - ruler - 8;
  const width = Math.min(
    maxWidth,
    expression.value ? Math.max(244, b.w * scale.value) : 132,
  );
  const height = expression.value ? 50 : 30;
  const above = pos.y - height - 8;
  return {
    width: width + "px",
    left:
      Math.max(
        ruler + 4,
        Math.min(
          pos.x + (b.w * scale.value - width) / 2,
          viewport.value.w - width - 4,
        ),
      ) + "px",
    top:
      Math.max(
        ruler + 4,
        Math.min(
          viewport.value.h - height - 4,
          above > ruler ? above : pos.y + b.h * scale.value + 8,
        ),
      ) + "px",
  };
});
function doubleClick(e: MouseEvent) {
  if (inline.value || p.selected < 0 || armed.value || space.value) return;
  const { x, y } = dots(e);
  const b = single.value?.box;
  if (b && x >= b.x && x <= b.x + b.w && y >= b.y && y <= b.y + b.h)
    editText(p.selected);
}

// Reposition images locally on move. Text resizing must always use a real
// raster: scaling the old image changes the glyphs and misrepresents wrapping.
const temporary = computed(
  () => !!(drawing.value || (draft.value.length && !resizeText.value)),
);

type Gesture = {
  pointer: number;
  start: Point;
  initialPan: Point;
  initialScale: number;
  action: "pan" | "box" | "move" | "resize" | "line";
  handle?: string;
  picked: Layer[];
  others: Rect[];
  extend: number[];
  moved: boolean;
};
let gesture: Gesture | undefined;
function begin(e: PointerEvent, i = -1, handle?: string) {
  if (gesture || ![0, 1].includes(e.button)) return;
  if (inline.value && i === inline.value.i && startSelection(e, dots(e)))
    return;
  e.preventDefault();
  surface.value!.focus({ preventScroll: true });
  const action =
    space.value || e.button === 1
      ? "pan"
      : armed.value
        ? "line"
        : handle
          ? "resize"
          : i >= 0
            ? "move"
            : "box";
  let indices = p.selection;
  if (action === "move") {
    if (e.shiftKey) {
      emit("pick", i, true);
      if (indices.includes(i)) return;
      indices = [...indices, i];
    } else if (!indices.includes(i)) {
      emit("pick", i);
      indices = [i];
    }
  }
  let picked = shown.value.filter((l) => indices.includes(l.i));
  if (action === "line") {
    const q = dots(e);
    const box = { ...q, w: 1, h: 1 };
    const field = place(newField("Line", 1, 1, p.turns), box, view.value);
    drawing.value = { i: -1, field, box };
    picked = [drawing.value];
  }
  panning.value = action === "pan";
  gesture = {
    pointer: e.pointerId,
    action,
    handle,
    initialScale: scale.value,
    start: pointer(e),
    initialPan: pan.value,
    picked,
    others: shown.value
      .filter((l) => action === "line" || !indices.includes(l.i))
      .map((l) => l.box),
    extend: e.shiftKey ? p.selection : [],
    moved: false,
  };
  surface.value!.setPointerCapture(e.pointerId);
}
function move(e: PointerEvent) {
  if (inline.value) return moveSelection(e, dots(e));
  const g = gesture;
  if (!g || e.pointerId !== g.pointer) return;
  const q = pointer(e);
  const ax = q.x - g.start.x,
    ay = q.y - g.start.y;
  if (!g.moved && Math.hypot(ax, ay) < 2) return;
  g.moved = true;
  let dx = Math.round(ax / g.initialScale),
    dy = Math.round(ay / g.initialScale);
  switch (g.action) {
    case "pan":
      pan.value = { x: g.initialPan.x + ax, y: g.initialPan.y + ay };
      return;
    case "box": {
      const cur = dots(e);
      marquee.value = {
        x: cur.x - Math.max(0, dx),
        y: cur.y - Math.max(0, dy),
        w: Math.abs(dx),
        h: Math.abs(dy),
      };
      return;
    }
    case "line":
    case "resize": {
      const l = g.picked[0];
      const { field, box } = resized(
        l.field,
        l.box,
        view.value,
        g.handle ?? "end",
        dx,
        dy,
        l.item?.field,
      );
      const result = { ...l, field, box };
      if (g.action === "line") drawing.value = result;
      else {
        draft.value = [result];
        if (field.kind === "Text") {
          resizeText.value = result;
          emit("preview", { id: field.id, field });
        }
      }
      return;
    }
    case "move": {
      const b = bounds(g.picked.map((l) => l.box));
      guides.value = [];
      if (!e.altKey && p.snap !== false) {
        const { safe, area, effective } = p.areas;
        const aligned = snap(
          { ...b, x: b.x + dx, y: b.y + dy },
          [effective, area, safe],
          g.others,
          5 / g.initialScale,
        );
        dx += aligned.dx;
        dy += aligned.dy;
        guides.value = aligned.guides;
      }
      draft.value = g.picked.map((l) => {
        const box = { ...l.box, x: l.box.x + dx, y: l.box.y + dy };
        return { ...l, box, field: place(l.field, box, view.value) };
      });
    }
  }
}
function clearGesture() {
  if (resizeText.value) {
    resizeText.value = undefined;
    draft.value = [];
    emit("preview", undefined);
  }
  if (gesture && surface.value?.hasPointerCapture(gesture.pointer))
    surface.value.releasePointerCapture(gesture.pointer);
  gesture = undefined;
  guides.value = [];
  marquee.value = undefined;
  drawing.value = undefined;
  panning.value = false;
}
function finish(e: PointerEvent) {
  if (inline.value) return endSelection();
  const g = gesture;
  if (!g || g.pointer !== e.pointerId) return;
  move(e);
  if (g.action === "box") {
    const m = marquee.value;
    const hits = m
      ? shown.value
          .filter(
            ({ box: b }) =>
              b.x <= m.x + m.w &&
              b.x + b.w >= m.x &&
              b.y <= m.y + m.h &&
              b.y + b.h >= m.y,
          )
          .map((l) => l.i)
      : [];
    emit("select", [...new Set([...g.extend, ...hits])]);
  } else if (g.action === "line" && drawing.value && g.moved) {
    emit("drawLine", drawing.value.field);
    armed.value = false;
  } else if (g.moved && (g.action === "move" || g.action === "resize")) {
    emit(
      "change",
      draft.value.map(({ i, field }) => ({ i, patch: field })),
    );
  }
  clearGesture();
  nextTick(() => {
    if (!p.pending && !gesture) draft.value = [];
  });
}
function cancel() {
  const active = !!gesture || !!inline.value || armed.value;
  if (gesture) draft.value = [];
  clearGesture();
  armed.value = false;
  discardText();
  return active;
}
function armLine() {
  finishText();
  cancel();
  armed.value = true;
  surface.value?.focus({ preventScroll: true });
}
function drop(e: DragEvent) {
  const kind = e.dataTransfer?.getData("text/plain");
  if (!kind || !Object.hasOwn(tools, kind)) return;
  const { x, y } = dots(e);
  emit("insert", kind, x, y);
}
function key(e: KeyboardEvent) {
  if (
    e.key === "Escape" &&
    (gesture || armed.value) &&
    !document.querySelector("dialog[open]")
  ) {
    cancel();
    e.preventDefault();
    e.stopImmediatePropagation();
    return;
  }
  if (
    e.code !== "Space" ||
    (e.target instanceof HTMLElement &&
      e.target.closest("textarea,input,select,button,[contenteditable],dialog"))
  )
    return;
  e.preventDefault();
  space.value = true;
}
function release(e: KeyboardEvent) {
  if (e.code === "Space") space.value = false;
}
function loseFocus() {
  space.value = false;
  if (gesture) cancel();
}
onMounted(() => {
  window.addEventListener("keydown", key, true);
  window.addEventListener("keyup", release);
  window.addEventListener("blur", loseFocus);
});
onBeforeUnmount(cancel);
onUnmounted(() => {
  window.removeEventListener("keydown", key, true);
  window.removeEventListener("keyup", release);
  window.removeEventListener("blur", loseFocus);
});
watch(() => p.pageIndex, cancel);
watch([() => p.template.id, () => p.turns, () => p.template.media.id], () => {
  cancel();
  draft.value = [];
  fitPage();
});
watch(
  () => p.pending,
  (pending) => {
    if (!pending && !gesture) draft.value = [];
  },
);
const textDirty = computed(() => inline.value?.initial !== inline.value?.value);
defineExpose({ editText, finishText, textDirty, cancel, armLine, fitPage });
</script>
<template>
  <div class="canvas">
    <div class="drawing-surface">
      <svg
        ref="surface"
        tabindex="0"
        aria-label="标签画布"
        :class="{ hand: space, panning, armed }"
        @pointerdown="begin($event)"
        @pointermove="move"
        @pointerup="finish"
        @pointercancel="inline ? endSelection() : cancel()"
        @dblclick="doubleClick"
        @wheel.prevent.stop="!gesture && wheel($event)"
        @dragover.prevent
        @drop.prevent="drop"
      >
        <defs>
          <clipPath id="paper-cut">
            <rect :width="page.w" :height="page.h" :rx="radius" />
          </clipPath>
          <clipPath id="paper-output">
            <rect
              :x="areas.area.x"
              :y="areas.area.y"
              :width="areas.area.w"
              :height="areas.area.h"
            />
          </clipPath>
        </defs>
        <g :transform="world">
          <rect :width="page.w" :height="page.h" :rx="radius" fill="white" />
          <g clip-path="url(#paper-cut)" pointer-events="none">
            <image
              v-if="art && !temporary"
              :transform="turn"
              :href="art.image"
              :width="view.w"
              :height="view.h"
            />
            <g v-else clip-path="url(#paper-output)">
              <template v-for="l in shown" :key="l.field.id">
                <line
                  v-if="l.field.kind === 'Line'"
                  v-bind="lineEnds(l.field, l.box, view)"
                  stroke="#111"
                  :stroke-width="
                    l.field.diagonal
                      ? l.field.stroke_dots
                      : Math.min(l.field.w, l.field.h)
                  "
                  stroke-linecap="square"
                />
                <image
                  v-else-if="l.item?.image"
                  :transform="turn"
                  v-bind="bitmapRect(l)"
                  :href="l.item.image"
                  preserveAspectRatio="none"
                />
              </template>
              <line
                v-if="drawing"
                v-bind="lineEnds(drawing.field, drawing.box, view)"
                stroke="#111"
                stroke-linecap="square"
              />
            </g>
          </g>
          <rect
            :width="page.w"
            :height="page.h"
            :rx="radius"
            class="outline"
            pointer-events="none"
          />
          <rect
            v-if="guide"
            class="guide"
            :x="areas.safe.x"
            :y="areas.safe.y"
            :width="areas.safe.w"
            :height="areas.safe.h"
          />
          <rect
            v-if="
              showArea && template.area?.kind && template.area.kind !== 'full'
            "
            class="guide area"
            :x="areas.area.x"
            :y="areas.area.y"
            :width="areas.area.w"
            :height="areas.area.h"
          />
          <g v-for="l in shown" :key="l.field.id">
            <text
              v-if="empty(l) && l.field.id !== inline?.id"
              :x="l.box.x + l.box.w / 2"
              :y="l.box.y + l.box.h / 2"
              text-anchor="middle"
              dominant-baseline="middle"
              fill="#596579"
              font-size="10"
              pointer-events="none"
            >
              {{ hints[l.field.kind] }}
            </text>
            <g
              class="hit"
              :class="{ editing: l.field.id === inline?.id }"
              @pointerdown.stop="begin($event, l.i)"
            >
              <line
                v-if="l.field.kind === 'Line'"
                v-bind="lineEnds(l.field, l.box, view)"
                stroke="transparent"
                :stroke-width="Math.max(12 / scale, l.field.stroke_dots || 1)"
                pointer-events="stroke"
                stroke-linecap="square"
              />
              <ellipse
                v-else-if="l.field.kind === 'Ellipse'"
                :cx="l.box.x + l.box.w / 2"
                :cy="l.box.y + l.box.h / 2"
                :rx="l.box.w / 2"
                :ry="l.box.h / 2"
                :pointer-events="isFrame(l) ? 'stroke' : 'all'"
                :stroke-width="Math.max(9 / scale, l.field.stroke_dots || 1)"
              />
              <rect
                v-else
                :x="l.box.x"
                :y="l.box.y"
                :width="l.box.w"
                :height="l.box.h"
                :pointer-events="isFrame(l) ? 'stroke' : 'all'"
                :stroke-width="
                  isFrame(l) ? Math.max(9 / scale, l.field.stroke_dots || 1) : 0
                "
              />
              <rect
                class="hover"
                :x="l.box.x"
                :y="l.box.y"
                :width="l.box.w"
                :height="l.box.h"
              />
            </g>
          </g>
          <g v-if="inline && !expression" pointer-events="none">
            <rect
              v-for="(r, i) in ranges"
              :key="i"
              class="text-selection"
              :x="r.x"
              :y="r.y"
              :width="r.w"
              :height="r.h"
            />
            <line
              v-if="caret && !ranges.length"
              :key="caret.x1 + ',' + caret.y1"
              class="text-caret"
              v-bind="caret"
            />
          </g>
          <template v-if="!inline">
            <rect
              v-for="{ field, box } in selected"
              :key="field.id"
              :x="box.x"
              :y="box.y"
              :width="box.w"
              :height="box.h"
              class="picked"
            />
            <rect
              v-if="frame && selection.length > 1"
              class="group-frame"
              :x="frame.x"
              :y="frame.y"
              :width="frame.w"
              :height="frame.h"
            />
            <g v-if="single">
              <g
                v-for="k in knobs"
                :key="k.name"
                :style="{ cursor: k.cursor }"
                :transform="
                  'translate(' + k.x + ' ' + k.y + ') scale(' + 1 / scale + ')'
                "
                @pointerdown.stop="begin($event, single.i, k.name)"
              >
                <circle r="8" fill="transparent" />
                <rect
                  class="handle"
                  :data-handle="k.name"
                  width="9"
                  height="9"
                  x="-4.5"
                  y="-4.5"
                  :rx="single.field.kind === 'Line' ? 5 : 1.5"
                />
              </g>
              <g
                v-if="removePos"
                class="remove"
                role="button"
                tabindex="0"
                aria-label="删除元素"
                :transform="
                  'translate(' +
                  removePos.x +
                  ' ' +
                  removePos.y +
                  ') scale(' +
                  1 / scale +
                  ')'
                "
                @pointerdown.stop
                @click.stop="emit('remove', single.i)"
                @keydown.enter.stop="emit('remove', single.i)"
                @keydown.space.stop.prevent="emit('remove', single.i)"
              >
                <circle r="10" fill="#1D4ED8" />
                <path
                  d="M-3.5-3.5L3.5 3.5M-3.5 3.5L3.5-3.5"
                  stroke="white"
                  stroke-linecap="round"
                  stroke-width="1.6"
                />
              </g>
            </g>
          </template>
          <line
            v-for="(g, i) in guides"
            :key="i"
            v-bind="g"
            class="snap-guide"
          />
          <rect
            v-if="marquee"
            class="marquee"
            :x="marquee.x"
            :y="marquee.y"
            :width="marquee.w"
            :height="marquee.h"
          />
        </g>
        <g class="rulers" aria-hidden="true">
          <rect width="100%" :height="ruler" fill="#fff" />
          <rect :width="ruler" height="100%" fill="#fff" />
          <rect
            :x="origin.x"
            y="0"
            :width="page.w * scale"
            :height="ruler"
            fill="#dfeaff"
          />
          <rect
            :y="origin.y"
            x="0"
            :height="page.h * scale"
            :width="ruler"
            fill="#dfeaff"
          />
          <path
            :d="
              'M0 ' +
              ruler +
              'H' +
              viewport.w +
              ' M' +
              ruler +
              ' 0V' +
              viewport.h
            "
            stroke="#c7d1df"
          />
          <g v-for="t in horizontal" :key="t.pos">
            <line
              :x1="t.pos"
              :x2="t.pos"
              :y1="t.label ? 15 : 18"
              :y2="ruler"
              stroke="#77859a"
            />
            <text v-if="t.label" :x="t.pos" y="12">{{ t.label }}</text>
          </g>
          <g v-for="t in vertical" :key="t.pos">
            <line
              :y1="t.pos"
              :y2="t.pos"
              :x1="t.label ? 15 : 18"
              :x2="ruler"
              stroke="#77859a"
            />
            <text
              v-if="t.label"
              :transform="'translate(12 ' + t.pos + ') rotate(-90)'"
            >
              {{ t.label }}
            </text>
          </g>
          <rect
            class="ruler-unit"
            :width="ruler"
            :height="ruler"
            fill="white"
          />
          <text class="unit-text" x="11" y="15" font-size="11">mm</text>
        </g>
      </svg>
      <div
        v-if="inline"
        :class="expression ? 'source-bar' : 'ime-anchor'"
        :style="expression ? floating : inputStyle"
      >
        <span v-if="expression">表达式</span>
        <textarea
          ref="input"
          aria-label="画布文字"
          v-model="inline.value"
          wrap="off"
          spellcheck="false"
          autocomplete="off"
          autocapitalize="off"
          @keydown.stop="type"
          @keyup="syncSelection"
          @input="syncSelection"
          @select="syncSelection"
          @compositionupdate="composing = $event.data"
          @compositionend="composing = ''"
          @blur="finishText"
        />
        <span v-if="composing && !expression" class="composition">{{
          composing
        }}</span>
      </div>
      <output v-if="resizeText" class="size-hint" :style="floating">
        {{ previewError ? "预览未更新" : updating ? "更新中…" : resizeInfo }}
      </output>
      <span v-else-if="updating" class="updating" role="status">更新中…</span>
    </div>
    <div class="canvas-actions">
      <button aria-label="缩小" title="缩小" @click="magnify(1 / 1.2)">
        <svg viewBox="0 0 24 24"><path d="M5 12h14" /></svg>
      </button>
      <output>{{ Math.round(zoom * 100) }}%</output>
      <button aria-label="放大" title="放大" @click="magnify(1.2)">
        <svg viewBox="0 0 24 24"><path d="M5 12h14M12 5v14" /></svg>
      </button>
      <button aria-label="适应窗口" title="适应窗口" @click="fitPage">
        <svg viewBox="0 0 24 24">
          <path d="M3 9V4h5m8 0h5v5M3 15v5h5m8 0h5v-5M7 9h10v6H7Z" /></svg
        ><span>适应</span>
      </button>
      <i />
      <button aria-label="旋转标签" @click="emit('rotate')">
        <svg viewBox="0 0 24 24">
          <path d="M20 13a8 8 0 1 1-2-6l2 2m0-6v6h-6" /></svg
        >旋转标签
      </button>
      <span v-if="armed" class="line-tool" role="status"
        >拖动绘线 <button @click="cancel">取消</button></span
      >
      <span v-else class="feed">
        出纸 {{ ["←", "↑", "→", "↓"][turns] }}
      </span>
    </div>
  </div>
</template>

<style scoped>
.canvas {
  container-type: inline-size;
  display: flex;
  flex: 1;
  min-width: 0;
  min-height: 0;
  flex-direction: column;
  align-items: stretch;
  background: #edf0f5;
  padding: 0;
}
.drawing-surface {
  position: relative;
  min-height: 0;
  flex: 1;
  overflow: hidden;
}
.drawing-surface > svg {
  display: block;
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  user-select: none;
  touch-action: none;
}
.drawing-surface > svg:focus-visible {
  outline: none;
}
.drawing-surface > svg:focus-visible .ruler-unit {
  fill: #1d4ed8;
}
.drawing-surface > svg:focus-visible .unit-text {
  fill: white;
}
image {
  image-rendering: pixelated;
}
.outline,
.picked,
.hover,
.guide,
.group-frame,
.marquee,
.snap-guide {
  vector-effect: non-scaling-stroke;
  pointer-events: none;
  fill: none;
}
.outline {
  stroke: #97a4b5;
}
.picked {
  stroke: #1d4ed8;
  stroke-width: 1.5;
}
.group-frame {
  stroke: #1d4ed8;
  stroke-dasharray: 4 3;
}
.marquee {
  fill: #1d4ed813;
  stroke: #1d4ed8;
}
.snap-guide {
  stroke: #be185d;
  stroke-width: 1.2;
}
.handle {
  cursor: inherit;
  stroke: #1d4ed8;
  stroke-width: 1.5;
  fill: white;
}
.remove {
  cursor: pointer;
}
.remove:hover circle,
.remove:focus-visible circle {
  fill: #b42318;
}
.guide {
  stroke: #975308;
  stroke-dasharray: 5 4;
}
.guide.area {
  stroke: #1d4ed8;
}
.hit {
  fill: none;
  stroke: transparent;
  cursor: move;
}
.hit:hover .hover {
  stroke: #1d4ed8;
}
.hand,
.hand * {
  cursor: grab !important;
}
.panning,
.panning * {
  cursor: grabbing !important;
}
.armed,
.armed * {
  cursor: crosshair !important;
}
.rulers {
  font-size: 12px;
  text-anchor: middle;
  fill: #44546b;
  pointer-events: none;
}
.ime-anchor,
.source-bar,
.size-hint,
.updating {
  position: absolute;
}
.ime-anchor,
.size-hint,
.updating {
  pointer-events: none;
}
.ime-anchor textarea {
  position: absolute;
  width: 2px;
  height: 20px;
  overflow: hidden;
  border: 0;
  padding: 0;
  opacity: 0;
  font-size: 16px;
}
.source-bar,
.composition,
.size-hint,
.updating {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 6px;
  padding: 4px 8px;
  border-radius: 5px;
  background: white;
  border: 1px solid #bed0e8;
  color: #17468f;
  font-size: 12px;
  white-space: nowrap;
}
.source-bar {
  height: 50px;
}
.source-bar textarea {
  flex: 1;
  height: 40px;
  padding: 3px;
  color: #1f2937;
  font-size: 14px;
  border: none;
}
.source-bar textarea:focus-visible {
  outline: none;
}
.source-bar:focus-within {
  border-color: #1d4ed8;
}
.composition {
  position: absolute;
  bottom: 2px;
}
.updating {
  right: 8px;
  bottom: 8px;
}
.hit.editing {
  cursor: text;
}
.hit.editing:hover .hover {
  stroke: none;
}
.text-selection {
  fill: #2563eb;
  opacity: 0.25;
}
.text-caret {
  stroke: #1550c4;
  stroke-width: 2;
  vector-effect: non-scaling-stroke;
}
@media (prefers-reduced-motion: no-preference) {
  .text-caret {
    animation: blink 1.1s steps(1) infinite;
  }
  @keyframes blink {
    55% {
      opacity: 0;
    }
  }
}
.canvas-actions {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 2px;
  padding: 5px 10px;
  background: white;
  border-top: 1px solid #d5dce6;
  font-variant-numeric: tabular-nums;
}
.canvas-actions button {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 5px;
  padding: 0 7px;
  border-color: transparent;
}
.canvas-actions button:hover {
  background: #edf3ff;
}
.canvas-actions svg {
  width: 18px;
  height: 18px;
}
.canvas-actions output {
  min-width: 48px;
  text-align: center;
}
.canvas-actions i {
  border-left: 1px solid #d5dce6;
  height: 18px;
  margin: 0 6px;
}
.feed,
.line-tool {
  margin-left: auto;
  color: #4b5563;
}
@container (max-width: 400px) {
  .canvas-actions {
    padding: 4px;
    gap: 0;
  }
  .canvas-actions button {
    min-width: 40px;
    padding: 0 4px;
  }
  .canvas-actions i,
  .canvas-actions button span {
    display: none;
  }
  .canvas-actions output {
    min-width: 44px;
  }
}
</style>
