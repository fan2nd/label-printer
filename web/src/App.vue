<script setup lang="ts">
import {
  ref,
  computed,
  onMounted,
  watch,
  onErrorCaptured,
  nextTick,
} from "vue";
import {
  api,
  uuid,
  clone,
  load,
  link,
  notice,
  error,
  useLive,
  catalog as cat,
  online,
  state,
  active,
  busy,
  receipt,
  submit,
  download,
  readFile,
  type Obj,
} from "./api";
import Center from "./Center.vue";
import Canvas from "./Canvas.vue";
useLive();
const center = ref(false),
  tab = ref("规格"),
  pane = ref("画布"),
  model = ref("P2"),
  device = ref("");
const t = ref<Obj>(),
  turns = ref(0),
  margins = ref([1, 1, 1, 1]),
  selected = ref(-1),
  page = ref(0),
  copies = ref(1),
  count = ref(1),
  seq = ref({ start: 1, step: 1, pad: 4 });
const rows = ref<Obj[]>([{}]),
  art = ref<Obj>(),
  renderError = ref(""),
  pending = ref(false),
  focus = ref(false),
  textInput = ref<HTMLInputElement>(),
  file = ref<HTMLInputElement>(),
  fileKind = ref(""),
  mapping = ref<Obj>(),
  mapDialog = ref<HTMLDialogElement>(),
  confirmDialog = ref<HTMLDialogElement>(),
  alertDialog = ref<HTMLDialogElement>(),
  all = ref(false),
  transport = ref(""),
  layerPage = ref(0);
const devices = computed<Obj[]>(() =>
    state.value.machines.filter((m: Obj) => !m.ambiguous),
  ),
  machine = computed(() => devices.value.find((m) => m.id === device.value)),
  stocks = computed<Obj[]>(
    () => cat.value?.media.filter((s: Obj) => s.model === model.value) ?? [],
  ),
  stock = computed(() =>
    stocks.value.find((s) => s.media.id === t.value?.media.id),
  );
const current = computed<Obj | undefined>(
    () => t.value?.elements[selected.value],
  ),
  job = computed(() =>
    state.value.jobs.find((j: Obj) => j.id === active.value),
  ),
  total = computed(() =>
    rows.value.length > 1 ? rows.value.length : count.value,
  );
const tools: Obj = {
  Text: ["文字", "M4 6V4H20V6M12 4V20M8 20H16"],
  Image: ["图片", "M3 4H21V20H3ZM3 16L9 10L14 15L17 12L21 16M15 8H16"],
  Qr: [
    "二维码",
    "M3 3H10V10H3ZM14 3H21V10H14ZM3 14H10V21H3ZM14 14H17V17H21V21H14Z",
  ],
  Barcode: ["条形码", "M3 4V20M6 4V20M10 4V20M12 4V20M16 4V20M21 4V20"],
  Seq: ["序号", "M9 3L5 21M18 3L14 21M3 9H21M3 15H21"],
  Line: ["直线", "M4 20L20 4"],
  Rectangle: ["矩形", "M3 5H21V19H3Z"],
  Ellipse: ["椭圆", "M3 12A9 7 0 1 0 21 12A9 7 0 1 0 3 12"],
};
const fields = computed<string[]>(() => art.value?.fields ?? []);
const templates = computed<Obj[]>(() =>
  [
    ...(cat.value?.templates || []).map((template: Obj) => ({
      template,
      values: {},
      custom: true,
    })),
    ...(cat.value?.presets || []),
  ].filter((s) => s.template.media.id === t.value?.media.id),
);
const templateChoice = ref(""),
  contentHints: Obj = {
    Text: "输入文字",
    Qr: "输入二维码内容",
    Barcode: "ABC123",
  };
