<script setup lang="ts">
import { computed } from "vue";
import type { Obj } from "./api";
import { areaView, rotateArea, sheet } from "./geometry";

const props = defineProps<{
  t: Obj;
  model: string;
  turns: number;
  stocks: Obj[];
  viewMargins: number[];
  guide: boolean;
  showArea: boolean;
}>();
const emit = defineEmits<{
  stock: [s: Obj];
  margin: [i: number, e: Event];
  area: [value: Obj];
  "update:guide": [show: boolean];
  "update:showArea": [show: boolean];
}>();

const orientation = computed(() =>
  areaView(props.t.media, props.model, props.turns),
);
const area = computed(() =>
  rotateArea(props.t.area ?? { kind: "full" }, orientation.value),
);
const axes = { x_mm: "X", y_mm: "Y", width_mm: "宽", height_mm: "高" };
const sides = { left: "左", right: "右", top: "上", bottom: "下" };

function selectStock(e: Event) {
  const select = e.target as HTMLSelectElement;
  const chosen = props.stocks.find((s) => s.media.id === select.value);
  // Leave the displayed stock unchanged until the parent accepts the change.
  select.value = props.t.media.id;
  if (chosen) emit("stock", chosen);
}

function save(value: Obj) {
  emit("area", rotateArea(value, orientation.value, true));
}

function selectRange(kind: string) {
  const { w, h } = sheet(orientation.value);
  if (kind === "rect")
    save({ kind, x_mm: 0, y_mm: 0, width_mm: w, height_mm: h });
  else if (kind === "edge") save({ kind, edge: "left", mm: Math.min(18, w) });
  else save({ kind: "full" });
}

function dimension(key: string, e: Event) {
  const input = e.target as HTMLInputElement;
  const n = input.valueAsNumber;
  const coordinate = key === "x_mm" || key === "y_mm";
  if (!Number.isFinite(n) || (!coordinate && n <= 0)) {
    input.value = String(area.value[key]);
    throw Error(
      coordinate ? "请输入有效的坐标值" : "打印范围的宽度和高度须大于 0 mm",
    );
  }
  save({ ...area.value, [key]: n });
}
</script>

<template>
  <div class="stock-panel" :key="t.id + ':' + t.media.id + ':' + turns">
    <section>
      <div class="row">
        <h2>标签规格</h2>
        <small>{{ t.media.dpi }} dpi</small>
      </div>
      <select aria-label="纸型" :value="t.media.id" @change="selectStock">
        <option v-for="s in stocks" :key="s.media.id" :value="s.media.id">
          {{ s.media.name }}
        </option>
      </select>
    </section>
    <section>
      <div class="row">
        <h2>打印范围 <small>mm</small></h2>
        <label
          ><input
            type="checkbox"
            aria-label="显示打印范围"
            :checked="showArea"
            @change="
              emit(
                'update:showArea',
                ($event.target as HTMLInputElement).checked,
              )
            "
          />显示</label
        >
      </div>
      <select
        aria-label="打印范围"
        :value="area.kind"
        @change="selectRange(($event.target as HTMLSelectElement).value)"
      >
        <option value="full">整张</option>
        <option value="edge">靠边区域</option>
        <option value="rect">自定义矩形</option>
      </select>
      <div v-if="area.kind === 'rect'" class="grid">
        <label v-for="(label, k) in axes" :key="k"
          >{{ label
          }}<input
            type="number"
            step="0.1"
            :value="area[k]"
            @change="dimension(k, $event)"
        /></label>
      </div>
      <div v-if="area.kind === 'edge'" class="grid">
        <select
          aria-label="基准边"
          :value="area.edge"
          @change="
            save({ ...area, edge: ($event.target as HTMLSelectElement).value })
          "
        >
          <option v-for="(label, edge) in sides" :key="edge" :value="edge">
            {{ label }}侧
          </option>
        </select>
        <label
          >{{ area.edge === "top" || area.edge === "bottom" ? "高" : "宽"
          }}<input
            type="number"
            step="0.1"
            aria-label="范围毫米"
            :value="area.mm"
            @change="dimension('mm', $event)"
        /></label>
      </div>
      <small v-if="area.kind !== 'full'">仅打印范围内的内容</small>
    </section>
    <section>
      <div class="row">
        <h2>安全边界 <small>mm</small></h2>
        <label
          ><input
            type="checkbox"
            aria-label="显示安全边界"
            :checked="guide"
            @change="
              emit('update:guide', ($event.target as HTMLInputElement).checked)
            "
          />显示</label
        >
      </div>
      <div class="grid">
        <label v-for="(label, i) in Object.values(sides)" :key="label"
          >{{ label
          }}<input
            type="number"
            min="0"
            step="0.1"
            :value="viewMargins[i]"
            @change="emit('margin', i, $event)"
        /></label>
      </div>
      <small>越界仅提示，仍会打印</small>
    </section>
  </div>
</template>

<style scoped>
.stock-panel,
section {
  display: flex;
  flex-direction: column;
  min-width: 0;
}
section {
  gap: 8px;
}
section + section {
  border-top: 1px solid #d5dce6;
  margin-top: 16px;
  padding-top: 12px;
}
.row {
  justify-content: space-between;
}
.row label {
  font-size: 14px;
  cursor: pointer;
}
.grid label input {
  width: 0;
}
@media (max-height: 710px) {
  section + section {
    margin-top: 8px;
    padding-top: 8px;
  }
  section {
    gap: 6px;
  }
}
</style>
