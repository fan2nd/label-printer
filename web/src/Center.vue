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

const props = defineProps<{ initialJob?: string }>();
const section = ref(props.initialJob ? "任务" : "设备"),
  selected = ref(props.initialJob ?? ""),
  filter = ref("all"),
  index = ref(0),
  pos = ref(0),
  msg = ref(""),
  preview = ref(""),
  other = ref(""),
  rangeJob = ref("");
const narrow = window.matchMedia("(max-width: 960px)");
const compact = ref(narrow.matches),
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
const pageSize = 5;
const pages = computed(() => Math.max(1, Math.ceil(list.value.length / pageSize)));
const visibleRows = computed(() =>
  list.value.slice(pos.value * pageSize, (pos.value + 1) * pageSize),
);
const stock = computed(() =>
  sheets.value.find((s) => s.media.id === machine.value?.media),
);
const loaded = computed(() => stock.value?.media);
function stockName(id: string) {
  const s = paper(id);
  return s ? s.width_mm + " × " + s.length_mm + " mm" : "未设置规格";
}
const showDetail = ref(!!props.initialJob);
if (props.initialJob) {
  const row = list.value.findIndex((j) => j.id === props.initialJob);
  pos.value = Math.max(0, Math.floor(row / pageSize));
}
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
}
function pick(v: Obj, open = true) {
  showDetail.value = open;
  selected.value = v.id;
  index.value = 0;
  msg.value = "";
  other.value = "";
}
const savingId = ref("");
async function action(method: string, args: Obj = {}, id = selected.value) {
  if (saving.value) return;
  savingId.value = id;
  saving.value = method;
  msg.value = "";
  try {
    await api(method, { id, ...args });
    state.value = await api("state");
    if (selected.value === id)
      msg.value =
        method === "stock"
          ? "规格已保存"
          : method === "rename"
            ? "名称已保存"
            : "";
  } finally {
    saving.value = "";
    savingId.value = "";
  }
}
let revision = 0;
async function loadPage() {
  const n = ++revision;
  preview.value = "";
  if (!job.value?.total) return;
  try {
    const url = await api("page", { id: selected.value, index: index.value });
    if (n === revision) preview.value = url;
  } catch {
    if (n === revision) msg.value = "暂无打印点阵";
  }
}
watch([selected, index, section], loadPage, { immediate: true });
const rangeDialog = ref<HTMLDialogElement>(),
  rangePreview = ref<{ image: string; payload: Obj }>(),
  running = ref(false);
