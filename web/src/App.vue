<script setup lang="ts">
import {
  ref,
  computed,
  getCurrentInstance,
  onUnmounted,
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
import { useEditor } from "./editor";
import { usePreview } from "./usePreview";
import { tools, actions, icons, iconField, binding, newField } from "./tools";
import { place, paperArea } from "./geometry";
import ElementPanel from "./ElementPanel.vue";
import StockPanel from "./StockPanel.vue";
useLive();
const center = ref(false),
  centerJob = ref(""),
  pane = ref("画布"),
  model = ref("P2"),
  device = ref("");
const newTemplateId = ref("");
const t = ref<Obj>(),
  turns = ref(0),
  margins = ref([1, 1, 1, 1]),
  page = ref(0),
  copies = ref(1),
  count = ref(1),
  seq = ref({ start: 1, step: 1, pad: 4 });
const rows = ref<Obj[]>([{}]),
  art = ref<Obj>(),
  focus = ref(false),
  panel = ref<InstanceType<typeof ElementPanel>>(),
  file = ref<HTMLInputElement>(),
  fileKind = ref(""),
  mapping = ref<Obj>(),
  mapDialog = ref<HTMLDialogElement>(),
  confirmDialog = ref<HTMLDialogElement>(),
  alertDialog = ref<HTMLDialogElement>(),
  all = ref(false),
  printerSelect = ref<HTMLSelectElement>();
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
const registered = computed(
  () => stocks.value.find((s) => s.media.id === machine.value?.media)?.media,
);
const stockMismatch = computed(
  () => !!machine.value && registered.value?.id !== t.value?.media.id,
);
function dimensions(media: Obj) {
  return media.width_mm + " × " + media.length_mm;
}
const job = computed(() =>
    state.value.jobs.find((j: Obj) => j.id === active.value),
  ),
  total = computed(() =>
    rows.value.length > 1 ? rows.value.length : count.value,
  );
const validRecords = computed(() =>
  Number.isInteger(total.value) && total.value >= 1 && total.value <= cat.value!.limit,
);
const maxCopies = computed(() =>
  validRecords.value ? Math.floor(cat.value!.limit / total.value) : 1,
);
const validCopies = computed(() =>
  Number.isInteger(copies.value) && copies.value >= 1 && copies.value <= maxCopies.value,
);
const batchSize = computed(() =>
  validRecords.value && validCopies.value ? total.value * copies.value : undefined,
);
const canvas = ref<InstanceType<typeof Canvas>>();
const editor = useEditor(
  t,
  rows,
  count,
  seq,
  page,
  art,
  turns,
  margins,
  center,
  model,
  () => !!canvas.value?.textDirty,
);
const {
  view,
  area,
  elements,
  selection,
  selected,
  current,
  row,
  history,
  select,
  pick,
  remove,
  reorder,
  change,
  text,
  addFields,
  duplicate,
} = editor;
const { canUndo, canRedo, dirty, dataDirty, layoutDirty } = history;
const guide = ref(true),
  showArea = ref(true),
  snap = ref(true);
const openDialog = ref<HTMLDialogElement>(),
  fileMenu = ref<HTMLDetailsElement>(),
  extraDialog = ref<HTMLDialogElement>();
const toolbarWidth = ref(window.innerWidth);
function updateToolbarWidth() {
  toolbarWidth.value = window.innerWidth;
}
onMounted(() => window.addEventListener("resize", updateToolbarWidth));
onUnmounted(() => window.removeEventListener("resize", updateToolbarWidth));
const editActions = computed(() => [
  { label: "撤销", disabled: !canUndo.value, run: () => history.restore() },
  { label: "重做", disabled: !canRedo.value, run: () => history.restore(true) },
  { label: "复制", disabled: !current.value, run: () => duplicate() },
]);
const tabLayer = ref("图层"),
  layerFrom = ref(-1);
const saving = ref(false),
  preparing = ref(false);

watch(selected, async (i) => {
  await nextTick();
  document
    .querySelector('[data-layer="' + i + '"]')
    ?.scrollIntoView({ block: "nearest" });
});
function canReplace() {
  return (
    !dirty.value ||
    window.confirm("当前布局或数据尚未保存，确定放弃更改并切换？")
  );
}
function blank() {
  if (!canReplace()) return;
  t.value!.elements = [];
  chooseStock(stock.value);
  useTemplate({ template: t.value, values: {} });
}
function openTemplate(v: Obj) {
  if (!canReplace()) return;
  useTemplate(v);
  openDialog.value?.close();
  pane.value = "画布";
}
function fileAction(action: string) {
  if (fileMenu.value) fileMenu.value.open = false;
  switch (action) {
    case "新建":
      return blank();
    case "打开":
      return openDialog.value?.showModal();
    case "保存":
      return save();
    case "另存为":
      return save(true);
    case "导入模板":
      return upload("template");
    case "导出模板":
      return exportTemplate();
    case "导出点阵":
      return exportImage();
    case "删除模板":
      return deleteTemplate();
  }
}
function closeMenu(e: Event) {
  if (fileMenu.value && !fileMenu.value.contains(e.target as Node))
    fileMenu.value.open = false;
}
onMounted(() => window.addEventListener("keydown", keyboard, true));
onUnmounted(() => window.removeEventListener("keydown", keyboard, true));
onMounted(() => document.addEventListener("pointerdown", closeMenu));
onUnmounted(() => document.removeEventListener("pointerdown", closeMenu));
function clearOutside() {
  ensurePreview();
  const outside = new Set(
    art
      .value!.items.filter((item: Obj) => item.outside)
      .map((item: Obj) => item.field.id),
  );
  t.value!.elements = elements.value.filter((f) => !outside.has(f.id));
  select([]);
}
async function exportImage() {
  canvas.value?.finishText();
  await ready();
  download(art.value!.image, t.value!.name + ".png");
}
function displayLayer(f: Obj) {
  const key = binding(f);
  const edit = previewDraft.value;
  if (
    edit &&
    "value" in edit &&
    (edit.id === f.id || (key && key === binding(current.value)))
  )
    return edit.value || tools[f.kind][0];
  return (key ? row.value[key] : f.text) || tools[f.kind][0];
}
function setArea(value: Obj) {
  // A fitted text block spanning the entire original print window follows the new one.
  const old = paperArea(
    t.value!.area ?? { kind: "full" },
    view.value,
    model.value,
    t.value!.media.dpi,
  );
  const follow = elements.value.filter(
    (f) =>
      (f.auto_size || f.detail_fields?.length) &&
      f.x === old[0] &&
      f.y === old[1] &&
      (f.rotation % 180 ? f.h : f.w) === old[2] &&
      (f.rotation % 180 ? f.w : f.h) === old[3],
  );
  t.value!.area = value;
  if (follow.length) {
    const [x, y, w, h] = paperArea(
      value,
      view.value,
      model.value,
      t.value!.media.dpi,
    );
    if (w && h)
      for (const f of follow)
        Object.assign(f, {
          x,
          y,
          w: f.rotation % 180 ? h : w,
          h: f.rotation % 180 ? w : h,
        });
  }
}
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
    name: "未命名标签",
    media: clone(s.media),
    elements: t.value?.elements ?? [],
    area: { kind: "full" },
  };
  newTemplateId.value = t.value.id;
  turns.value = s.turns;
  margins.value = [...s.margins];

  art.value = undefined;
  page.value = 0;
  select([]);
  history.reset(elements.value.length > 0 || dataDirty.value);
  nextTick(() => canvas.value?.fitPage());
}
let manualTarget = false;
function target(id: string) {
  device.value = id;
  const m = machine.value;
  if (!m) return;
  model.value = m.model;
  const s = stocks.value.find((s) => s.media.id === m.media) ?? stocks.value[0];
  if (s && s.media.id !== t.value?.media.id) chooseStock(s);
}
function autoTarget() {
  if (
    !cat.value ||
    device.value ||
    dirty.value ||
    manualTarget ||
    previewDraft.value
  )
    return;
  const list = devices.value.filter((m) => m.online);
  if (list.length === 1) target(list[0].id);
}
watch(devices, autoTarget);
function offline() {
  manualTarget = true;
  device.value = "";
  chooseStock(stocks.value[0]);
}
const viewRevision = ref(0);
let viewWrite = Promise.resolve();
function saveView() {
  const sheet = stock.value;
  if (!sheet) return;
  const update = {
    model: model.value,
    media: sheet.media.id,
    turns: turns.value,
    margins: [...margins.value],
  };
  // Preserve edit order even when the user rotates or switches paper during a save.
  const write = viewWrite.then(async () => {
    await api("view", update);
    const changed = sheet.margins.some(
      (m: number, i: number) => m !== update.margins[i],
    );
    Object.assign(sheet, { turns: update.turns, margins: update.margins });
    if (stock.value === sheet && changed) viewRevision.value++;
  });
  viewWrite = write.catch((err) => {
    if (
      stock.value === sheet &&
      turns.value === update.turns &&
      margins.value.every((m, i) => m === update.margins[i])
    ) {
      turns.value = sheet.turns;
      margins.value = [...sheet.margins];
    }
    fail(err);
  });
  return viewWrite;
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
const {
  draft: previewDraft,
  pending,
  error: renderError,
  refresh,
  ensurePreview,
  ready,
} = usePreview(layout, viewRevision, art);
watch(total, (n) => {
  if (page.value >= n) page.value = Math.max(0, n - 1);
});
const viewSize = computed(() => [area.value.sheet.w, area.value.sheet.h]);
const extras = ref(""),
  dropAt = ref<{ x: number; y: number }>(),
  tableRows = ref(2),
  tableColumns = ref(2);
function finishInsert(list: Obj[]) {
  addFields(list);
  pane.value = "画布";
  extraDialog.value?.close();
}
function insert(kind: string, x?: number, y?: number) {
  dropAt.value = x === undefined || y === undefined ? undefined : { x, y };
  if (kind === "Image") return upload("image");
  if (["Icon", "Date", "Table"].includes(kind)) {
    extras.value = kind;
    extraDialog.value?.showModal();
    return;
  }
  return add(kind);
}
function dragStart(e: DragEvent, kind: string) {
  e.dataTransfer?.setData("text/plain", kind);
}
function drawLine() {
  pane.value = "画布";
  nextTick(() => canvas.value?.armLine());
}
async function add(kind: string, extra: Obj = {}) {
  if (!tools[kind]) return;
  const v = view.value,
    region = area.value.effective;
  const { x, y } = dropAt.value ?? {
    x: region.x + region.w / 2,
    y: region.y + region.h / 2,
  };
  const sizes: Record<string, number[]> = {
    Text: [60, 16],
    Seq: [48, 16],
    Qr: [58, 58],
    Barcode: [112, 36],
    Line: [80, 1],
    Rectangle: [80, 40],
    Ellipse: [48, 48],
    Image: [extra.w, extra.h],
    Date: [88, 16],
    Table: [128, 64],
    Icon: [36, 36],
  };
  const [width, height] = sizes[kind],
    factor = Math.min(1, region.w / width, region.h / height);
  const w = Math.max(1, Math.floor(width * factor)),
    h = Math.max(1, Math.floor(height * factor));
  const left = Math.round(x - w / 2),
    top = Math.round(y - h / 2);
  if (kind === "Table") {
    const r = tableRows.value,
      c = tableColumns.value;
    if (
      !Number.isInteger(r) ||
      !Number.isInteger(c) ||
      r < 1 ||
      c < 1 ||
      r + c + 2 > cat.value!.maxFields - elements.value.length
    )
      throw Error(
        "行列数须为正整数，每条表格线占一层，当前还可添加 " +
          (cat.value!.maxFields - elements.value.length) +
          " 层",
      );
    const list: Obj[] = [];
    for (const horizontal of [true, false]) {
      const n = horizontal ? r : c;
      for (let i = 0; i <= n; i++) {
        const box = {
          x: left + (horizontal ? 0 : Math.round((i * (w - 1)) / n)),
          y: top + (horizontal ? Math.round((i * (h - 1)) / n) : 0),
          w: horizontal ? w : 1,
          h: horizontal ? 1 : h,
        };
        list.push(place(newField("Line", box.w, box.h, turns.value), box, v));
      }
    }
    finishInsert(list);
    return;
  }
  const f = newField(kind, w, h, turns.value, { ...extra, w, h });
  finishInsert([place(f, { x: left, y: top, w, h }, v)]);
  const i = selected.value;
  await nextTick();
  if (kind === "Text") canvas.value?.editText(i);
  else if (kind === "Qr" || kind === "Barcode") {
    if (window.matchMedia("(max-width: 760px)").matches) pane.value = "面板";
    await nextTick();
    panel.value?.focusContent();
  }
}
function stamp(withTime: boolean) {
  const d = new Date(),
    two = (n: number) => String(n).padStart(2, "0");
  const date = [d.getFullYear(), two(d.getMonth() + 1), two(d.getDate())].join(
    "-",
  );
  return add("Date", {
    text:
      date +
      (withTime ? " " + two(d.getHours()) + ":" + two(d.getMinutes()) : ""),
  });
}
function useTemplate(v: Obj) {
  t.value = clone(v.template);
  rows.value = [clone(v.values)];
  page.value = 0;
  count.value = 1;
  seq.value = { start: 1, step: 1, pad: 4 };
  pick(-1);
  art.value = undefined;
  history.reset();
  notice.value = "";
  nextTick(() => canvas.value?.fitPage());
}
const isSavedTemplate = computed(() =>
  cat.value?.templates.some((s: Obj) => s.id === t.value?.id),
);
const templateTitle = computed(() =>
  isSavedTemplate.value || t.value?.id !== newTemplateId.value ? t.value?.name : "",
);
const templateActions = ["新建", "打开", "保存", "另存为"];
const transferActions = ["导入模板", "导出模板", "导出点阵"];
const fileGroups = computed(() => {
  const compact = toolbarWidth.value <= 760;
  const wide = toolbarWidth.value > 960;
  const remove = isSavedTemplate.value ? ["删除模板"] : [];
  return {
    header: compact ? [] : wide ? [...templateActions, ...remove] : templateActions,
    toolbar: wide ? transferActions : [],
    menu: wide ? [] : [...(compact ? templateActions : []), ...transferActions, ...remove],
  };
});
function fileDisabled(op: string) {
  return saving.value && (op === "保存" || op === "另存为");
}
async function save(copy = false) {
  if (saving.value) return;
  canvas.value?.finishText();
  const draft = t.value!;
  let name = draft.name;
  if (copy || !isSavedTemplate.value) {
    const answer = window.prompt(
      copy ? "另存为" : "请填写模板名称",
      copy ? draft.name + " 副本" : "",
    );
    if (answer === null) return;
    name = answer.trim();
    if (!name) throw Error("请填写模板名称");
  }
  const before = history.template.value;
  saving.value = true;
  try {
    const list = await api("save", {
      template: { ...draft, id: copy ? uuid() : draft.id, name },
    });
    cat.value!.templates = list;
    if (t.value !== draft) return;
    const saved = list.at(-1);
    const state = JSON.parse(before);
    draft.name = saved.name;
    t.value.id = saved.id;
    state.name = saved.name;
    state.id = saved.id;
    history.markSaved(state);
    notice.value = layoutDirty.value
      ? "已保存上一版，当前修改尚未保存"
      : dataDirty.value
        ? "模板已保存，填写的数据仅本次使用"
        : "模板已保存";
  } finally {
    saving.value = false;
  }
}
async function exportTemplate() {
  canvas.value?.finishText();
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
    if (!canReplace()) return;
    value.id = uuid();
    for (const f of value.elements) f.id = uuid();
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
  if (busy.value || preparing.value) return;
  canvas.value?.finishText();
  const target = device.value,
    quantity = copies.value,
    stockId = machine.value?.media;
  preparing.value = true;
  try {
    await ready();
    if (center.value || (confirmed && !confirmDialog.value?.open)) return;
    if (
      target !== device.value ||
      quantity !== copies.value ||
      stockId !== machine.value?.media
    )
      throw Error("内容或打印设置已变化，请核对后重新打印");
    await sendReviewed(batch, confirmed);
  } finally {
    preparing.value = false;
  }
}
async function sendReviewed(batch: boolean, confirmed: boolean) {
  if (!online.value) throw Error("打印中心已断开，恢复后再提交");
  ensurePreview();
  if (!t.value!.elements.length) throw Error("请先添加标签内容");
  if (!validRecords.value)
    throw Error("记录数须为 1 至 " + cat.value!.limit);
  if (batch && !validCopies.value)
    throw Error("份数须为 1 至 " + maxCopies.value);
  const m = machine.value;
  if (!m) {
    confirmDialog.value?.close();
    printerSelect.value?.focus();
    active.value = "";
    notice.value = device.value ? "所选设备不可用，请在打印中心核对" : "请在顶栏选择打印机";
    return;
  }
  if (!confirmed && m.media !== t.value!.media.id) {
    all.value = batch;
    confirmDialog.value?.showModal();
    return;
  }
  await submit({
    ...layout.value,
    all: batch,
    copies: batch ? copies.value : 1,
    device: m.id,
    preview_id: art.value!.preview_id,
    confirm_stock: confirmed,
    previous_stock: m.media,
  });
  confirmDialog.value?.close();
}
function wheel(e: WheelEvent) {
  const el = e.target as HTMLInputElement;
  if (
    el.type !== "number" ||
    el.readOnly ||
    el.disabled ||
    el !== document.activeElement
  )
    return;
  e.preventDefault();
  if (e.deltaY < 0) el.stepUp();
  else el.stepDown();
  el.dispatchEvent(new Event("input", { bubbles: true }));
  el.dispatchEvent(new Event("change", { bubbles: true }));
}
const layers = computed(() =>
  elements.value.map((f, i) => ({ f, i })).reverse(),
);
const warning = computed(() =>
  art.value?.items.some((i: Obj) => i.excess.some((v: number) => v > 0)),
);
async function deleteTemplate() {
  if (confirm("删除已保存的模板？")) {
    cat.value!.templates = await api("delete", { id: t.value!.id });
  }
}
async function reload() {
  await load();
  chooseStock(stocks.value[0]);
  autoTarget();
}
function keyboard(e: KeyboardEvent) {
  if (e.key === "Escape" && fileMenu.value?.open) fileMenu.value.open = false;
  if (
    e.isComposing ||
    center.value ||
    !t.value ||
    document.querySelector("dialog[open]")
  )
    return;
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
    e.preventDefault();
    save(e.shiftKey).catch(fail);
  }
}
const feedback = computed(() =>
  !online.value
    ? "连接中断，正在重连"
    : (renderError.value && "预览未更新 · " + renderError.value) ||
      (busy.value
        ? "正在提交…"
        : preparing.value
          ? "正在核对点阵…"
          : job.value
            ? receipt(job.value)
            : notice.value),
);
function startReorder(e: DragEvent, i: number) {
  layerFrom.value = i;
  e.dataTransfer?.setData("application/x-layer", String(i));
}
function dropLayer(i: number) {
  if (layerFrom.value >= 0) reorder(layerFrom.value, i);
  layerFrom.value = -1;
}
function selectLayer(i: number, e: MouseEvent) {
  pick(i, e.shiftKey);
  pane.value = "画布";
}
</script>
<template>
  <div
    class="shell"
    @wheel="wheel"
    @focusout="history.endInput()"
  >
    <header>
      <strong class="brand"
        ><img :src="'/printer.svg'" alt="" />LabelPrinter</strong
      >
      <template v-if="!center && t">
        <div class="file-bar">
          <button
            v-for="op in fileGroups.header"
            :key="op"
            :class="{ danger: op === '删除模板' }"
            :disabled="fileDisabled(op)"
            @click="fileAction(op)"
          >
            {{ op }}
          </button>
          <details v-if="fileGroups.menu.length" ref="fileMenu" class="file-menu">
            <summary>
              {{ fileGroups.header.length ? "更多" : "文件" }}
              <svg viewBox="0 0 16 16" aria-hidden="true">
                <path d="m3 5.5 5 5 5-5" />
              </svg>
            </summary>
            <div>
              <small class="menu-title" v-if="templateTitle">{{ templateTitle }}</small>
              <button
                v-for="op in fileGroups.menu"
                :key="op"
                :class="{ danger: op === '删除模板' }"
                :disabled="fileDisabled(op)"
                @click="fileAction(op)"
              >
                {{ op }}
              </button>
            </div>
          </details>
          <span v-if="templateTitle" class="template-name" :title="templateTitle">
            {{ templateTitle }}
          </span>
          <small
            v-if="dirty"
            class="unsaved"
            title="保存模板只保存布局，填写的数据仅本次使用"
          >{{ layoutDirty ? "未保存" : dataDirty ? "临时数据" : "" }}</small>
        </div>
      </template>
      <span v-if="center || !online" class="host" :class="{ warn: !online }">
        {{ online ? "中心已连接" : "中心重连中" }}
      </span>
      <template v-if="!center && t">
        <select
          ref="printerSelect"
          aria-label="打印机"
          :value="device"
          @change="
            manualTarget = true;
            target(($event.target as HTMLSelectElement).value);
          "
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
        <span class="paper-info" :class="{ warn: stockMismatch }">
          <template v-if="!machine">离线编辑</template>
          <template v-else-if="registered"
            >已登记 {{ dimensions(registered) }} mm</template
          >
          <template v-else>待登记</template>
        </span>
      </template>
      <button class="switch" @click="centerJob = ''; center = !center">
        {{ center ? "编辑器" : "打印中心" }}
      </button>
    </header>
    <Center v-if="center && cat" :initial-job="centerJob" />
    <template v-else-if="t && cat">
      <div class="commandbar">
        <div class="edit-actions">
          <template v-for="action in editActions" :key="action.label">
            <i v-if="action.label === '复制'"></i>
            <button
              :aria-label="action.label"
              :title="action.label"
              :disabled="action.disabled"
              @click="action.run()"
            >
              <svg viewBox="0 0 24 24"><path :d="actions[action.label]" /></svg>
              <span>{{ action.label }}</span>
            </button>
          </template>
          <i></i>
          <button
            aria-label="吸附"
            title="对齐吸附 · 按住 Option 暂停"
            :aria-pressed="snap"
            @click="snap = !snap"
          >
            <svg viewBox="0 0 24 24">
              <path
                d="M4 4v9a8 8 0 0 0 16 0V4h-5v9a3 3 0 0 1-6 0V4ZM4 8h5m6 0h5"
              /></svg
            ><span>吸附</span>
          </button>
          <template v-if="fileGroups.toolbar.length">
            <i></i>
            <button
              v-for="op in fileGroups.toolbar"
              :key="op"
              :aria-label="op"
              :title="op"
              @click="fileAction(op)"
            >
              <svg viewBox="0 0 24 24"><path :d="actions[op]" /></svg>
              <span>{{ op }}</span>
            </button>
          </template>
        </div>
        <div class="print-actions">
          <template v-if="total > 1">
            <button aria-label="上一张" :disabled="page === 0" @click="page--">
              ‹
            </button>
            <span>{{ page + 1 }} / {{ total }}</span>
            <button
              aria-label="下一张"
              :disabled="page + 1 >= total"
              @click="page++"
            >
              ›
            </button>
          </template>
          <label>份数<input
              type="number"
              min="1"
              :max="maxCopies"
              required
              :aria-invalid="!validCopies"
              v-model.number="copies"
          /></label>
          <small v-if="!validRecords" class="warn" role="alert">记录数应为 1～{{ cat.limit }} 的整数</small>
          <small v-else-if="!validCopies" class="warn" role="alert">份数应为 1～{{ maxCopies }} 的整数</small>
          <button
            class="primary"
            :disabled="busy || preparing || !validRecords || (total === 1 && !validCopies)"
            @click="send(total === 1 && copies > 1)"
          >
            <svg viewBox="0 0 24 24"><path :d="actions.打印" /></svg>
            {{ total > 1 ? "打印这张" : batchSize && batchSize > 1 ? "打印 " + batchSize + " 张" : "打印" }}
          </button>
          <button
            v-if="total > 1"
            :disabled="busy || preparing || !batchSize"
            @click="send(true)"
          >
            打印全部{{ batchSize ? " " + batchSize + " 张" : "" }}
          </button>
        </div>
      </div>
      <nav class="narrow">
        <button
          v-for="v in ['组件', '画布', '面板']"
          :aria-pressed="pane === v"
          @click="pane = v"
        >
          {{ v === "面板" ? "属性" : v }}
        </button>
      </nav>
      <main class="workspace" :data-pane="pane">
        <aside class="left">
          <section class="palette">
            <h2>组件</h2>
            <div class="tools">
              <button
                v-for="([label, path], key) in tools"
                :key="key"
                draggable="true"
                @dragstart="dragStart($event, String(key))"
                @click="insert(String(key))"
              >
                <svg viewBox="0 0 24 24"><path :d="path" /></svg>{{ label }}
              </button>
            </div>
          </section>
          <nav class="layer-tabs">
            <button
              v-for="name in ['图层', '数据源']"
              :aria-pressed="tabLayer === name"
              @click="tabLayer = name"
            >
              {{ name
              }}<small v-if="name === '图层'"> {{ elements.length }}</small>
            </button>
          </nav>
          <div class="layer-panel" v-show="tabLayer === '图层'">
            <div class="layer-list">
              <p class="muted" v-if="!layers.length">点击或拖入组件</p>
              <div
                v-for="{ f, i } in layers"
                :key="f.id"
                class="layer"
                :data-layer="i"
                :class="{ selected: selection.includes(i) }"
                draggable="true"
                @dragstart="startReorder($event, i)"
                @dragend="layerFrom = -1"
                @dragover.prevent
                @drop.prevent="dropLayer(i)"
              >
                <button
                  :title="displayLayer(f)"
                  @click="selectLayer(i, $event)"
                >
                  <svg viewBox="0 0 24 24"><path :d="tools[f.kind][1]" /></svg>
                  {{ displayLayer(f) }}
                </button>
                <button
                  v-if="i < elements.length - 1"
                  aria-label="上移"
                  @click="reorder(i, i + 1)"
                >
                  ↑
                </button>
                <button
                  v-if="i > 0"
                  aria-label="下移"
                  @click="reorder(i, i - 1)"
                >
                  ↓
                </button>
                <button aria-label="移除" @click="remove(i)">×</button>
              </div>
            </div>
          </div>
          <div class="data-panel" v-show="tabLayer === '数据源'">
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
            <div class="sequence">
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
          </div>
        </aside>
        <section class="studio">
          <div
            class="editor-notice"
            role="status"
            v-if="feedback || warning || art?.warnings?.length || art?.items.some((i: Obj) => i.outside)"
          >
            <span v-if="feedback" :class="{ warn: renderError || !online }">{{
              feedback
            }}</span>
            <button v-if="renderError" @pointerdown.prevent @click="refresh">
              重试
            </button>
            <span v-if="art?.warnings?.length" class="warn">{{ art.warnings[0] }}</span>
            <span v-if="warning" class="warn">内容超出安全边界</span>
            <button
              v-if="art?.items.some((i: Obj) => i.outside)"
              :disabled="pending || !!renderError"
              @click="clearOutside"
            >
              清除超范围元素
            </button>
            <button
              v-if="job && ['ready', 'sending'].includes(job.phase)"
              @click="api('stop', { id: job.id })"
            >
              停止后续打印
            </button>
            <button
              v-if="job && ['held', 'uncertain'].includes(job.phase)"
              @click="centerJob = job.id; center = true"
            >
              查看任务
            </button>
            <button
              v-if="job || notice"
              aria-label="关闭反馈"
              @click="
                active = '';
                notice = '';
              "
            >
              ×
            </button>
          </div>
          <Canvas
            ref="canvas"
            :template="t"
            :art="art"
            :turns="turns"
            :selected="selected"
            :selection="selection"
            :areas="area"
            :focus="focus"
            :guide="guide"
            :show-area="showArea"
            :values="row"
            :page-index="page"
            :preview-error="renderError"
            @preview="previewDraft = $event"
            :pending="pending"
            :snap="snap"
            @pick="pick"
            @select="select"
            @remove="remove"
            @change="change"
            @insert="insert"
            @text="text"
            @rotate="
              turns = (turns + 1) % 4;
              saveView();
            "
            @draw-line="finishInsert([$event])"
          />
        </section>
        <aside class="right">
          <StockPanel
            v-if="!current"
            :t="t"
            :model="model"
            :turns="turns"
            :stocks="stocks"
            :view-margins="viewMargins"
            v-model:guide="guide"
            v-model:show-area="showArea"
            @stock="chooseStock"
            @margin="updateMargin"
            @area="setArea"
          />
          <ElementPanel
            v-else
            ref="panel"
            :editor="editor"
            :batch="rows.length > 1"
            :draft="previewDraft"
            :preview-error="renderError"
            :pending="pending"
            :turns="turns"
            v-model:focus="focus"
            @draw-line="drawLine"
          />
        </aside></main
    ></template>
    <div class="loading" v-else>
      正在打开打印中心… <button @click="reload">重试</button>
    </div>
    <dialog ref="openDialog" class="library">
      <div class="row">
        <h2>打开模板</h2>
        <small>{{ t?.media.name }}</small>
      </div>
      <p v-if="!templates.length">该规格暂无模板，可导入模板文件。</p>
      <div class="template-list">
        <button
          v-for="entry in templates"
          :key="entry.template.id"
          @click="openTemplate(entry)"
        >
          {{ entry.template.name }}
          <small>{{ entry.custom ? "我的" : "预设" }}</small>
        </button>
      </div>
      <footer>
        <button
          @click="
            openDialog?.close();
            upload('template');
          "
        >
          导入模板</button
        ><button @click="openDialog?.close()">取消</button>
      </footer>
    </dialog>
    <dialog ref="extraDialog">
      <h2>{{ tools[extras]?.[0] }}</h2>
      <div class="icons" v-if="extras === 'Icon'">
        <button
          v-for="(path, label) in icons"
          :aria-label="String(label)"
          :title="String(label)"
          @click="add('Icon', iconField(path))"
        >
          <svg viewBox="0 0 24 24"><path :d="path" /></svg>
        </button>
      </div>
      <template v-if="extras === 'Date'">
        <p>插入此刻的本地时间，打印时保持不变。</p>
        <div class="row">
          <button @click="stamp(false)">仅日期</button
          ><button @click="stamp(true)">日期和时间</button>
        </div>
      </template>
      <template v-if="extras === 'Table'"
        ><div class="grid">
          <label
            >行数<input type="number" min="1" v-model.number="tableRows"
          /></label>
          <label
            >列数<input type="number" min="1" v-model.number="tableColumns"
          /></label>
        </div>
        <small>表格由可单独调整的线条组成，插入后整体选中。</small></template
      >
      <footer>
        <button @click="extraDialog?.close()">取消</button
        ><button
          v-if="extras === 'Table'"
          class="primary"
          @click="add('Table')"
        >
          插入表格
        </button>
      </footer>
    </dialog>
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
      <h2>确认换纸</h2>
      <p v-if="machine">请为 {{ machine.alias }} 换上 {{ t?.media.name }} 后确认。</p>
      <p v-else>所选设备不可用，请在打印中心核对。</p>
      <p v-if="machine">本次打印 {{ all ? batchSize : 1 }} 张</p>
      <footer>
        <button @click="confirmDialog?.close()">取消</button
        ><button
          class="primary"
          :disabled="busy || preparing || !machine"
          @click="send(all, true)"
        >
          已换纸并打印
        </button>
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