const currentItem = computed(() => art.value?.items?.[selected.value]);
const viewMargins = computed(() => rotate(margins.value, turns.value));
function rotate([l, r, a, b]: number[], n: number) {
  return [
    [l, r, a, b],
    [b, a, l, r],
    [r, l, b, a],
    [a, b, r, l],
  ][n % 4];
}
function updateMargin(i: number, e: Event) {
  const m = [...viewMargins.value];
  m[i] = (e.target as HTMLInputElement).valueAsNumber;
  if (!Number.isFinite(m[i]) || m[i] < 0)
    throw Error("安全边界请输入非负毫米数");
  margins.value = rotate(m, 4 - turns.value);
  return saveView();
}
function fail(e: unknown) {
  error.value = e instanceof Error ? e.message : String(e);
}
onErrorCaptured((e) => {
  fail(e);
  return false;
});
watch(error, async (v) => {
  if (v) {
    await nextTick();
    if (!alertDialog.value?.open) alertDialog.value?.showModal();
  }
});
import { getCurrentInstance } from "vue";
getCurrentInstance()!.appContext.app.config.errorHandler = fail;
onMounted(async () => {
  try {
    await load();
    chooseStock(stocks.value[0]);
    autoTarget();
  } catch (e) {
    fail(e);
  }
});
function chooseStock(s: Obj | undefined) {
  if (!s) return;
  t.value = {
    id: uuid(),
    name: "物料标签",
    media: clone(s.media),
    elements: t.value?.elements ?? [],
    area: { kind: "full" },
  };
  turns.value = s.turns;
  margins.value = [...s.margins];
  templateChoice.value = "";
  art.value = undefined;
  page.value = 0;
  selected.value = -1;
}
function target(id: string) {
  device.value = id;
  transport.value = "";
  const m = machine.value;
  if (!m) return;
  model.value = m.model;
  const s = stocks.value.find((s) => s.media.id === m.media) ?? stocks.value[0];
  if (s && s.media.id !== t.value?.media.id) chooseStock(s);
}
function autoTarget() {
  if (!cat.value || device.value) return;
  const list = devices.value.filter((m) => m.online);
  if (list.length === 1) target(list[0].id);
}
watch(devices, autoTarget);
function offline() {
  device.value = "";
  chooseStock(stocks.value[0]);
}
async function saveView() {
  if (!stock.value) return;
  await api("view", {
    model: model.value,
    media: t.value!.media.id,
    turns: turns.value,
    margins: margins.value,
  });
  Object.assign(stock.value, {
    turns: turns.value,
    margins: [...margins.value],
  });
}
const layout = computed(() => ({
  template: t.value,
  model: model.value,
  rows:
    rows.value.length > 1
      ? rows.value
      : Array.from(
          { length: Math.max(1, Math.min(count.value, cat.value?.limit ?? 1)) },
          () => rows.value[0],
        ),
  index: page.value,
  sequence: seq.value,
}));
let version = 0;
watch(
  layout,
  (_, __, cleanup) => {
    if (!t.value) return;
    const n = ++version;
    pending.value = true;
    renderError.value = "";
    const timer = setTimeout(async () => {
      try {
        const v = await api("preview", layout.value);
        if (version === n) art.value = v;
      } catch (e) {
        if (n === version) {
          art.value = undefined;
          renderError.value = (e as Error).message;
        }
      } finally {
        if (version === n) pending.value = false;
      }
    }, 65);
    cleanup(() => clearTimeout(timer));
  },
  { deep: true, flush: "sync" },
);
watch(total, (n) => {
  if (page.value >= n) page.value = Math.max(0, n - 1);
});
function pick(i: number) {
  selected.value = i;
  tab.value = i < 0 ? "规格" : "属性";
  if (i >= 0)
    layerPage.value = Math.floor((t.value!.elements.length - 1 - i) / 4);
}
function remove(i: number) {
  t.value!.elements.splice(i, 1);
  pick(-1);
  layerPage.value = 0;
}
function shift(i: number, n: number) {
  const list = t.value!.elements;
  if (!list[i + n]) return;
  list.splice(i + n, 0, ...list.splice(i, 1));
  pick(i + n);
}
const size = computed(() => [
  t.value?.media.printable_length_dots,
  t.value?.media.printable_width_dots,
]);
const viewSize = computed(() =>
  turns.value % 2 ? [...size.value].reverse() : size.value,
);
async function edit(field: Obj, params: Obj) {
  return api("edit", {
    size: size.value,
    turns: turns.value,
    field,
    ...params,
  });
}
async function add(kind: string, image?: Obj) {
  if (kind === "Image" && !image) {
    upload("image");
    return;
  }
  if (t.value!.elements.length >= cat.value!.maxFields)
    throw Error("已达到标签元素上限");
  const [w, h] =
    (
      {
        Text: [60, 16],
        Seq: [48, 16],
        Qr: [58, 58],
        Barcode: [112, 36],
        Line: [80, 2],
        Rectangle: [80, 40],
        Ellipse: [48, 48],
      } as Obj
    )[kind] ?? viewSize.value;
  const text = kind === "Seq" ? "{seq}" : "";
  const field = image ?? {
    id: uuid(),
    kind: kind === "Seq" ? "Text" : kind,
    text,
    x: 0,
    y: 0,
    w: Math.min(w, viewSize.value[0]),
    h: Math.min(h, viewSize.value[1]),
    rotation: 0,
    stroke_dots: 1,
    filled: false,
    font_size: ["Seq", "Text"].includes(kind) ? 12 : undefined,
    module_size: ["Qr", "Barcode"].includes(kind) ? 2 : undefined,
  };
  const created = await edit(field, {
    action: "insert",
    offset: 8 + 8 * (t.value!.elements.length % 6),
    insets: viewMargins.value.map((v) => Math.round((v * 203) / 25.4)),
  });
  pick(t.value!.elements.push(created) - 1);
  pane.value = contentHints[created.kind] ? "面板" : "画布";
  await nextTick();
  if (!text) textInput.value?.focus();
}
async function align(i: number) {
  const f = current.value!,
    bounds = currentItem.value?.field ?? f;
  const { x, y } = await edit(
    { ...f, w: bounds.w, h: bounds.h },
    { action: "align", horizontal: i < 3, edge: i % 3 },
  );
  Object.assign(f, { x, y });
}
async function resize(dx: number, dy: number) {
  const f = current.value!,
    bounds = currentItem.value?.field ?? f;
  const next = await edit(
    { ...f, w: bounds.w, h: bounds.h },
    { action: "resize", dx, dy },
  );
  Object.assign(f, next);
}
function useTemplate(v: Obj) {
  t.value = clone(v.template);
  rows.value = [clone(v.values)];
  page.value = 0;
  count.value = 1;
  pick(-1);
  tab.value = "模板";
  layerPage.value = 0;
  templateChoice.value = v.template.id;
}
async function save(copy = false) {
  const list = await api("save", {
    template: { ...t.value, id: copy ? uuid() : t.value!.id },
  });
  cat.value!.templates = list;
  t.value = clone(list.at(-1));
  templateChoice.value = t.value!.id;
  notice.value = "模板已保存";
}
async function exportTemplate() {
  const v = await api("export", { template: t.value });
  download(
    "data:application/json;charset=utf-8," +
      encodeURIComponent(JSON.stringify(v, null, 2)),
    t.value!.name + ".json",
  );
}
function upload(kind: string) {
  fileKind.value = kind;
  const f = file.value!;
  f.accept =
    kind === "image"
      ? ".jpg,.jpeg,.png,.bmp"
      : kind === "template"
        ? ".json"
        : ".csv,.xlsx,.xls,.xlsb,.ods";
  f.value = "";
  f.click();
}
async function imported() {
  const f = file.value?.files?.[0];
  if (!f) return;
  const data = {
    data: await readFile(f),
    ext: f.name.split(".").pop()?.toLowerCase(),
    size: viewSize.value,
    fields: fields.value,
  };
  const value = await api("import", data);
  if (fileKind.value === "image") return add("Image", value);
  if (fileKind.value === "template") {
    if (!stocks.value.some((s) => s.media.id === value.media.id))
      throw Error("请切换到模板对应机型");
    value.id = uuid();
    chooseStock(stocks.value.find((s) => s.media.id === value.media.id));
    useTemplate({ template: value, values: {} });
    return;
  }
  mapping.value = { ...value, data, fixed: {}, sheet: value.sheets[0] };
  await nextTick();
  mapDialog.value?.showModal();
}
async function reimport() {
  const m = mapping.value!;
  Object.assign(m, await api("import", { ...m.data, sheet: m.sheet }));
}
async function applyMap() {
  const m = mapping.value!;
  rows.value = await api("map", {
    table: m.table,
    fields: m.data.fields,
    columns: m.columns,
    fixed: m.fixed,
  });
  page.value = 0;
  count.value = 1;
  mapDialog.value?.close();
  notice.value = "已导入 " + rows.value.length + " 条";
}
async function send(batch: boolean, confirmed = false) {
  if (!online.value) throw Error("打印中心已断开，恢复后再提交");
  if (pending.value || !art.value)
    throw Error(renderError.value || "正在更新预览，请稍候");
  if (!t.value!.elements.length) throw Error("请先添加标签内容");
  if (
    !Number.isInteger(total.value) ||
    total.value < 1 ||
    total.value > cat.value!.limit
  )
    throw Error("记录数须为 1 至 " + cat.value!.limit);
  const m = machine.value;
  all.value = batch;
  if (!m || (!confirmed && m.media !== t.value!.media.id)) {
    if (confirmed) throw Error("请选择打印机");
    confirmDialog.value?.showModal();
    return;
  }
  await submit({
    ...layout.value,
    all: batch,
    copies: copies.value,
    device: m.id,
    transport: transport.value || null,
    preview_id: art.value.preview_id,
    confirm_stock: confirmed,
    previous_stock: m.media,
  });
  confirmDialog.value?.close();
}
function wheel(e: WheelEvent) {
  const el = e.target as HTMLInputElement;
  if (el.type !== "number" || el.disabled) return;
  e.preventDefault();
  if (e.deltaY < 0) el.stepUp();
  else el.stepDown();
  el.dispatchEvent(new Event("input", { bubbles: true }));
  el.dispatchEvent(new Event("change", { bubbles: true }));
}
const layers = computed(() =>
  [...(t.value?.elements ?? [])]
    .map((f, i) => ({ f, i }))
    .reverse()
    .slice(layerPage.value * 4, layerPage.value * 4 + 4),
);
const warning = computed(() =>
  art.value?.items.some((i: Obj) => i.excess.some((v: number) => v > 0)),
);
const rotated = computed(
  () => ((current.value?.rotation || 0) + 90 * turns.value) % 360,
);
const locationName = location.hostname;
function setArea(kind: string) {
  const [w, h] =
    model.value === "P0"
      ? [t.value!.media.length_mm, t.value!.media.width_mm]
      : [t.value!.media.width_mm, t.value!.media.length_mm];
  t.value!.area =
    kind === "full"
      ? { kind }
      : kind === "rect"
        ? { kind, x_mm: 0, y_mm: 0, width_mm: w, height_mm: h }
        : { kind, edge: "left", mm: Math.min(18, w) };
}
async function deleteTemplate() {
  if (confirm("删除已保存的模板？")) {
    cat.value!.templates = await api("delete", { id: t.value!.id });
    templateChoice.value = "";
  }
}
function duplicate() {
  if (t.value!.elements.length >= cat.value!.maxFields)
    throw Error("已达到标签元素上限");
  const f = clone(current.value!);
  f.id = uuid();
  f.x += 6;
  f.y += 6;
  pick(t.value!.elements.push(f) - 1);
}
async function reload() {
  await load();
  chooseStock(stocks.value[0]);
  autoTarget();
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
const tabNames = ["规格", "模板", "数据", "属性"];
</script>
<template>
  <div class="shell" @wheel="wheel">
    <header>
      <strong class="brand"
        ><img :src="'/printer.svg'" alt="" />LabelPrinter</strong
      >
      <span class="host" :class="{ ok: online }">{{
        online ? (center ? "中心已连接" : locationName) : "正在重连"
      }}</span>
      <template v-if="!center && t">
        <select
          aria-label="打印机"
          :value="device"
          @change="target(($event.target as HTMLSelectElement).value)"
        >
          <option value="">选择打印机</option>
          <option v-for="m in devices" :key="m.id" :value="m.id">
            {{ m.alias }} · {{ link(m) }}
          </option>
        </select>
        <select
          v-if="!machine"
          aria-label="离线机型"
          v-model="model"
          @change="offline"
        >
          <option>P2</option>
          <option>P0</option>
        </select>
        <span class="paper-info">{{
          machine
            ? cat?.media.find((s: Obj) => s.media.id === machine?.media)?.media
                .name || "待登记"
            : "离线编辑"
        }}</span>
        <label v-if="model === 'P0' && machine"
          >链路<select v-model="transport">
            <option value="">自动</option>
            <option value="usb">USB</option>
            <option value="ble">BLE</option>
          </select></label
        >
      </template>
      <button class="switch" @click="center = !center">
        {{ center ? "编辑器" : "打印中心" }}
      </button>
    </header>
    <Center v-if="center && cat" />
    <template v-else-if="t && cat">
      <nav class="narrow">
        <button
          v-for="v in ['组件', '画布', '面板']"
          :aria-pressed="pane === v"
          @click="pane = v"
        >
          {{ v }}
        </button>
      </nav>
      <main class="workspace" :data-pane="pane">
        <aside class="left">
          <h2>插入组件</h2>
          <div class="tools">
            <button
              v-for="([label, path], key) in tools"
              @click="add(String(key))"
            >
              <svg viewBox="0 0 24 24"><path :d="path" /></svg>{{ label }}
            </button>
          </div>
          <div class="row">
            <h2>图层</h2>
            <small>{{ t.elements.length }} / {{ cat.maxFields }}</small>
          </div>
          <p v-if="!layers.length" class="muted">选择组件添加到标签</p>
          <div
            class="layer"
            v-for="{ f, i } in layers"
            :class="{ selected: i === selected }"
            :key="f.id"
          >
            <button @click="pick(i)">
              {{ tools[f.kind][0] }} {{ f.text }}
            </button>
            <button
              aria-label="上移"
              v-if="i < t.elements.length - 1"
              @click="shift(i, 1)"
            >
              ↑</button
            ><button aria-label="下移" v-if="i > 0" @click="shift(i, -1)">
              ↓</button
            ><button aria-label="移除" @click="remove(i)">×</button>
          </div>
          <div v-if="t.elements.length > 4" class="row">
            <button @click="layerPage = Math.max(0, layerPage - 1)">
              上一组</button
            >{{ layerPage + 1 }} / {{ Math.ceil(t.elements.length / 4)
            }}<button
              @click="
                layerPage = Math.min(
                  Math.ceil(t.elements.length / 4) - 1,
                  layerPage + 1,
                )
              "
            >
              下一组
            </button>
          </div>
        </aside>
        <section class="studio">
          <div class="toolbar">
            <h2>标签预览</h2>
            <button aria-label="上一张" @click="page = Math.max(0, page - 1)">
              ‹</button
            ><span>{{ page + 1 }} / {{ total }}</span
            ><button
              aria-label="下一张"
              @click="page = Math.min(total - 1, page + 1)"
            >
              ›
            </button>
            <label
              >份数<input
                type="number"
                min="1"
                :max="cat.limit"
                v-model.number="copies"
            /></label>
            <button class="primary" :disabled="busy" @click="send(false)">
              打印这张
            </button>
            <button :disabled="busy" @click="send(true)">
              打印全部 {{ total * copies }} 张
            </button>
          </div>
          <div
            role="status"
            class="feedback"
            v-if="renderError || busy || notice || job || warning || !online"
            :class="{ warn: warning || renderError || !online }"
          >
            {{
              !online
                ? "连接中断，正在重连"
                : renderError ||
                  (busy ? "正在提交…" : job ? receipt(job) : notice)
            }}
            <span v-if="warning">内容超出安全边界</span>
            <button
              v-if="job && ['ready', 'sending'].includes(job.phase)"
              @click="api('stop', { id: job.id })"
            >
              停止后续打印
            </button>
            <button
              v-if="job && ['held', 'uncertain'].includes(job.phase)"
              @click="center = true"
            >
              查看任务
            </button>
          </div>
          <Canvas
            :art="art"
            :template="t"
            :turns="turns"
            :selected="selected"
            :margins="margins"
            :focus="focus"
            :guide="tab === '规格' || warning"
            @pick="pick"
            @remove="remove"
            @move="(i, x, y) => Object.assign(t!.elements[i], { x, y })"
            @resize="resize"
          />
          <div class="below">
            <button
              @click="
                turns = (turns + 1) % 4;
                saveView();
              "
            >
              ↻ 旋转标签</button
            ><span>出纸 {{ ["←", "↑", "→", "↓"][turns] }}</span
            ><span>{{ viewSize.join(" × ") }} 点</span>
            <button
              v-if="art?.items.some((i: Obj) => i.outside)"
              @click="
                t.elements = t.elements.filter(
                  (_: Obj, i: number) => !art?.items[i].outside,
                );
                pick(-1);
              "
            >
              清除超范围元素
            </button>
            <button v-if="art" @click="download(art.image, t.name + '.png')">
              导出
            </button>
          </div>
        </section>
        <aside class="right">
          <nav>
            <button
              v-for="v in tabNames"
              :aria-pressed="v === tab"
              @click="tab = v"
            >
              {{ v }}
            </button>
          </nav>
          <template v-if="tab === '规格'">
            <h2>标签纸</h2>
            <select
              aria-label="纸型"
              :value="t.media.id"
              @change="
                chooseStock(
                  stocks.find(
                    (s) =>
                      s.media.id === ($event.target as HTMLSelectElement).value,
                  ),
                )
              "
            >
              <option v-for="s in stocks" :value="s.media.id">
                {{ s.media.name }}
              </option>
            </select>
            <div class="row muted">
              <span>{{ t.media.width_mm }} × {{ t.media.length_mm }} mm</span
              ><span>圆角 · {{ t.media.dpi }} dpi</span>
            </div>
            <h2>安全边界 <small>mm</small></h2>
            <div class="grid">
              <label v-for="(label, i) in ['左', '右', '上', '下']"
                >{{ label
                }}<input
                  type="number"
                  min="0"
                  step="0.1"
                  :value="viewMargins[i]"
                  @change="updateMargin(i, $event)"
              /></label>
            </div>
            <small>越界仅提示，打印时保留内容</small>
            <h2>打印范围 <small>mm</small></h2>
            <select
              aria-label="打印范围"
              :value="t.area?.kind || 'full'"
              @change="setArea(($event.target as HTMLSelectElement).value)"
            >
              <option value="full">整张</option>
              <option value="rect">自定义矩形</option>
              <option value="edge">靠边区域</option>
            </select>
            <div v-if="t.area?.kind === 'rect'" class="grid">
              <label v-for="(k, i) in ['x_mm', 'y_mm', 'width_mm', 'height_mm']"
                >{{ ["X", "Y", "宽", "高"][i]
                }}<input
                  type="number"
                  min="0"
                  step=".1"
                  v-model.number="t.area[k]"
              /></label>
            </div>
            <div v-if="t.area?.kind === 'edge'" class="grid">
              <select aria-label="基准边" v-model="t.area.edge">
                <option
                  v-for="(name, k) in {
                    left: '左',
                    right: '右',
                    top: '上',
                    bottom: '下',
                  }"
                  :value="k"
                >
                  {{ name }}
                </option></select
              ><input
                aria-label="范围毫米"
                type="number"
                step=".1"
                v-model.number="t.area.mm"
              />
            </div>
            <small v-if="t.area?.kind && t.area.kind !== 'full'"
              >按默认阅读方向定位，仅打印范围内墨点</small
            >
          </template>
          <template v-if="tab === '模板'">
            <h2>当前纸型模板</h2>
            <select
              aria-label="模板"
              v-model="templateChoice"
              @change="
                useTemplate(
                  templates.find((s) => s.template.id === templateChoice)!,
                )
              "
            >
              <option value="" disabled>选择模板</option>
              <option v-for="s in templates" :value="s.template.id">
                {{ s.custom ? "我的 · " : "" }}{{ s.template.name }}
              </option>
            </select>
            <label>名称<input v-model="t.name" /></label>
            <div class="grid">
              <button class="primary" @click="save()">保存</button
              ><button @click="save(true)">另存为</button
              ><button @click="upload('template')">导入</button
              ><button @click="exportTemplate">导出</button>
            </div>
            <button
              @click="
                t.elements = [];
                chooseStock(stock!);
                useTemplate({ template: t, values: {} });
              "
            >
              新建空白标签
            </button>
            <button
              class="danger"
              v-if="cat.templates.some((s: Obj) => s.id === t?.id)"
              @click="deleteTemplate"
            >
              删除模板
            </button>
          </template>
          <template v-if="tab === '数据'">
            <h2>批量数据</h2>
            <button @click="upload('data')">导入 Excel / CSV</button>
            <div v-if="rows.length > 1" class="row">
              {{ rows.length }} 条记录<button
                @click="
                  rows = [rows[page]];
                  page = 0;
                "
              >
                解除绑定
              </button>
            </div>
            <label v-else
              >记录数<input
                type="number"
                min="1"
                :max="cat.limit"
                v-model.number="count"
            /></label>
            <div class="grid">
              <label
                >起始<input type="number" v-model.number="seq.start" /></label
              ><label
                >步长<input type="number" v-model.number="seq.step" /></label
              ><label
                >补零<input
                  type="number"
                  min="0"
                  max="18"
                  v-model.number="seq.pad"
              /></label>
            </div>
            <small>使用 {seq} 插入序号，{名称} 引用数据列</small>
            <template v-if="rows[rows.length > 1 ? page : 0]"
              ><label v-for="k in fields" :key="k"
                >{{ k
                }}<input v-model="rows[rows.length > 1 ? page : 0][k]" /></label
            ></template>
          </template>
          <template v-if="tab === '属性'">
            <p v-if="!current">请在画布或图层中选择元素</p>
            <template v-else>
              <h2>{{ tools[current.kind][0] }}</h2>
              <textarea
                v-if="contentHints[current.kind]"
                ref="textInput"
                aria-label="内容"
                v-model="current.text"
                :placeholder="focus ? '' : contentHints[current.kind]"
                @focus="focus = true"
                @blur="focus = false"
              />
              <button v-if="currentItem?.breaks" @click="showBreaks">
                调整料号断点</button
              ><small v-if="currentItem?.error" class="warn">{{
                currentItem.error
              }}</small>
              <template v-if="current.kind === 'Text'"
                ><select aria-label="字体" v-model="current.font_family">
                  <option :value="undefined">{{ cat.font }}（默认）</option>
                  <option v-for="f in cat.fonts" :value="f">{{ f }}</option>
                </select>
                <label
                  >字号 · 点<input
                    type="number"
                    min="1"
                    max="384"
                    v-model.number="current.font_size" /></label
              ></template>
              <div class="grid">
                <label v-for="k in ['x', 'y']"
                  >{{ k.toUpperCase()
                  }}<input type="number" v-model.number="current[k]"
                /></label>
                <label v-if="['Qr', 'Barcode'].includes(current.kind)"
                  >模块<input
                    type="number"
                    min="1"
                    v-model.number="current.module_size"
                /></label>
                <label v-if="!['Qr', 'Barcode', 'Text'].includes(current.kind)"
                  >宽<input type="number" min="1" v-model.number="current.w"
                /></label>
                <label v-if="!['Qr', 'Text'].includes(current.kind)"
                  >高<input type="number" min="1" v-model.number="current.h"
                /></label>
              </div>
              <template v-if="current.picture"
                ><label
                  >阈值<input
                    type="number"
                    min="0"
                    max="255"
                    v-model.number="current.picture.threshold"
                /></label>
                <div class="row">
                  <label
                    ><input
                      type="checkbox"
                      v-model="current.picture.dither"
                    />抖动</label
                  ><label
                    ><input
                      type="checkbox"
                      v-model="current.picture.invert"
                    />反色</label
                  >
                </div></template
              >
              <template v-if="['Rectangle', 'Ellipse'].includes(current.kind)"
                ><label
                  >线宽<input
                    type="number"
                    min="1"
                    v-model.number="current.stroke_dots" /></label
                ><label
                  ><input type="checkbox" v-model="current.filled" />填充</label
                ></template
              >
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
                      :d="
                        'M' +
                        [6, 5, 4][i % 3] +
                        ' 9h14M' +
                        [6, 8, 10][i % 3] +
                        ' 15h8'
                      "
                      stroke-width="3"
                    />
                  </svg>
                </button>
              </div>
              <div class="row">
                <button
                  @click="current.rotation = (current.rotation + 90) % 360"
                >
                  ↻ {{ rotated }}°</button
                ><button @click="duplicate">复制</button>
              </div>
            </template></template
          >
        </aside>
      </main></template
    >
    <div v-else class="loading">
      正在打开打印中心… <button @click="reload">重试</button>
    </div>
    <input hidden ref="file" type="file" @change="imported" />
    <dialog ref="mapDialog">
      <template v-if="mapping"
        ><h2>匹配数据列</h2>
        <select
          v-if="mapping.sheets.length"
          v-model="mapping.sheet"
          @change="reimport"
        >
          <option v-for="s in mapping.sheets">{{ s }}</option>
        </select>
        <div class="row" v-for="(k, i) in mapping.data.fields">
          <label
            >{{ k
            }}<select v-model="mapping.columns[i]">
              <option :value="null">固定内容</option>
              <option v-for="(h, j) in mapping.table.headers" :value="j">
                {{ h }}
              </option>
            </select></label
          ><input
            v-if="mapping.columns[i] == null"
            :aria-label="k"
            v-model="mapping.fixed[k]"
          />
        </div>
        <footer>
          <button @click="mapDialog?.close()">取消</button
          ><button class="primary" @click="applyMap">
            导入 {{ mapping.table.rows.length }} 条
          </button>
        </footer></template
      >
    </dialog>
    <dialog ref="confirmDialog">
      <h2>确认打印</h2>
      <select v-model="device" aria-label="选择设备">
        <option value="">选择打印机</option>
        <option
          v-for="m in devices.filter((m) => m.model === model)"
          :value="m.id"
        >
          {{ m.alias }} · {{ link(m) }}
        </option>
      </select>
      <p v-if="!devices.some((m) => m.model === model)">
        未发现 {{ model }}，请开机或在打印中心重连。
      </p>
      <p v-if="machine && machine.media !== t?.media.id">
        请换上 {{ t?.media.name }} 后确认。
      </p>
      <label v-if="model === 'P0'"
        >链路<select v-model="transport">
          <option value="">自动（优先 USB）</option>
          <option value="usb">USB</option>
          <option value="ble">BLE</option>
        </select></label
      >
      <footer>
        <button @click="confirmDialog?.close()">取消</button
        ><button class="primary" :disabled="busy" @click="send(all, true)">
          {{
            machine && machine.media !== t?.media.id ? "已换纸并打印" : "打印"
          }}
        </button>
      </footer>
    </dialog>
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
    <dialog ref="alertDialog" @close="error = ''">
      <h2>操作未完成</h2>
      <p>{{ error }}</p>
      <footer>
        <button autofocus @click="alertDialog?.close()">关闭</button>
      </footer>
    </dialog>
  </div>
</template>
