import { computed, shallowRef, watch, type Ref } from "vue";
import type { Obj } from "./api";

// Keep immutable snapshots of the document; page, device and printer state are not edits.
export function useHistory(
  t: Ref<Obj | undefined>,
  rows: Ref<Obj[]>,
  count: Ref<number>,
  seq: Ref<Obj>,
  select: (ids: string[]) => void,
  ids: () => string[],
) {
  // Keep imports shared across layout edits and the template shared across data edits.
  const template = computed(() => JSON.stringify(t.value));
  const data = computed(() =>
    JSON.stringify({ rows: rows.value, count: count.value, seq: seq.value }),
  );
  const snapshot = computed(() => ({
    template: template.value,
    data: data.value,
  }));
  type Entry = { state: typeof snapshot.value; ids: string[] };
  const past = shallowRef<Entry[]>([]),
    future = shallowRef<Entry[]>([]);
  const initialData = shallowRef(data.value);
  const savedTemplate = shallowRef("");
  const dataDirty = computed(() => data.value !== initialData.value);
  const layoutDirty = computed(
    () => !!t.value && template.value !== savedTemplate.value,
  );
  const dirty = computed(() => layoutDirty.value || dataDirty.value);
  let last = snapshot.value,
    lastIds: string[] = [],
    lastInput: Element | null = null;
  function reset(carry = false) {
    past.value = [];
    future.value = [];
    lastInput = null;
    lastIds = ids();
    last = snapshot.value;
    if (!carry) initialData.value = data.value;
    savedTemplate.value = carry ? "" : template.value;
  }
  function markSaved(saved: Obj) {
    savedTemplate.value = JSON.stringify(saved);
    // A new identifier/name assigned by Save As isn't an edit by itself.
    last = snapshot.value;
    lastInput = null;
  }
  function selectionChanged() {
    if (snapshot.value === last) lastIds = ids();
  }
  watch(snapshot, (state) => {
    if (last === state) return;
    const input = document.activeElement?.matches("input,textarea")
      ? document.activeElement
      : null;
    if (!input || input !== lastInput)
      past.value = [...past.value, { state: last, ids: lastIds }];
    last = state;
    lastIds = ids();
    lastInput = input;
    future.value = [];
  });
  function restore(redo = false) {
    const [src, dest] = redo ? [future, past] : [past, future];
    const entry = src.value.at(-1);
    if (!entry) return;
    dest.value = [...dest.value, { state: snapshot.value, ids: ids() }];
    src.value = src.value.slice(0, -1);
    const doc = JSON.parse(entry.state.data);
    const layout = JSON.parse(entry.state.template);
    // Saving a copy may have assigned a new UUID. Undo stays in that document.
    layout.id = t.value!.id;
    layout.name = t.value!.name;
    t.value = layout;
    rows.value = doc.rows;
    count.value = doc.count;
    seq.value = doc.seq;
    last = snapshot.value;
    lastIds = entry.ids;
    lastInput = null;
    select(entry.ids);
  }
  function endInput() {
    lastInput = null;
  }
  return {
    reset,
    markSaved,
    selectionChanged,
    restore,
    endInput,
    dirty,
    layoutDirty,
    dataDirty,
    template,
    canUndo: computed(() => past.value.length > 0),
    canRedo: computed(() => future.value.length > 0),
  };
}