async function showRange() {
  if (running.value || busy.value) return;
  const m = machine.value,
    media = loaded.value;
  if (!m || !media) throw Error("请先选择标签规格");
  const request = {
    model: m.model,
    device: m.id,
    template: { id: uuid(), media, name: "边界标定", elements: [] },
    sample: "range",
    index: 0,
  };
  running.value = true;
  try {
    const { image, preview_id } = await api("preview", request);
    if (machine.value?.id !== m.id || machine.value?.media !== media.id) return;
    rangeJob.value = "";
    rangePreview.value = { image, payload: { ...request, preview_id } };
    rangeDialog.value?.showModal();
  } finally {
    running.value = false;
  }
}
watch(
  () => [machine.value?.id, machine.value?.media] as const,
  ([id, media]) => {
    const payload = rangePreview.value?.payload;
    if (payload && (payload.device !== id || payload.template.media.id !== media)) {
      rangeDialog.value?.close();
      rangePreview.value = undefined;
    }
  },
);
async function printRange() {
  if (!rangePreview.value || running.value || busy.value) return;
  rangeJob.value = "";
  await submit(rangePreview.value.payload);
  rangeJob.value = active.value;
}
const latest = computed(() => jobs.value.find((j) => j.id === rangeJob.value));
async function changeDevice(e: Event, field: "alias" | "media") {
  const input = e.target as HTMLInputElement | HTMLSelectElement;
  const id = selected.value;
  try {
    await action(field === "alias" ? "rename" : "stock", { [field]: input.value.trim() });
  } finally {
    const current = machine.value;
    if (current && current.id === id) input.value = current[field] ?? "";
  }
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
        <div
          class="record-row"
          v-for="v in visibleRows"
          :key="v.id"
        >
          <button class="record" :aria-pressed="selected === v.id" @click="pick(v)">
            <template v-if="section === '设备'">
              <div class="row device-line">
                <strong>{{ v.alias }}</strong>
                <span :class="{ connected: v.online, warn: v.reason }">
                  {{ v.ambiguous ? "待核对身份" : v.status }}
                </span>
              </div>
              <span>
                {{ v.unknown ? "发现设备" : stockName(v.media) }}
                <template v-if="v.online"> · {{ link(v) }}</template>
              </span>
            </template>
            <template v-else>
              <strong>{{ v.request.title || v.id }}</strong>
              <span>{{ receipt(v) }}</span>
            </template>
          </button>
          <button
            v-if="section === '设备'"
            class="connection"
            :title="v.button + ' · ' + v.alias"
            :class="{ primary: !v.online && v.button !== '取消' }"
            :disabled="!!saving"
            @click="action(v.online || v.button === '取消' ? 'disconnect' : 'connect', {}, v.id)"
          >
            {{ savingId === v.id && ['connect','disconnect'].includes(saving) ? '处理中…' : v.button }}
          </button>
        </div>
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
          <h2 v-if="machine.unknown">{{ machine.alias }}</h2>
          <label class="device-name" v-else>
            名称
            <input
              :key="machine.id"
              :value="machine.alias"
              :disabled="!!saving"
              @keydown.enter="($event.target as HTMLInputElement).blur()"
              @change="changeDevice($event, 'alias')"
            />
          </label>
          <p class="warn" v-if="machine.reason" role="status">
            {{ machine.reason }}
          </p>
          <template v-if="!machine.unknown">
            <section class="device-group">
              <h2>耗材</h2>
              <select
                aria-label="耗材"
                :value="machine.media ?? ''"
                @change="changeDevice($event, 'media')"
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
            <section class="device-group" v-if="loaded">
              <h2>打印测试</h2>
              <button
                class="range-button"
                @click="showRange"
                :disabled="running || !!saving"
              >
                <svg viewBox="0 0 24 24" aria-hidden="true">
                  <path
                    d="M4 9V4h5m6 0h5v5m0 6v5h-5m-6 0H4v-5m8-7v8m-4-4h8"
                  /></svg
                >边界标定
              </button>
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
            <button :disabled="index === 0" @click="index--">上一张</button
            >{{ index + 1 }} / {{ job.total
            }}<button :disabled="index + 1 >= job.total" @click="index++">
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
          running ? "正在生成标定图…" : saving ? "正在处理…" : msg
        }}</span>
      </aside>
    </div>
    <dialog ref="rangeDialog" class="range-dialog" aria-labelledby="range-title">
      <template v-if="rangePreview">
        <h2 id="range-title">{{ rangePreview.payload.template.name }}</h2>
        <div class="range-stock">
          {{ machine?.alias }} · {{ stockName(rangePreview.payload.template.media.id) }} ·
          {{ rangePreview.payload.template.media.dpi }} dpi
        </div>
        <div class="job-image">
          <img :src="rangePreview.image" alt="边界标定" />
        </div>
        <small>↑ 先出纸边 · 每阶 1 点，长刻度约 1 mm</small>
        <span role="status" v-if="rangeJob">{{
          latest ? receipt(latest) : "已排队"
        }}</span>
        <footer>
          <button @click="rangeDialog?.close()">关闭</button>
          <button
            class="primary"
            :disabled="running || busy"
            @click="printRange"
          >
            {{ running ? "生成中…" : busy ? "提交中…" : "打印这张" }}
          </button>
        </footer>
      </template>
    </dialog>
  </section>
</template>
