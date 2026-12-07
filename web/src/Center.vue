<script setup lang="ts">
import { ref, computed, watch, onUnmounted } from "vue";
import {
  api,
  link,
  state,
  phase,
  receipt,
  catalog as cat,
  submit,
  busy,
  active,
  type Obj,
  uuid,
} from "./api";

const section = ref("设备"),
  selected = ref(""),
  filter = ref("all"),
  index = ref(0),
  pos = ref(0),
  edit = ref<Obj>({}),
  msg = ref(""),
  preview = ref(""),
  other = ref(""),
  sample = ref(""),
  testJob = ref("");
const narrow = window.matchMedia("(max-width: 960px)");
const compact = ref(narrow.matches),
  settings = ref(false),
  saving = ref(""),
  scanning = computed(() =>
    state.value.scans?.some((s: Obj) => s.state !== "done"),
  );
const scanError = computed(() =>
  state.value.scans
    ?.map((s: Obj) => s.reason)
    .filter(Boolean)
    .join(" · "),
);
function changed() {
  compact.value = narrow.matches;
}
narrow.addEventListener("change", changed);
onUnmounted(() => narrow.removeEventListener("change", changed));
function describe(m: Obj, ports: Obj[]) {
  const pending = ports.some((e) =>
      ["requested", "connecting"].includes(e.state),
    ),
    failure = ports.find((e) => e.state === "failed");
  const status = m.paused
    ? "已手动断开"
    : m.online
      ? "已连接"
      : pending
        ? "连接中"
        : failure
          ? "连接失败"
          : "离线";
  const button = m.online
    ? "断开"
    : m.paused
      ? "连接"
      : pending
        ? "取消"
        : failure
          ? "重试"
          : "连接";
  const reason = m.paused
    ? ports.find((e) => e.reason)?.reason
    : !m.online && !pending
      ? failure?.reason
      : "";
  return { ...m, ports, status, button, reason };
}
const machines = computed<Obj[]>(() => {
    const { machines, endpoints } = state.value;
    const known = machines.map((m: Obj) =>
      describe(
        m,
        endpoints.filter((e: Obj) => e.machine === m.id),
      ),
    );
    const discovered = endpoints
      .filter((e: Obj) => !e.machine)
      .map((e: Obj) =>
        describe(
          {
            id: e.key,
            alias: e.name,
            unknown: true,
            paused: e.state === "paused",
          },
          [e],
        ),
      );
    return [...known, ...discovered].sort(
      (a, b) => Number(!!b.online) - Number(!!a.online),
    );
  }),
  jobs = computed<Obj[]>(() => [...state.value.jobs].reverse());
const list = computed(() =>
  section.value === "设备"
    ? machines.value
    : jobs.value.filter(
        (j) =>
          filter.value === "all" ||
          (filter.value === "pending"
            ? ["queued", "held", "uncertain"].includes(j.phase)
            : j.phase === filter.value),
      ),
);
const chosen = computed(() => list.value.find((v) => v.id === selected.value)),
  machine = computed(() =>
    section.value === "设备" ? chosen.value : undefined,
  ),
  job = computed(() => (section.value === "任务" ? chosen.value : undefined));
const sheets = computed<Obj[]>(() =>
  cat.value!.media.filter((s: Obj) => s.model === machine.value?.model),
);
const paper = (id: string) =>
  cat.value?.media.find((s: Obj) => s.media.id === id)?.media;
