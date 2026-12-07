<script setup lang="ts">
import { computed, ref } from "vue";
import type { Obj } from "./api";
const p = defineProps<{
  art?: Obj;
  template: Obj;
  turns: number;
  selected: number;
  margins: number[];
  focus: boolean;
  guide: boolean;
}>();
const emit = defineEmits<{
  pick: [number];
  remove: [number];
  move: [number, number, number];
  resize: [number, number];
}>();
const paper = ref<SVGSVGElement>(),
  w = computed(() => p.template.media.printable_length_dots),
  h = computed(() => p.template.media.printable_width_dots);
const width = computed(() => (p.turns % 2 ? h.value : w.value)),
  height = computed(() => (p.turns % 2 ? w.value : h.value));
const transform = computed(
  () =>
    [
      "",
      "translate(" + h.value + " 0) rotate(90)",
      "translate(" + w.value + " " + h.value + ") rotate(180)",
      "translate(0 " + w.value + ") rotate(270)",
    ][p.turns],
);
const safe = computed(() => p.margins.map((n) => Math.round((n * 203) / 25.4)));
const radius = computed(() => p.template.media.cut?.radius_dots || 8);
const boxes = computed(() =>
  p.template.elements.map((f: Obj, i: number) => {
    const b = p.art?.items[i]?.field ?? f;
    const empty = ["Text", "Qr", "Barcode"].includes(f.kind) && !f.text;
    const [fw, fh] = empty ? [f.w, f.h] : [b.w, b.h];
    const [a, d] = f.rotation % 180 ? [fh, fw] : [fw, fh];
    const [x, y] = [
      [f.x, f.y],
      [h.value - f.y - d, f.x],
      [w.value - f.x - a, h.value - f.y - d],
      [f.y, w.value - f.x - a],
    ][p.turns];
    return { f, x, y, w: p.turns % 2 ? d : a, h: p.turns % 2 ? a : d, empty };
  }),
);
let drag: Obj | undefined;
function begin(e: PointerEvent, i: number, resize = false) {
  if (e.button !== 0) return;
  const f = p.template.elements[i];
  emit("pick", i);
  paper.value!.setPointerCapture(e.pointerId);
  drag = {
    i,
    x: f.x,
    y: f.y,
    left: e.clientX,
    top: e.clientY,
    resize,
    scale: paper.value!.getScreenCTM()!.a,
  };
}
function move(e: PointerEvent, end = false) {
  if (!drag) return;
  const { i, x, y, left, top, resize, scale } = drag;
  const a = Math.round((e.clientX - left) / scale),
    b = Math.round((e.clientY - top) / scale);
  const [dx, dy] = [
    [a, b],
    [b, -a],
    [-a, -b],
    [-b, a],
  ][p.turns];
  if (!resize) emit("move", i, x + dx, y + dy);
  else if (end)
    emit("resize", ...((p.turns % 2 ? [b, a] : [a, b]) as [number, number]));
  if (end) drag = undefined;
}
</script>
<template>
  <div class="canvas">
    <svg
      ref="paper"
      :viewBox="'-10 -10 ' + (width + 20) + ' ' + (height + 20)"
      @pointerdown="emit('pick', -1)"
      @pointermove="move($event)"
      @pointerup="move($event, true)"
      @pointercancel="drag = undefined"
    >
      <defs>
        <clipPath id="cut">
          <rect :width="w" :height="h" :rx="radius" />
        </clipPath>
      </defs>
      <g :transform="transform">
        <rect
          :width="w"
          :height="h"
          :rx="radius"
          fill="white"
          stroke="#97a4b5"
          vector-effect="non-scaling-stroke"
        />
        <image
          v-if="art"
          :href="art.image"
          :width="w"
          :height="h"
          clip-path="url(#cut)"
          style="image-rendering: pixelated"
        />
        <rect
          v-if="guide"
          class="guide"
          :x="safe[0]"
          :y="safe[2]"
          :width="Math.max(0, w - safe[0] - safe[1])"
          :height="Math.max(0, h - safe[2] - safe[3])"
        />
        <rect
          v-if="art && template.area?.kind && template.area.kind !== 'full'"
          class="guide area"
          :x="art.area[0]"
          :y="art.area[1]"
          :width="art.area[2]"
          :height="art.area[3]"
        />
      </g>
      <g
        v-for="(item, i) in boxes"
        :key="item.f.id"
        :transform="'translate(' + item.x + ' ' + item.y + ')'"
      >
        <text
          v-if="item.empty && (!focus || selected !== i)"
          fill="#737d8b"
          font-size="10"
          y="11"
        >
          {{
            item.f.kind === "Text"
              ? "输入文字"
              : item.f.kind === "Qr"
                ? "输入二维码内容"
                : "ABC123"
          }}
        </text>
        <rect
          class="hit"
          :class="{ picked: i === selected }"
          :width="item.w"
          :height="item.h"
          @pointerdown.stop="begin($event, Number(i))"
        />
      </g>
      <g
        v-if="boxes[selected]"
        :transform="
          'translate(' +
          (boxes[selected].x + boxes[selected].w) +
          ' ' +
          boxes[selected].y +
          ')'
        "
      >
        <g
          class="remove"
          role="button"
          tabindex="0"
          aria-label="删除元素"
          @pointerdown.stop
          @click.stop="emit('remove', selected)"
          @keydown.enter="emit('remove', selected)"
        >
          <circle r="4.5" fill="#1d4ed8" />
          <path d="M-2 -2L2 2M-2 2L2 -2" stroke="white" />
        </g>
        <rect
          v-if="boxes[selected].f.kind !== 'Text'"
          class="handle"
          x="-3"
          :y="boxes[selected].h - 3"
          width="6"
          height="6"
          @pointerdown.stop="begin($event, selected, true)"
        />
      </g>
    </svg>
  </div>
</template>
