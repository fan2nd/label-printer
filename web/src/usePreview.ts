import { onUnmounted, ref, shallowRef, watch, type Ref } from "vue";
import { api, type Obj } from "./api";
import { binding } from "./tools";

export type PreviewDraft =
  | { id: string; value: string }
  | { id: string; field: Obj };

// Only the preview sees the pending text or resize. The original row or template
// is written once on commit, so Cancel never needs to undo a document change.
function project(layout: Obj, draft?: PreviewDraft) {
  if (!draft) return layout;
  const elements: Obj[] = layout.template.elements.slice();
  const i = elements.findIndex((f) => f.id === draft.id);
  if (i < 0) return layout;
  if ("field" in draft) elements[i] = draft.field;
  else {
    const key = binding(elements[i]);
    if (key) {
      const rows = layout.rows.slice();
      rows[layout.index] = { ...rows[layout.index], [key]: draft.value };
      return { ...layout, rows, edit_id: draft.id };
    }
    elements[i] = { ...elements[i], text: draft.value };
  }
  return {
    ...layout,
    template: { ...layout.template, elements },
    edit_id: "value" in draft ? draft.id : undefined,
  };
}

export function usePreview(
  layout: Ref<Obj>,
  viewRevision: Ref<number>,
  art: Ref<Obj | undefined>,
) {
  const draft = shallowRef<PreviewDraft>();
  const pending = ref(false);
  const error = ref("");
  let version = 0;
  let committed: Obj | undefined;
  let timer: number | undefined;
  let request: AbortController | undefined;

  function stop() {
    ++version;
    clearTimeout(timer);
    request?.abort();
  }
  function refresh() {
    stop();
    error.value = "";
    if (!draft.value && committed) {
      art.value = committed;
      pending.value = false;
      return;
    }
    if (!layout.value.template) return;
    pending.value = true;
    const revision = version;
    const edit = draft.value;
    timer = window.setTimeout(
      async () => {
        request = new AbortController();
        try {
          const result = await api(
            "preview",
            project(layout.value, edit),
            request.signal,
          );
          if (revision !== version) return;
          if (!edit) committed = result;
          else if ("value" in edit) {
            // Invalid expressions are reported per element on a successful HTTP
            // response. Keep the last rendered sheet until the source is valid.
            const item = result.items.find((v: Obj) => v.field.id === edit.id);
            if (item?.error) throw Error(item.error);
            result.editSource = edit.value;
          }
          art.value = result;
        } catch (e) {
          if (revision === version) error.value = (e as Error).message;
        } finally {
          if (revision === version) pending.value = false;
        }
      },
      edit && "value" in edit ? 32 : 65,
    );
  }
  watch(
    [layout, viewRevision],
    () => {
      committed = undefined;
      refresh();
    },
    { deep: true, flush: "sync" },
  );
  watch(draft, refresh, { flush: "sync" });
  onUnmounted(stop);

  function ensurePreview() {
    if (error.value) throw Error(error.value);
    if (pending.value || draft.value || !art.value)
      throw Error("正在更新预览，请稍候");
  }
  async function ready() {
    const expected = version;
    if (pending.value)
      await new Promise<void>((resolve) => {
        const unsubscribe = watch(pending, (waiting) => {
          if (!waiting) {
            unsubscribe();
            resolve();
          }
        });
      });
    if (expected !== version) throw Error("内容已变化，请重新核对预览");
    ensurePreview();
  }
  return { draft, pending, error, refresh, ensurePreview, ready };
}