const pages = computed(() => Math.max(1, Math.ceil(list.value.length / 5)));
const stock = computed(() =>
  sheets.value.find((s) => s.media.id === machine.value?.media),
);
const loaded = computed(() => stock.value?.media);
function stockName(id: string) {
  const s = paper(id);
  return s ? s.width_mm + " × " + s.length_mm + " mm" : "未设置规格";
}
function portName(m: Obj) {
  return m.online
    ? link(m)
    : [...new Set(m.ports.map((e: Obj) => (e.usb ? "USB" : "BLE")))].join(
        " + ",
      ) || "未连接";
}
const showDetail = ref(false);
watch(
  [machines, section, compact],
  () => {
    if (section.value !== "设备") return;
    const current = machines.value.findIndex((m) => m.id === selected.value);
    if (current < 0) {
      const formerly = state.value.endpoints.find(
        (e: Obj) => e.key === selected.value,
      )?.machine;
      const m =
        machines.value.find((v) => v.id === formerly) ?? machines.value[0];
      if (m) pick(m, !!formerly && showDetail.value);
      else {
        selected.value = "";
        showDetail.value = false;
      }
    }
  },
  { immediate: true },
);
watch(pages, (n) => (pos.value = Math.min(pos.value, n - 1)));
function reset() {
  showDetail.value = false;
  pos.value = 0;
  selected.value = "";
  msg.value = "";
  sample.value = "";
}
function pick(v: Obj, open = true) {
  showDetail.value = open;
  settings.value = false;
  selected.value = v.id;
  edit.value = { ...v };
  index.value = 0;
  msg.value = "";
  sample.value = "";
  other.value = "";
}
async function action(method: string, args: Obj = {}) {
  if (saving.value) return;
  const id = selected.value;
  saving.value = method;
  msg.value = "";
  try {
    await api(method, { id, ...args });
    state.value = await api("state");
    if (selected.value === id)
      msg.value =
        method === "stock"
          ? "规格已保存"
          : method === "settings"
            ? "设置已保存"
            : "";
  } catch (e) {
    if (method === "settings" && machine.value?.id === id)
      edit.value = { ...machine.value };
    throw e;
  } finally {
    saving.value = "";
  }
}
let revision = 0;
watch([selected, index, section], async () => {
  const n = ++revision;
  preview.value = "";
  if (!job.value?.total) return;
  try {
    const url = await api("page", { id: selected.value, index: index.value });
    if (n === revision) preview.value = url;
  } catch {
    if (n === revision) msg.value = "暂无打印点阵";
  }
});
const previewDialog = ref<HTMLDialogElement>(),
  test = ref<Obj>(),
  payload = ref<Obj>(),
  running = ref(false);
