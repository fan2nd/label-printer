import { ref, onMounted, onUnmounted } from "vue";
export type Obj = Record<string, any>;
export function uuid() {
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  bytes[6] = (bytes[6] & 15) | 64;
  bytes[8] = (bytes[8] & 63) | 128;
  return Array.from(
    bytes,
    (n, i) =>
      ([4, 6, 8, 10].includes(i) ? "-" : "") + n.toString(16).padStart(2, "0"),
  ).join("");
}
export async function api<T = any>(
  method: string,
  data: Obj = {},
  signal?: AbortSignal,
): Promise<T> {
  const r = await fetch("/api/" + method, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(data),
    signal,
  }).catch(() => {
    throw Error("无法连接打印中心，请检查网络后重试");
  });
  const v = await r.json().catch(() => {
    throw Error(
      r.status === 413 ? "文件过大，请缩小后重试" : "未收到有效响应，请重试",
    );
  });
  if (!r.ok) throw Error(v.error || "操作失败，请重试");
  return v;
}
export const state = ref<Obj>({ machines: [], jobs: [], endpoints: [] }),
  online = ref(false),
  catalog = ref<Obj>(),
  error = ref(""),
  notice = ref("");
export const link = (m: Obj) =>
  !m.online ? "离线" : m.usb && m.ble ? "USB + BLE" : m.usb ? "USB" : "BLE";
export const phase: Obj = {
  ready: "已排队",
  queued: "等待设备或装纸",
  held: "等待处理",
  uncertain: "待核对",
  sending: "发送中",
  finished: "已结束",
};
export async function load() {
  catalog.value = await api("catalog");
}
export function useLive() {
  let socket: WebSocket,
    timer = 0,
    heartbeat = 0,
    closed = false;
  function connect() {
    socket = new WebSocket(location.origin.replace(/^http/, "ws") + "/events");
    socket.onmessage = (e) => {
      clearTimeout(heartbeat);
      heartbeat = window.setTimeout(() => socket.close(), 13000);
      const v = JSON.parse(e.data);
      if (v.machines) {
        state.value = v;
        online.value = true;
      }
    };
    socket.onclose = () => {
      online.value = false;
      if (!closed) timer = window.setTimeout(connect, 1800);
    };
  }
  onMounted(connect);
  onUnmounted(() => {
    closed = true;
    clearTimeout(timer);
    clearTimeout(heartbeat);
    socket?.close();
  });
}
export function download(url: string, name: string) {
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  a.click();
}
export function readFile(f: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const r = new FileReader();
    r.onload = () => resolve(String(r.result).split(",")[1]);
    r.onerror = () => reject(Error("读取文件失败"));
    r.readAsDataURL(f);
  });
}
export const clone = <T>(v: T): T => JSON.parse(JSON.stringify(v));
export const active = ref(""),
  busy = ref(false);
export const receipt = (j: Obj) =>
  [
    phase[j.phase],
    j.done + "/" + j.total + " 张",
    j.attempts.at(-1)?.link,
    j.attempts.at(-1)?.status || j.reason,
  ]
    .filter(Boolean)
    .join(" · ");
export async function submit(payload: Obj) {
  if (busy.value) return;
  busy.value = true;
  try {
    const task = { ...clone(payload), job_id: uuid() };
    active.value = task.job_id;
    const result = await api("print", task).catch(async (e) => {
      if (!String(e).includes("无法连接") && !String(e).includes("未收到"))
        throw e;
      // Reconcile with the owner's queue. Never issue a second physical job.
      try {
        return await api("job", { id: task.job_id });
      } catch {
        throw Error(
          "结果未明，请在任务列表核对 " + task.job_id + "，不要重复提交",
        );
      }
    });
    active.value = result.id;
    notice.value = "已排队";
  } finally {
    busy.value = false;
  }
}
