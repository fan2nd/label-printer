import { computed, onMounted, onUnmounted, ref, type Ref } from "vue";
import { catalog, clone, error, uuid, type Obj } from "./api";
import {
  aligned,
  bounds,
  distributed,
  fieldBox,
  place,
  regions,
  paperArea,
  resized,
  type View,
  type Rect,
} from "./geometry";
import { useHistory } from "./history";
import { binding } from "./tools";

export function useEditor(
  t: Ref<Obj | undefined>,
  rows: Ref<Obj[]>,
  count: Ref<number>,
  seq: Ref<Obj>,
  page: Ref<number>,
  art: Ref<Obj | undefined>,
  turns: Ref<number>,
  margins: Ref<number[]>,
  center: Ref<boolean>,
  model: Ref<string>,
  editingText: () => boolean,
) {
  const view = computed<View>(() => ({
    w: t.value?.media.printable_length_dots,
    h: t.value?.media.printable_width_dots,
    turns: turns.value,
  }));
  const area = computed(() =>
    regions(
      view.value,
      margins.value,
      t.value &&
        paperArea(
          t.value.area ?? { kind: "full" },
          view.value,
          model.value,
          t.value.media.dpi,
        ),
      t.value?.media.dpi,
    ),
  );
  const elements = computed<Obj[]>(() => t.value?.elements ?? []);
  const selection = ref<number[]>([]);
  const selected = computed(() => selection.value.at(-1) ?? -1);
  const current = computed(() => elements.value[selected.value]);
  const row = computed(
    () => rows.value[rows.value.length > 1 ? page.value : 0] ?? rows.value[0],
  );
  const reference = ref<"effective" | "sheet" | "area" | "selection">(
    "effective",
  );
  const ids = () =>
    selection.value.map((i) => elements.value[i]?.id).filter(Boolean);
  const indices = (keys: string[]) =>
    keys
      .map((k) => elements.value.findIndex((f) => f.id === k))
      .filter((i) => i >= 0);
  const history = useHistory(
    t,
    rows,
    count,
    seq,
    (keys) => select(indices(keys)),
    ids,
  );
  function select(indices: number[]) {
    const multi = indices.length > 1;
    if (multi !== selection.value.length > 1)
      reference.value = multi ? "selection" : "effective";
    selection.value = indices;
    history.selectionChanged();
  }
  function pick(i: number, extend = false) {
    if (i < 0) return select([]);
    if (!extend) return select([i]);
    select(
      selection.value.includes(i)
        ? selection.value.filter((j) => j !== i)
        : [...selection.value, i],
    );
  }
  function remove(i?: number) {
    const targets = new Set(i === undefined ? selection.value : [i]);
    const keys = ids();
    t.value!.elements = elements.value.filter((_, j) => !targets.has(j));
    select(indices(keys));
  }
  function reorder(from: number, to: number) {
    if (from === to || !elements.value[to]) return;
    const keys = ids(),
      list = elements.value;
    list.splice(to, 0, ...list.splice(from, 1));
    select(indices(keys));
  }
  function change(changes: { i: number; patch: Obj }[]) {
    for (const { i, patch } of changes) {
      const f = elements.value[i];
      if (f && (!patch.id || f.id === patch.id)) Object.assign(f, patch);
    }
  }
  function text(i: number, value: string) {
    const f = elements.value[i],
      key = binding(f);
    if (key) row.value[key] = value;
    else f.text = value;
  }
  const resolved = computed(
    () =>
      new Map<string, Obj>(
        (art.value?.items ?? []).map((item: Obj) => [item.field.id, item]),
      ),
  );
  function box(i: number) {
    const f = elements.value[i];
    return fieldBox(f, view.value, resolved.value.get(f.id)?.field);
  }
  const currentItem = computed(() => resolved.value.get(current.value?.id));
  const rect = computed(() =>
    current.value ? box(selected.value) : undefined,
  );
  function shift(i: number, b: Rect) {
    Object.assign(elements.value[i], place(elements.value[i], b, view.value));
  }
  function align(n: number) {
    const boxes = selection.value.map(box);
    const target =
      reference.value === "selection"
        ? bounds(boxes)
        : area.value[reference.value];
    selection.value.forEach((i, k) => shift(i, aligned(boxes[k], target, n)));
  }
  function distribute(horizontal: boolean) {
    distributed(selection.value.map(box), horizontal).forEach((b, k) =>
      shift(selection.value[k], b),
    );
  }
  function rotateField(angle: number) {
    const f = current.value,
      b = rect.value!;
    const rotation = (angle + 360 - 90 * turns.value) % 360;
    if ((rotation - f.rotation) % 180 !== 0) {
      const next = {
        x: Math.round(b.x + (b.w - b.h) / 2),
        y: Math.round(b.y + (b.h - b.w) / 2),
        w: b.h,
        h: b.w,
      };
      f.rotation = rotation;
      shift(selected.value, next);
    } else f.rotation = rotation;
  }
  const unit = ref("mm");
  const scale = computed(() =>
    unit.value === "mm" ? 25.4 / t.value!.media.dpi : 1,
  );
  function position(k: keyof Rect, e: Event) {
    const el = e.target as HTMLInputElement;
    const dots = Math.round(el.valueAsNumber / scale.value);
    const b = rect.value!,
      f = current.value;
    if (!Number.isFinite(dots) || ((k === "w" || k === "h") && dots < 1)) {
      el.value = String(+(b[k] * scale.value).toFixed(2));
      throw Error("请填写有效坐标，尺寸至少为 1 点");
    }
    if (k === "x" || k === "y") shift(selected.value, { ...b, [k]: dots });
    else {
      const next = resized(
        f,
        b,
        view.value,
        k === "w" ? "e" : "s",
        k === "w" ? dots - b.w : 0,
        k === "h" ? dots - b.h : 0,
        currentItem.value?.field,
      );
      Object.assign(f, next.field);
    }
    el.value = String(+(rect.value![k] * scale.value).toFixed(2));
  }
  function addFields(fields: Obj[]) {
    const n = elements.value.length;
    if (n + fields.length > catalog.value!.maxFields)
      throw Error("当前标签最多可放 " + catalog.value!.maxFields + " 个元素");
    elements.value.push(...fields);
    select(fields.map((_, i) => n + i));
  }
  function selectedFields() {
    return clone(elements.value.filter((_, i) => selection.value.includes(i)));
  }
  function duplicate(list = selectedFields()) {
    const v = view.value;
    addFields(
      list.map((orig) => {
        const f = { ...clone(orig), id: uuid() };
        const b = fieldBox(f, v);
        return place(f, { ...b, x: b.x + 6, y: b.y + 6 }, v);
      }),
    );
  }
  const editing = () =>
    center.value || !t.value || !!document.querySelector("dialog[open]");
  const isInput = () =>
    document.activeElement?.matches(
      "input,textarea,select,[contenteditable=true]",
    );
  function shortcut(e: KeyboardEvent) {
    if (editing() || e.isComposing || isInput()) return;
    const key = e.key.toLowerCase(),
      cmd = e.metaKey || e.ctrlKey;
    if (cmd && key === "z") history.restore(e.shiftKey);
    else if (cmd && key === "a") select(elements.value.map((_, i) => i));
    else if (key === "escape") select([]);
    else if (!current.value) return;
    else if (cmd && key === "d") {
      try {
        duplicate();
      } catch (err) {
        error.value = String(err);
      }
    } else if (key === "delete" || key === "backspace") remove();
    else if (key.startsWith("arrow")) {
      const step = e.shiftKey ? Math.round(t.value!.media.dpi / 25.4) : 1;
      for (const i of selection.value) {
        const b = box(i);
        shift(i, {
          ...b,
          x:
            b.x +
            (key === "arrowright" ? step : key === "arrowleft" ? -step : 0),
          y: b.y + (key === "arrowdown" ? step : key === "arrowup" ? -step : 0),
        });
      }
    } else return;
    e.preventDefault();
  }
  // Only accept object payloads originating from this editor. Plain text stays interoperable.
  let clipboard: Obj[] = [];
  const mime = "application/x-labelprinter-id";
  let token = "";
  function copy(e: ClipboardEvent) {
    if (editing() || isInput() || !current.value || !e.clipboardData) return;
    clipboard = selectedFields();
    token = uuid();
    e.clipboardData.setData(mime, token);
    e.clipboardData.setData(
      "text/plain",
      clipboard.map((f) => row.value[binding(f) ?? ""] ?? f.text).join("\n"),
    );
    e.preventDefault();
  }
  function paste(e: ClipboardEvent) {
    if (
      editing() ||
      isInput() ||
      !token ||
      e.clipboardData?.getData(mime) !== token
    )
      return;
    e.preventDefault();
    try {
      duplicate(clipboard);
    } catch (err) {
      error.value = String(err);
    }
  }
  function protect(e: BeforeUnloadEvent) {
    if (history.dirty.value || editingText()) {
      e.preventDefault();
      e.returnValue = true;
    }
  }
  onMounted(() => {
    window.addEventListener("keydown", shortcut);
    window.addEventListener("copy", copy);
    window.addEventListener("paste", paste);
    window.addEventListener("beforeunload", protect);
  });
  onUnmounted(() => {
    window.removeEventListener("keydown", shortcut);
    window.removeEventListener("copy", copy);
    window.removeEventListener("paste", paste);
    window.removeEventListener("beforeunload", protect);
  });
  return {
    view,
    area,
    elements,
    selection,
    selected,
    current,
    row,
    reference,
    history,
    select,
    pick,
    remove,
    reorder,
    change,
    text,
    box,
    currentItem,
    rect,
    align,
    distribute,
    rotateField,
    unit,
    scale,
    position,
    addFields,
    duplicate,
  };
}
