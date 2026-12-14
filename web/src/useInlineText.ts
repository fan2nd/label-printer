import {
  computed,
  nextTick,
  onBeforeUnmount,
  onMounted,
  ref,
  watch,
  type Ref,
} from "vue";
import { binding } from "./tools";
import { catalog, type Obj } from "./api";
import type { View } from "./geometry";
import type { Point } from "./useViewport";
import { textGeometry, type EditLine } from "./textGeometry";
import type { PreviewDraft } from "./usePreview";

type Session = {
  i: number;
  id: string;
  key?: string;
  initial: string;
  value: string;
};

// Browser input owns composition, clipboard and the UTF-16 selection. Only the
// printer raster and its own line metrics are visible on the label.
export function useInlineText(
  p: { template: Obj; values: Obj; art?: Obj },
  view: Ref<View>,
  surface: Ref<SVGSVGElement | undefined>,
  preview: (edit?: PreviewDraft) => void,
  commit: (i: number, value: string) => void,
) {
  const inline = ref<Session>();
  const input = ref<HTMLTextAreaElement>();
  const anchor = ref(0),
    focus = ref(0);
  const composing = ref("");
  const expression = computed(() => {
    const edit = inline.value;
    return !!edit && !edit.key && /[{}]/.test(edit.initial + edit.value);
  });
  watch(
    inline,
    (edit) => {
      preview(edit ? { id: edit.id, value: edit.value } : undefined);
    },
    { deep: true, flush: "sync" },
  );

  const geometry = computed(() => {
    const edit = inline.value;
    if (!edit || expression.value) return;
    const field = p.template.elements[edit.i];
    if (field?.id !== edit.id) return;
    const rotation = field.rotation || 0;
    const item = p.art?.items.find((item: Obj) => item.field.id === edit.id);
    const lines: EditLine[] = item?.edit_lines ?? [];
    if (lines.length && (edit.key || !/[{}]/.test(p.art?.editSource)))
      return textGeometry(lines, rotation, view.value, p.art!.editSource);
    if (edit.value.trim()) return;
    const size = field.font_size ?? catalog.value!.defaultFontSize;
    const { x, y, w, h } = field;
    const left = x + w / 2,
      top = y + (h - size) / 2;
    const rect: EditLine["rect"] =
      rotation % 180
        ? [x + (h - size) / 2, y + w / 2, size, 0]
        : [left, top, 0, size];
    return textGeometry(
      [{ start: 0, end: 0, size, rect, carets: [0] }],
      rotation,
      view.value,
      "",
    );
  });
  const caret = computed(() => geometry.value?.caret(focus.value));
  const ranges = computed(
    () =>
      geometry.value?.selection(
        Math.min(anchor.value, focus.value),
        Math.max(anchor.value, focus.value),
      ) ?? [],
  );

  function syncSelection() {
    const el = input.value;
    if (!el) return;
    const backward = el.selectionDirection === "backward";
    anchor.value = backward ? el.selectionEnd : el.selectionStart;
    focus.value = backward ? el.selectionStart : el.selectionEnd;
  }
  function select(a: number, b: number) {
    input.value?.setSelectionRange(
      Math.min(a, b),
      Math.max(a, b),
      a > b ? "backward" : "forward",
    );
    syncSelection();
  }
  onMounted(() => document.addEventListener("selectionchange", syncSelection));
  onBeforeUnmount(() =>
    document.removeEventListener("selectionchange", syncSelection),
  );

  async function editText(i: number) {
    const f = p.template.elements[i];
    if (f?.kind !== "Text" || inline.value) return;
    const key = binding(f);
    const value = key ? String(p.values[key] ?? "") : f.text;
    inline.value = { i, id: f.id, key, value, initial: value };
    await nextTick();
    input.value?.focus({ preventScroll: true });
    input.value?.select();
    syncSelection();
  }

  let drag: { pointer: number; start: number } | undefined;
  function endSelection() {
    if (drag && surface.value?.hasPointerCapture(drag.pointer))
      surface.value.releasePointerCapture(drag.pointer);
    drag = undefined;
  }
  function startSelection(e: PointerEvent, point: Point) {
    if (!inline.value || expression.value || e.button !== 0) return false;
    e.preventDefault();
    const at = geometry.value?.hit(point);
    if (at !== undefined) {
      const start = e.shiftKey ? anchor.value : at;
      select(start, at);
      drag = { pointer: e.pointerId, start };
      surface.value!.setPointerCapture(e.pointerId);
    }
    return true;
  }
  function moveSelection(e: PointerEvent, point: Point) {
    if (!drag || drag.pointer !== e.pointerId) return;
    const at = geometry.value?.hit(point);
    if (at !== undefined) select(drag.start, at);
  }

  function discardText() {
    endSelection();
    inline.value = undefined;
    composing.value = "";
  }
  function finishText() {
    const edit = inline.value;
    if (
      edit &&
      p.template.elements[edit.i]?.id === edit.id &&
      edit.initial !== edit.value
    )
      commit(edit.i, edit.value);
    discardText();
  }
  function type(e: KeyboardEvent) {
    if (e.isComposing || e.keyCode === 229) return;
    if (e.key === "Escape" || (e.key === "Enter" && !e.shiftKey)) {
      e.preventDefault();
      if (e.key === "Escape") discardText();
      else finishText();
      surface.value?.focus({ preventScroll: true });
    } else if (
      geometry.value &&
      !e.ctrlKey &&
      !e.metaKey &&
      !e.altKey &&
      (e.key === "ArrowDown" || e.key === "ArrowUp")
    ) {
      e.preventDefault();
      syncSelection();
      const next = geometry.value.vertical(
        focus.value,
        e.key === "ArrowUp" ? -1 : 1,
      );
      select(e.shiftKey ? anchor.value : next, next);
    }
  }
  return {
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
  };
}
