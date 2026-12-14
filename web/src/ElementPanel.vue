<script lang="ts">
// Remember a fixed size while its empty text field has no ink to measure.
const previousSizes = new WeakMap<object, number>();
</script>
<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { api, catalog as cat, type Obj } from "./api";
import type { useEditor } from "./editor";
import { binding, tools, contentHints } from "./tools";
import { place, fieldBox } from "./geometry";
import type { PreviewDraft } from "./usePreview";

const props = defineProps<{
  editor: ReturnType<typeof useEditor>;
  turns: number;
  pending: boolean;
  batch: boolean;
  draft?: PreviewDraft;
  previewError?: string;
}>();
const emit = defineEmits<{ drawLine: [] }>();
const focus = defineModel<boolean>("focus", { required: true });
const {
  current,
  selection,
  selected,
  currentItem,
  row,
  pick,
  rect,
  scale,
  unit,
  view,
  area,
  position,
  align,
  rotateField,
  reference,
  distribute,
} = props.editor;
const source = ref(false);
const textInput = ref<HTMLTextAreaElement>();
defineExpose({ focusContent: () => textInput.value?.focus() });
watch(selected, () => {
  source.value = false;
  focus.value = false;
});
const automaticFontHint =
  "默认组合 · 中文用文泉驿点阵宋体，英文和数字用 Terminus";
function fontLabel(family: string) {
  return family === "WenQuanYi Bitmap Song" ? "文泉驿点阵宋体" : family;
}
const draft = computed(() =>
  props.draft?.id === current.value?.id ? props.draft : undefined,
);
const draftValue = computed(() =>
  draft.value && "value" in draft.value ? draft.value.value : undefined,
);
const shownRect = computed(() =>
  draft.value && "field" in draft.value
    ? fieldBox(draft.value.field, view.value)
    : rect.value,
);
const titleKey = computed(() => binding(current.value));
const editingData = computed(
  () => !source.value && !focus.value && titleKey.value,
);
const content = computed({
  get: () =>
    draftValue.value ??
    (editingData.value ? row.value[editingData.value] : current.value.text),
  set(value: string) {
    if (editingData.value) row.value[editingData.value] = value;
    else current.value.text = value;
  },
});
watch(
  () => draftValue.value !== undefined,
  (editing) => {
    if (editing) source.value = false;
  },
);
const part = computed(() => !!current.value?.detail_fields?.length);
const fitted = computed(() => !!current.value?.auto_size || part.value);
const lines = computed<Obj[]>(() =>
  props.previewError ? [] : (currentItem.value?.lines ?? []),
);
const bodySize = computed<number | undefined>(
  () => lines.value.find((l) => !l.heading)?.size,
);
const headingSize = computed(() => lines.value.find((l) => l.heading)?.size);
const fixedSize = computed(
  () => current.value.font_size ?? cat.value!.defaultFontSize,
);
const positionOnly = computed(() =>
  current.value?.kind === "Line" || (current.value?.kind === "Text" && !fitted.value),
);
const coords = computed(() =>
  positionOnly.value ? (["x", "y"] as const) : (["x", "y", "w", "h"] as const),
);
const rotated = computed(
  () => ((current.value?.rotation || 0) + 90 * props.turns) % 360,
);

// A click can commit canvas input before its final raster has arrived.
const requestedMode = ref<boolean>();
watch([current, row], () => (requestedMode.value = undefined));
watch(
  () => props.pending,
  (pending) => {
    if (!pending && requestedMode.value !== undefined)
      setFitted(requestedMode.value);
  },
);
function setFitted(enabled: boolean) {
  requestedMode.value = undefined;
  if (enabled === fitted.value) return;
  if (props.pending) {
    requestedMode.value = enabled;
    return;
  }

  const f = current.value,
    b = rect.value!;
  if (enabled) previousSizes.set(f, fixedSize.value);
  const w = enabled
    ? Math.max(b.w, Math.round(area.value.effective.w * 0.7))
    : b.w;
  const h = enabled
    ? Math.max(b.h, Math.round(area.value.effective.h * 0.5))
    : b.h;
  const next = {
    x: Math.round(b.x + (b.w - w) / 2),
    y: Math.round(b.y + (b.h - h) / 2),
    w,
    h,
  };
  const swap = rotated.value % 180 !== 0;
  Object.assign(
    f,
    place(
      {
        ...f,
        w: swap ? h : w,
        h: swap ? w : h,
        auto_size: enabled,
        center_anchor: !enabled,
        font_size: enabled
          ? undefined
          : (bodySize.value ?? previousSizes.get(f) ?? cat.value!.defaultFontSize),
      },
      next,
      view.value,
    ),
  );
}
function updateSize(e: Event) {
  const input = e.target as HTMLInputElement;
  if (e.type === "change" && input.validity.rangeUnderflow) {
    input.value = input.min;
  }
  if (input.validity.valid) {
    current.value.font_size = input.value ? input.valueAsNumber : undefined;
  } else if (e.type === "change") {
    input.value = String(
      fitted.value ? (current.value.font_size ?? "") : fixedSize.value,
    );
  }
}
function changeStroke(e: Event) {
  const f = current.value,
    n = (e.target as HTMLInputElement).valueAsNumber;
  if (!Number.isInteger(n) || n < 1) throw Error("线宽至少 1 点");
  if (f.kind === "Line") {
    if (f.diagonal) {
      f.w = Math.max(n, f.w);
      f.h = Math.max(n, f.h);
    } else if (f.h <= f.w) f.h = n;
    else f.w = n;
  }
  f.stroke_dots = n;
}
const splitDialog = ref<HTMLDialogElement>(),
  splitText = ref(""),
  original = ref("");