async function showTest(kind: string, page = 0) {
  if (running.value || busy.value) return;
  const m = machine.value!,
    media = paper(m.media);
  if (!media) throw Error("请先选择标签规格");
  const p = {
    model: m.model,
    device: m.id,
    template: {
      id: uuid(),
      media,
      name: kind === "range" ? "边界标定" : "质量测试",
      elements: [],
    },
    sample: kind,
    index: page,
  };
  running.value = true;
  const opening = !previewDialog.value?.open;
  try {
    const data = await api("preview", p);
    if (
      machine.value?.id !== m.id ||
      machine.value?.media !== media.id ||
      (!opening && !previewDialog.value?.open)
    )
      return;
    sample.value = kind;
    testJob.value = "";
    test.value = data;
    payload.value = { ...p, preview_id: data.preview_id };
    if (opening) previewDialog.value?.showModal();
  } finally {
    running.value = false;
  }
}
watch(
  () => [machine.value?.id, machine.value?.media] as const,
  ([id, media]) => {
    if (
      payload.value &&
      (payload.value.device !== id || payload.value.template.media.id !== media)
    )
      previewDialog.value?.close();
  },
);
async function printTest() {
  if (!payload.value || running.value || busy.value) return;
  testJob.value = "";
  await submit(payload.value);
  testJob.value = active.value;
}
const latest = computed(() => jobs.value.find((j) => j.id === testJob.value));
async function changeStock(e: Event) {
  const select = e.target as HTMLSelectElement;
  const id = machine.value!.id;
  try {
    await action("stock", { media: select.value });
  } finally {
    if (machine.value?.id === id) select.value = machine.value?.media ?? "";
  }
}
function portStatus(usb: boolean) {
  const ports = machine.value?.ports.filter((e: Obj) => e.usb === usb);
  if (usb ? machine.value?.usb : machine.value?.ble) return "已连接";
  return ports?.some((e: Obj) => ["connecting", "requested"].includes(e.state))
    ? "连接中"
    : "未连接";
}
</script>
<template>
  <section class="center">
    <nav>
      <button
        v-for="name in ['设备', '任务']"
        :aria-pressed="name === section"
        @click="
          section = name;
          reset();
        "
      >
        {{ name }} · {{ name === "设备" ? machines.length : jobs.length }}
      </button>
      <select
        aria-label="任务筛选"
        v-if="section === '任务'"
        v-model="filter"
        @change="reset"
      >
        <option value="all">全部状态</option>
        <option value="pending">待处理</option>
        <option v-for="(name, key) in phase" :value="key">{{ name }}</option>
      </select>
    </nav>
    <div
      class="fleet"
      :class="{ detail: chosen && showDetail, devices: section === '设备' }"
    >
      <aside class="list">
        <div class="row">
          <h2>{{ section === "设备" ? "打印机" : "打印任务" }}</h2>
          <button
            v-if="section === '设备'"
            aria-label="刷新设备"
            title="刷新设备"
            :disabled="scanning || !!saving"
            @click="action('scan')"
          >
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <path d="M20 11a8 8 0 1 0-2 6M20 4v7h-7" /></svg
            >{{ scanning || saving === "scan" ? "扫描中…" : "刷新" }}
          </button>
          <small v-else>{{ list.length }} 项</small>
        </div>
        <small
          v-if="section === '设备' && scanError"
          class="warn"
          role="status"
          >{{ scanError }}</small
        >
        <p v-if="!list.length" class="muted">
          {{
            section === "设备"
              ? "正在查找打印机，请打开设备电源。"
              : "没有符合条件的任务"
          }}
        </p>
        <button
          v-for="v in list.slice(pos * 5, pos * 5 + 5)"
          :key="v.id"
          class="record"
          :aria-pressed="selected === v.id"
          @click="pick(v)"
        >
          <template v-if="section === '设备'">
            <div class="row device-line">
              <strong>{{ v.alias }}</strong
              ><span :class="{ connected: v.online, warn: v.reason }">{{
                v.ambiguous ? "待核对身份" : v.status
              }}</span>
            </div>
            <span
              >{{ v.unknown ? "发现设备" : stockName(v.media) }} ·
              {{ portName(v) }}</span
            ></template
          >
          <template v-else
            ><strong>{{ v.request.title || v.id }}</strong
            ><span>{{ receipt(v) }}</span></template
          >
        </button>
        <div class="row" v-if="pages > 1">
          <button @click="pos = Math.max(0, pos - 1)">上一页</button
          >{{ pos + 1 }} / {{ pages
          }}<button @click="pos = Math.min(pages - 1, pos + 1)">下一页</button>
        </div>
      </aside>
      <aside class="details">
        <button
          class="back"
          v-if="compact && chosen"
          @click="showDetail = false"
        >
          ‹ 返回列表
        </button>
        <h2 v-if="job">{{ job.request.title || "任务详情" }}</h2>
        <template v-if="machine">
          <div class="row device-head">
            <div>
              <h2>{{ machine.alias }}</h2>
              <span :class="{ connected: machine.online, warn: machine.reason }"
                >{{ machine.status }} · {{ portName(machine) }}</span
              >
            </div>
            <button
              :class="{ primary: !machine.online && machine.button !== '取消' }"
              :disabled="!!saving"
              @click="
                action(
                  machine.online || machine.button === '取消'
                    ? 'disconnect'
                    : 'connect',
                )
              "
            >
              {{
                saving === "connect" || saving === "disconnect"
                  ? "处理中…"
                  : machine.button
              }}
            </button>
          </div>
          <p class="warn" v-if="machine.reason" role="status">
            {{ machine.reason }}
          </p>
          <template v-if="!machine.unknown">
            <section class="device-group" v-if="!settings || !compact">
              <h2>标签规格</h2>
              <select
                aria-label="标签规格"
                :value="machine.media ?? ''"
                @change="changeStock"
                :disabled="!!saving"
              >
                <option disabled value="">选择标签规格</option>
                <option v-for="s in sheets" :value="s.media.id">
                  {{ stockName(s.media.id) }}
                </option>
              </select>
              <small v-if="loaded"
                >{{ loaded.printable_width_dots }} ×
                {{ loaded.printable_length_dots }} 点 ·
                {{ loaded.dpi }} dpi</small
              >
            </section>
            <section
              class="device-group"
              v-if="(!settings || !compact) && loaded"
            >
              <h2>打印测试</h2>
              <div class="test-buttons">
                <button
                  @click="showTest('range')"
                  :disabled="running || !!saving"
                >
                  <svg viewBox="0 0 24 24" aria-hidden="true">
                    <path
                      d="M4 9V4h5m6 0h5v5m0 6v5h-5m-6 0H4v-5m8-7v8m-4-4h8"
                    /></svg
                  >边界标定
                </button>
                <button
                  v-if="machine.model === 'P2'"
                  @click="showTest('quality')"
                  :disabled="running || !!saving"
                >
                  <svg viewBox="0 0 24 24" aria-hidden="true">
                    <path d="M4 20v-5h3v5zm6 0V9h3v11zm6 0V4h3v16z" /></svg
                  >质量测试
                </button>
              </div>
            </section>
            <section class="device-group">
              <button
                class="settings-toggle"
                :aria-expanded="settings"
                @click="settings = !settings"
              >
                {{ settings ? "▾" : "▸" }} 设备设置
              </button>
              <template v-if="settings">
                <label
                  >设备别名<input
                    v-model="edit.alias"
                    @keydown.enter="($event.target as HTMLInputElement).blur()"
                    @change="
                      action('settings', {
                        alias: edit.alias,
                        preference: edit.preference,
                      })
                    "
                /></label>
                <label
                  >连接偏好<select
                    v-model="edit.preference"
                    :disabled="!!saving"
                    @change="
                      action('settings', {
                        alias: edit.alias,
                        preference: edit.preference,
                      })
                    "
                  >
                    <option value="auto">自动</option>
                    <option value="usb">USB</option>
                    <option value="ble">BLE</option>
                  </select></label
                >
                <div class="row muted">
                  <span>USB · {{ portStatus(true) }}</span
                  ><span>蓝牙 · {{ portStatus(false) }}</span>
                </div>
              </template>
            </section>
          </template>
          <template v-if="machine.ambiguous"
            ><select v-model="other" aria-label="核对接口">
              <option value="">选择另一接口</option>
              <option
                v-for="m in machines.filter(
                  (m) => m.id !== selected && m.model === machine?.model,
                )"
                :value="m.id"
              >
                {{ m.alias }} · {{ link(m) }}
              </option>
            </select>
            <div class="row">
              <button @click="action('identity', { other, same: true })">
                合并同一台</button
              ><button @click="action('identity', { other, same: false })">
                不同设备
              </button>
            </div></template
          >
        </template>
        <template v-if="job">
          <span>{{ job.id }}</span>
          <div>{{ receipt(job) }} · {{ paper(job.request.media)?.name }}</div>
          <small>{{ job.reason }}</small>
          <div class="job-image" v-if="preview">
            <img
              :class="{ turn: job.request.model === 'P2' }"
              :src="preview"
              alt="打印点阵"
            />
          </div>
          <div class="row" v-if="job.total">
            <button @click="index = Math.max(0, index - 1)">上一张</button
            >{{ index + 1 }} / {{ job.total
            }}<button @click="index = Math.min(job.total - 1, index + 1)">
              下一张
            </button>
          </div>
          <select
            v-if="job.attempts.some((a: Obj) => a.page === index + 1)"
            aria-label="本张回执"
          >
            <option
              v-for="a in job.attempts
                .filter((a: Obj) => a.page === index + 1)
                .reverse()"
            >
              {{ a.link }} · {{ a.status }} ·
              {{ a.token.toString(16).toUpperCase() }}
              {{
                a.received != null
                  ? "收到 " + a.received.toString(16).toUpperCase()
                  : ""
              }}
            </option>
          </select>
          <div v-if="job.phase === 'uncertain'" class="row">
            <button
              v-for="a in ['printed', 'reprint']"
              @click="action('resume', { action: a, page: job.done + 1 })"
            >
              第 {{ job.done + 1 }} 张{{
                a === "printed" ? "已出，继续" : "补打后继续"
              }}
            </button>
          </div>
          <button
            v-if="job.phase === 'held'"
            @click="action('resume', { action: 'retry', page: job.done + 1 })"
          >
            按原稿继续
          </button>
          <button
            v-if="
              ['ready', 'sending'].includes(job.phase) &&
              job.source === '手动打印'
            "
            @click="action('stop')"
          >
            停止后续打印
          </button>
        </template>
        <span class="muted" v-if="!chosen">选择{{ section }}查看详情</span
        ><span v-if="msg || saving || running" role="status">{{
          running ? "正在生成样张…" : saving ? "正在处理…" : msg
        }}</span>
      </aside>
    </div>
    <dialog ref="previewDialog" class="quality" aria-labelledby="test-title">
      <template v-if="test && payload">
        <h2 id="test-title">{{ payload.template.name }}</h2>
        <div class="sample-stock">
          {{ machine?.alias }} · {{ stockName(payload.template.media.id) }} ·
          {{ payload.template.media.dpi }} dpi
        </div>
        <div class="job-image">
          <img :src="test.image" :alt="payload.template.name" />
        </div>
        <small v-if="sample === 'range'"
          >↑ 先出纸边 · 每阶 1 点，长刻度约 1 mm</small
        >
        <small v-else-if="test.omitted?.length"
          >纸长不足，已略过 {{ test.omitted.join("、") }} mm 黑块</small
        >
        <div class="row" v-if="test.count > 1">
          <button
            :disabled="running || busy || payload.index === 0"
            @click="showTest(sample, payload.index - 1)"
          >
            上一张
          </button>
          {{ payload.index + 1 }} / {{ test.count }}
          <button
            :disabled="running || busy || payload.index + 1 === test.count"
            @click="showTest(sample, payload.index + 1)"
          >
            下一张
          </button>
        </div>
        <span role="status" v-if="testJob">{{
          latest ? receipt(latest) : "已排队"
        }}</span>
        <footer>
          <button @click="previewDialog?.close()">关闭</button>
          <button
            class="primary"
            :disabled="running || busy"
            @click="printTest"
          >
            {{ running ? "生成中…" : busy ? "提交中…" : "打印这张" }}
          </button>
        </footer>
      </template>
    </dialog>
  </section>
</template>
