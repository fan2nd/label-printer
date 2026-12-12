import { computed, onMounted, onUnmounted, ref, type Ref } from "vue";
import { sheet, type View } from "./geometry";

export type Point = { x: number; y: number };

export function useViewport(view: Ref<View>, dpi: Ref<number>) {
  const surface = ref<SVGSVGElement>();
  const viewport = ref({ w: 1, h: 1 });
  const page = computed(() => sheet(view.value));
  let observer: ResizeObserver;
  onMounted(() => {
    observer = new ResizeObserver(([entry]) => {
      viewport.value = {
        w: entry.contentRect.width,
        h: entry.contentRect.height,
      };
    });
    observer.observe(surface.value!);
  });
  onUnmounted(() => observer.disconnect());
  const turn = computed(() => {
    const { w, h, turns } = view.value;
    return [
      "",
      "translate(" + h + " 0) rotate(90)",
      "translate(" + w + " " + h + ") rotate(180)",
      "translate(0 " + w + ") rotate(270)",
    ][turns];
  });

  // Keep paper geometry in printer dots. Rulers, handles and controls use screen pixels.
  const ruler = 22;
  const zoom = ref(1),
    pan = ref({ x: 0, y: 0 });
  const fit = computed(() =>
    Math.max(
      0.01,
      Math.min(
        (viewport.value.w - ruler - 48) / page.value.w,
        (viewport.value.h - ruler - 48) / page.value.h,
      ),
    ),
  );
  const scale = computed(() => fit.value * zoom.value);
  const origin = computed(() => ({
    x:
      (viewport.value.w + ruler - page.value.w * scale.value) / 2 + pan.value.x,
    y:
      (viewport.value.h + ruler - page.value.h * scale.value) / 2 + pan.value.y,
  }));
  const world = computed(
    () =>
      "translate(" +
      origin.value.x +
      " " +
      origin.value.y +
      ") scale(" +
      scale.value +
      ")",
  );
  function screen(pt: Point) {
    return {
      x: origin.value.x + pt.x * scale.value,
      y: origin.value.y + pt.y * scale.value,
    };
  }
  function pointer(e: MouseEvent): Point {
    const r = surface.value!.getBoundingClientRect();
    return { x: e.clientX - r.left, y: e.clientY - r.top };
  }
  function dots(e: MouseEvent) {
    const q = pointer(e);
    return {
      x: Math.round((q.x - origin.value.x) / scale.value),
      y: Math.round((q.y - origin.value.y) / scale.value),
    };
  }
  function fitPage() {
    zoom.value = 1;
    pan.value = { x: 0, y: 0 };
  }
  function magnify(
    factor: number,
    q: Point = {
      x: (viewport.value.w + ruler) / 2,
      y: (viewport.value.h + ruler) / 2,
    },
  ) {
    const z = Math.max(0.1, Math.min(64, zoom.value * factor));
    const mult = 1 - z / zoom.value;
    pan.value = {
      x:
        pan.value.x +
        mult * (q.x - origin.value.x - (page.value.w * scale.value) / 2),
      y:
        pan.value.y +
        mult * (q.y - origin.value.y - (page.value.h * scale.value) / 2),
    };
    zoom.value = z;
  }
  function wheel(e: WheelEvent) {
    const delta =
      e.deltaY *
      (e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? viewport.value.h : 1);
    magnify(
      Math.exp(-Math.max(-200, Math.min(200, delta)) * 0.002),
      pointer(e),
    );
  }
  function ticks(start: number, end: number) {
    const px = (scale.value * dpi.value) / 25.4;
    const unit = 10 ** Math.floor(Math.log10(42 / px));
    const major = [1, 2, 5, 10].map((k) => unit * k).find((k) => k * px >= 42)!;
    const minor = major / 5;
    const list = [];
    for (
      let k = Math.ceil((ruler - start) / (minor * px));
      k * minor * px + start < end;
      k++
    ) {
      const pos = k * minor * px + start;
      list.push({
        pos,
        label:
          k % 5 === 0 && pos > ruler + 11 && pos < end - 11
            ? String(+(k * minor).toFixed(4))
            : "",
      });
    }
    return list;
  }
  const horizontal = computed(() => ticks(origin.value.x, viewport.value.w));
  const vertical = computed(() => ticks(origin.value.y, viewport.value.h));

  return {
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
  };
}