function showBreaks() {
  const { value, points } = currentItem.value!.breaks;
  original.value = value;
  splitText.value = Array.from(value as string, (c, i) =>
    points.includes(i) ? "\n" + c : c,
  ).join("");
  splitDialog.value?.showModal();
}
async function applyBreaks(remember: boolean) {
  const parts = splitText.value.split("\n");
  if (parts.some((v) => !v) || parts.join("") !== original.value)
    throw Error("只在原文字符之间插入换行，不要更改内容或留空行");
  let n = 0;
  const points = parts.slice(0, -1).map((v) => (n += Array.from(v).length));
  if (remember) await api("remember", { value: original.value, points });
  current.value!.breaks = {
    ...current.value!.breaks,
    [original.value]: points,
  };
  splitDialog.value?.close();
}
</script>
<template>
  <div class="row property-head">
    <h2>
      {{
        selection.length > 1
          ? "已选 " + selection.length + " 个元素"
          : tools[current.kind][0] + "属性"
      }}
    </h2>
    <button class="quiet" @click="pick(-1)">标签规格</button>
  </div>
  <template v-if="selection.length === 1 && shownRect">
    <section v-if="contentHints[current.kind]" class="property-block">
      <div class="row">
        <strong>
          {{ editingData || "内容" }}
          <small v-if="batch">{{ editingData ? "仅本张" : "全部记录" }}</small>
        </strong>
        <button
          class="quiet"
          v-if="titleKey || source"
          @click="source = !source"
        >
          {{ source ? "填写数据" : "变量表达式" }}
        </button>
      </div>
      <template v-if="editingData">
        <input :aria-label="editingData" v-model="content" />
        <div class="grid details-inputs" v-if="current.detail_fields?.length">
          <label v-for="key in current.detail_fields" :key="key"
            >{{ key }}<input v-model="row[key]"
          /></label>
        </div>
      </template>
      <textarea
        v-else
        ref="textInput"
        aria-label="内容"
        v-model="content"
        :placeholder="focus ? '' : contentHints[current.kind]"
        @focus="focus = true"
        @blur="focus = false"
      />
      <small v-if="currentItem?.error" class="warn">{{
        currentItem.error
      }}</small>
      <div v-if="current.kind === 'Text'" class="font-settings">
        <div v-if="batch" class="row">
          <strong>排版</strong>
          <small>全部记录</small>
        </div>
        <select
          aria-label="字体"
          :title="current.font_family || automaticFontHint"
          v-model="current.font_family"
        >
          <optgroup label="默认组合 · 中文与英数">
            <option :value="undefined">{{ cat?.font }}</option>
          </optgroup>
          <option
            v-if="
              current.font_family && !cat?.fonts.includes(current.font_family)
            "
            :value="current.font_family"
          >
            {{ current.font_family }}
          </option>
          <option v-for="f in cat?.fonts" :key="f" :value="f">
            {{ fontLabel(f) }}
          </option>
        </select>
        <div class="size-row">
          <div v-if="part" class="part-size">
            <span>自动字号</span>
            <small v-if="headingSize">品牌类型 {{ headingSize }} 点</small>
          </div>
          <div v-else class="size-mode" role="group" aria-label="字号模式">
            <button :aria-pressed="!fitted" @click="setFitted(false)">
              固定
            </button>
            <button :aria-pressed="fitted" @click="setFitted(true)">
              自动
            </button>
          </div>
          <output
            v-if="fitted"
            aria-label="本张实际字号"
            :aria-busy="pending"
            class="measured-size"
          >
            <span>
              {{ part ? "型号" : "本张" }}
              <b>{{ bodySize ?? "—" }}</b> 点
            </span>
            <small v-if="bodySize && bodySize === current.font_size">
              已达上限
            </small>
          </output>
          <label v-else>
            <input
              aria-label="字号"
              type="number"
              :min="cat!.minFontSize"
              max="384"
              required
              :value="fixedSize"
              @input="updateSize"
              @change="updateSize"
            />
            点
          </label>
        </div>
        <div v-if="fitted" class="size-options">
          <label>
            <input
              type="checkbox"
              :checked="current.auto_wrap !== false"
              @change="
                current.auto_wrap = ($event.target as HTMLInputElement).checked
              "
            />
            自动换行
          </label>
          <label>
            上限
            <input
              aria-label="字号上限"
              type="number"
              :min="cat!.minFontSize"
              max="384"
              placeholder="不限"
              :value="current.font_size"
              @input="updateSize"
              @change="updateSize"
            />
            点
          </label>
        </div>
      </div>
      <button
        v-if="currentItem?.breaks"
        :disabled="pending"
        @click="showBreaks"
      >
        调整料号断点
      </button>
      <label v-if="['Qr', 'Barcode'].includes(current.kind)"
        >模块<input
          type="number"
          min="1"
          v-model.number="current.module_size"
        />
        点</label
      >
    </section>
    <section class="property-block" v-if="current.picture">
      <label
        >阈值<input
          type="number"
          min="0"
          max="255"
          v-model.number="current.picture.threshold"
      /></label>
      <div class="row">
        <label
          ><input type="checkbox" v-model="current.picture.dither" />抖动</label
        ><label
          ><input type="checkbox" v-model="current.picture.invert" />反色</label
        >
      </div>
    </section>
    <section
      class="property-block"
      v-if="['Line', 'Rectangle', 'Ellipse'].includes(current.kind)"
    >
      <label
        >线宽<input
          type="number"
          min="1"
          :value="
            current.kind === 'Line' && !current.diagonal
              ? Math.min(current.w, current.h)
              : current.stroke_dots
          "
          @change="changeStroke"
        />
        点</label
      >
      <label v-if="current.kind !== 'Line'"
        ><input type="checkbox" v-model="current.filled" />填充</label
      >
      <button v-else @click="emit('drawLine')">绘制新线段</button>
    </section>
    <section class="property-block">
      <div class="row">
        <strong>{{ positionOnly ? "位置" : fitted ? "位置与文字框" : "位置与尺寸" }}</strong
        ><select aria-label="显示单位" v-model="unit">
          <option>mm</option>
          <option>点</option>
        </select>
      </div>
      <div class="grid coords">
        <label v-for="(k, i) in coords" :key="k"
          >{{ ["X", "Y", "宽", "高"][i] }}
          <input
            type="number"
            :step="unit === 'mm' ? 0.1 : 1"
            :value="+(shownRect[k] * scale).toFixed(2)"
            @change="position(k, $event)"
        /></label>
      </div>
      <div class="angles">
        <button
          v-for="a in [0, 90, 180, 270]"
          :aria-pressed="rotated === a"
          @click="rotateField(a)"
        >
          {{ a }}°
        </button>
      </div>
    </section>
  </template>
  <section class="property-block">
    <div class="row">
      <strong>对齐</strong
      ><select aria-label="对齐基准" v-model="reference">
        <option v-if="selection.length > 1" value="selection">选中元素</option>
        <option value="effective">安全打印区域</option>
        <option value="area">打印范围</option>
        <option value="sheet">整张标签</option>
      </select>
    </div>
    <div class="align">
      <button
        v-for="(label, i) in [
          '左对齐',
          '水平居中',
          '右对齐',
          '顶对齐',
          '垂直居中',
          '底对齐',
        ]"
        :aria-label="label"
        :title="label"
        @click="align(i)"
      >
        <svg
          viewBox="0 0 24 24"
          :style="{ transform: i >= 3 ? 'rotate(90deg)' : '' }"
        >
          <path :d="'M' + [3, 12, 21][i % 3] + ' 3v18'" />
          <path
            :d="'M' + [6, 5, 4][i % 3] + ' 9h14M' + [6, 8, 10][i % 3] + ' 15h8'"
            stroke-width="3"
          />
        </svg>
      </button>
    </div>

    <div class="row" v-if="selection.length >= 3">
      <button @click="distribute(true)">水平分布</button
      ><button @click="distribute(false)">垂直分布</button>
    </div>
  </section>
  <dialog ref="splitDialog">
    <h2>料号断点</h2>
    <p>在允许断开的位置按回车，原始数据保持不变。</p>
    <textarea autofocus aria-label="料号断点" v-model="splitText" />
    <footer>
      <button @click="splitDialog?.close()">取消</button
      ><button @click="applyBreaks(true)">记住并应用</button
      ><button class="primary" @click="applyBreaks(false)">应用</button>
    </footer>
  </dialog>
</template>
