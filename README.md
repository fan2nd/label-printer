# LabelPrinter

打印机所在的电脑运行一个 Rust 后台。Vue 3 + TypeScript 管理页编译进应用，其他电脑打开浏览器即可使用。德佟 P0 和 P2 的 USB、BLE、装纸、模板、预览和逐张回执由同一打印中心管理。

在菜单栏选择「打开管理页面」。其他设备使用菜单里的「复制访问地址」。若主机名无法解析，可改用主机 IP，保留端口。关闭网页后队列继续运行，选择菜单栏「退出 LabelPrinter」才会停止后台。

**网络访问无需登录或配对。** HTTP 使用明文，所有能连接监听端口的设备都能读取任务、修改装纸和模板、发起打印。请留意网络可达范围。

首次启动没有指定端口时，程序在 10000～65535 中随机选择可用端口，绑定成功后写入应用同级的 `data/config.json`。以后优先使用该端口。遇到占用时临时另选可用高端口，原配置保持不变。文件内容无效时启动报错。

macOS 菜单栏顶部显示在线设备数、待处理任务数和实际访问地址。「端口设置…」显示当前端口和下次启动端口。保存后重启应用生效。也可以手动设置 `{"port": 23456}`，有效范围为 1～65535。网页、WebSocket 和 MCP 共用端口。MCP 客户端使用菜单地址加 `mcp`，例如 `http://macmini.local:23456/mcp`。使用直连地址的客户端在端口变化后需要更新地址。

## 局域网发现

当 MdnsFind 和 LabelPrinter 在同一台电脑运行，且 MdnsFind 显示「HTTP 代理已绑定」时，同一局域网的设备可直接打开 [LabelPrinter 管理页](http://labelprinter.local/)，MCP 客户端可使用 [http://labelprinter.local/mcp](http://labelprinter.local/mcp)。网页、实时状态和 MCP 都通过 MdnsFind 的 80 端口访问。打印中心继续监听自己的端口，端口变化后由 MdnsFind 按公告更新转发目标。

LabelPrinter 只发布一个 Bonjour 服务。MdnsFind 和支持固定主机名的客户端可共用这条公告。

| 字段 | 值 |
| --- | --- |
| 服务类型 | `_labelprinter._tcp.local.` |
| 实例名 | `LabelPrinter` |
| SRV 主机名 | `labelprinter.local.` |
| SRV 端口 | 打印中心实际绑定的端口，包括配置端口被占用时临时选用的端口 |
| TXT | `scheme=http`、`path=/`、`mcp=/mcp` |

公告中没有 UUID。主机名和端口相同的两次启动无法通过公告区分。仍从主机名解析 UUID 的 Vault 版本需要更新发现逻辑，或手动填写菜单栏提供的直连地址。

首次运行请允许本地网络访问。无端口访问需要客户端能解析局域网 mDNS、MdnsFind 能监听 80，且打印中心的端口避开 80 和 443。若有重名，请以 MdnsFind 显示的实际域名为准。若组播受限或代理不可用，可以继续使用菜单里的直连地址或主机 IP 加实际端口。

在 macOS 上可用以下命令核对主机名、端口和 TXT，按 Ctrl+C 结束查询。

```sh
dns-sd -L LabelPrinter _labelprinter._tcp local.
```

## macOS 打包与部署

开发机准备 Rust、Node.js 22.12 以上和 pnpm 11，先在 web 目录执行 `pnpm install --frozen-lockfile`。首次安装打包工具，运行 `cargo install cargo-bundle --version 0.12.0 --locked`。在项目根目录生成应用包并做本机临时签名：

```sh
cargo bundle --release --format osx
app=target/release/bundle/osx/LabelPrinter.app
codesign --force --sign - "$app"
codesign --verify --strict "$app"
```

只部署 `LabelPrinter.app`。将它复制到目标 Mac 上有写权限的目录，例如 `~/Applications/LabelPrinter/`。更新时等任务结束，退出应用和无头服务后替换整个应用包。用户模板、装纸记录、队列和编辑器设置位于应用包旁的 `data/`。更新前请核对旧版待发送任务，先备份 data。新版保留旧历史，不再转发旧中心的待发任务。

在 Finder 双击后应用驻留菜单栏，首次使用蓝牙时允许访问。无需注册系统服务。可在终端为包内程序设置别名。

```sh
alias LabelPrinter="$HOME/Applications/LabelPrinter/LabelPrinter.app/Contents/MacOS/LabelPrinter"
LabelPrinter service devices
```

## 命令行

需要无菜单栏的前台进程时，运行 `LabelPrinter service run`。

以下示例使用 P2 与 40 × 30 mm 标签。

```sh
LabelPrinter media
LabelPrinter preview p2 /tmp/label.png --template label.json
LabelPrinter print p2 usb --template label.json
LabelPrinter print p2 ble --template label.json
```

网页导出的模板可用 `--template` 读取，序号默认取 0001，当前命令只处理单张内容。运行 `--help` 查看连接方式和用法。失败信息写入标准错误并返回非零退出码。

## 用户模板

首次使用时模板库为空。「新建」沿用当前纸张规格并打开空白画布。自行排版后点「保存」并命名。「打开」只列出当前规格的用户模板，也可以导入 JSON 模板。修改已保存的模板后再次保存会更新原件，用「另存为」可以保留独立副本。

网页、CLI 和 MCP 共用打印中心的 `data/templates.json`。目录的 `templates` 只包含用户模板。以前保存或导出的模板仍可使用。

在打印中心所在电脑上，`LabelPrinter templates` 列出用户模板，`--saved` 按名称载入。文件模板和本机模板都可重复使用 `--set 字段=值` 填写变量，用 `--seq` 设置本张序号。例如，先在 P2 的画布上添加文字 `{名称} {seq}` 并保存为「物料标签」，再运行以下命令。

```sh
LabelPrinter templates
LabelPrinter preview p2 /tmp/label.png --saved '物料标签' --set '名称=接线端子' --seq 0018
```

## 标签规格方向公约

耗材规格统一写作 **纸宽 × 走纸长（mm）**。纸宽沿打印头，垂直于走纸方向，对应 `width_mm`。走纸长沿纸带，对应 `length_mm`。模切标签取单张外形尺寸。

模板纸面坐标以左上角为原点，X 沿走纸轴向右增加，Y 沿纸宽轴向下增加。四边标定按实物出纸方向读图。箭头朝上，上边先出纸，下边最后出纸，左右按此方向读取。点阵尺寸按 X × Y 书写。例如 P2 的 40 × 30 mm 标签，纸宽 40 mm、走纸长 30 mm，在 203 dpi 下纸面为 240 × 320 点，默认横向显示为 320 × 240 点。

编辑区默认长边水平，P2 出纸朝上，P0 出纸朝左。「旋转标签」顺时针旋转 90°，按机型和规格记住视角。标尺、位置和尺寸按眼前的标签显示，X 从左向右，Y 从上向下，可选毫米或点。保存模板、导出和打印时沿用纸面坐标。新元素以眼前的正向插入，选中后可围绕中心单独旋转。

## 打印范围与自动断行

点画布空白处打开「标签规格」。安全边界默认四边各 1 mm，越界只提示。打印范围另设整张、靠边区域或矩形，范围外的墨点不输出。编辑时边名跟随视角，保存和命令行使用标准阅读方向。

英语按词换行。连续料号只在已确认的字符间断开。选中元器件文字，在「属性」调整料号断点，按完整原文应用；主动记住后，本机遇到相同的完整料号才复用。显示换行保留原始字符串，二维码使用绑定的原值。

例如，在 P0 的 12 × 30 mm 标签上添加文字 `{型号}`，启用自动字号并将文字框铺满画布。保存为「料号」后，可临时只用左侧 18 mm 预览。

```sh
LabelPrinter preview p0 /tmp/part.png --saved '料号' --set '型号=CW32L012C8U6' --area left=18
```

预览和打印均可通过 `--area` 临时覆盖模板范围。以阅读方向为准，`left=18` 表示左侧 18 mm，`right=18`、`top=8`、`bottom=8` 分别从对应边量取，`2,1,18,8` 指定距左、距上、宽和高（毫米），`full` 使用整张纸。选区外保持纸色，实际走纸长度由装入的纸型决定。

CLI 和任务 JSON 使用同一范围规则。例如 `--area 2,1,18,10` 对应 `"area":{"kind":"rect","x_mm":2,"y_mm":1,"width_mm":18,"height_mm":10}`。CLI 的 `preview` 会输出完整纸张的点阵 PNG。

## 编辑和打印

1. 在线设备只有一台时自动选择。多台时从顶栏选机，规格和模板随之筛选。单张和批量都沿用顶栏选机，自动优先 USB，其次 BLE。P2 每张仅在页首设置一次浓度 9。
2. 点击左栏组件居中插入，或拖到指定位置。双击文字会原位全选，单击字间移动光标，拖动选择，编辑中仍显示打印点阵。Enter 或点外部确认，Shift + Enter 换行，Esc 取消。单个变量直接改当前记录，混合表达式和序号在文字旁改原文，画布显示展开结果。
3. 用左侧「数据源」导入 Excel 或 CSV，核对列映射、固定值和序号。在顶栏新建、打开或保存模板，空间不足时从「更多」或「文件」中选择。首次保存和「另存为」时填写模板名称，已保存的模板点「保存」直接更新。模板保留布局和表达式，本次数据单独使用。第二栏提供 JSON v2 模板导入导出、点阵 PNG 导出，窄屏时收进「更多」或「文件」。
4. 单条记录按份数打印，超过一份时按钮显示实际张数。多条记录时，「打印这张」只提交当前记录一张，「打印全部」按记录数乘以份数提交。装纸不符时先实际换纸再确认。确认会更新该设备的装纸登记。
5. 「打印中心」在设备列表中连接或断开设备，在线时显示 USB 或 BLE。详情依次显示名称、耗材和打印测试。名称回车或移出焦点保存，耗材即选即存。手动断开会暂停自动重连，直到点击连接或重启。打印测试先预览再提交，任务页可筛选任务和查看逐张链路与回执。已排队或已发送均不能证明纸张已打印。结果不明时先核对实物，再选择继续或补打。

### 字体与字号

新建文字默认 32 点，固定字号和自动字号最低均为 16 点。旧模板中低于 16 点的正字号或上限按 16 点读取，打开时不改写文件。这里的「点」是打印头的一个像素。

标签文字固定使用内置的**思源黑体（简中 Regular）**。可打印 ASCII 字符等宽，包括空格、标点、字母和数字。两个 ASCII 字符占一个汉字的宽度，中文标点、全角字符和 Ω 等符号保留原宽。遇到缺字时，请根据提示更换相应字符。

- **固定**　按输入的字号排版，文字宽度随内容变化。
- **自动**　拖边或拖角改变文字框，文字按框和内容放大、缩小。按实际墨点尺寸适配，优先使用 32 点及以上的字号，空间不足或指定较低上限时可缩至 16 点。仍放不下时，预览提示超框，可继续打印。文字框不裁切墨点，纸张和指定打印范围仍生效。切换到自动时，原固定字号不会变成上限。可以另填上限，清空即取消。已有模板保留原有上限。
- **本张字号**　批量数据逐张计算，右侧显示当前张的实际字号。切回固定时，当前张的字号用于全部记录。手动换行保留，自动折行不写入原文。已有模板中的型号和品牌类型组合文字仍分别显示字号。

旧模板打开时忽略原字体设置，另存时省略字体名。字宽变化可能影响换行、居中和是否超框，打印前请核对预览。打开模板不会改写原文件，已排队的点阵保持不变。

[字体来源和许可](assets/fonts/SOURCES.txt) · [选型与实测](dhf/FONT-THERMAL-001.md)

### 画布操作

- 拖动空白处框选，Shift 点击增减选择。多选后可整体拖动或对齐，选中至少三个元素可等距分布。单选默认对齐安全边界与打印范围的交集。按住 Option 或 Alt 拖动可临时停用吸附。
- 方向键移动 1 点，Shift 加方向键约 1 mm。滚轮在画布上缩放，空格加拖动平移。数字框聚焦后才响应滚轮。
- 使用 ⌘ 或 Ctrl 配合 Z 撤销、Shift + Z 重做、D 复制一份、C 和 V 复制粘贴。图层行的 × 只删除该行，画布上的 × 删除当前元素，Delete 或 Backspace 删除选中项。
- 线段拖动端点，线宽单独调节。图标按图片保存，日期时间固定为插入时刻。表格由可单独移动的线条组成，每条线占一个图层，插入后整体选中。

## 接口

管理页原位编辑时可在 `POST /api/preview` 中提供文字元素 UUID `edit_id`。对应元素的 `edit_lines` 提供每行的 UTF-16 起止位置、字号、纸面点坐标矩形和行内相对插入位置。选区和光标只在浏览器显示。

管理页调用同源 `POST /api/{method}`，状态由 `/events` WebSocket 推送。HTTP MCP 地址为 `http://主机:端口/mcp`，支持 `catalog`、`devices`、`preview`、`print`、`job`。本机 Unix socket 为 `data/print-center.sock`，连接后读取首行 `LP1`，随后按行收发 JSON-RPC。

先查询设备和目录，用 `model`、完整 `template`、`rows` 和从零开始的 `index` 预览。打印时传入设备 UUID `device`、新任务 UUID `job_id` 和预览返回的 `preview_id`。批量时设 `all: true` 和 `copies`。断线后使用 `job` 按 `id` 查询，原参数同号重试不会重复入队，改稿需换号。

### 通用标签打印

使用 `Content-Type: application/json`，五个接口均为 POST。保留原模板接口，以下两种格式只在 HTTP API 中声明。

| 路径 | 调用方式 |
| --- | --- |
| `/api/catalog` | 发送 `{}`，检查顶层 `formats` 包含所需格式。每项 `media[]` 的 `model` 表示机型，`media.id` 为纸型 UUID，`media` 中也有毫米尺寸、DPI、可打点数及刀模。 |
| `/api/preview` | 每次传一页。无需设备，返回 PNG 数据 URL、最终打印点阵的 SHA-256 摘要 `preview_id`、逐区域结果 `items` 和警告数组 `warnings`。 |
| `/api/devices` | 发送 `{}`，从返回数组中选择机型匹配、身份明确且已登记该纸型的设备，使用它的 `id` 和 `media`。 |
| `/api/print` | 传设备、任务 UUID 和 `pages`。每页包含预览时的原文及对应摘要。返回 `id` 表示已入队。 |
| `/api/job` | 发送 `{"id":"任务UUID"}`，查看 `phase`、`reason`、`done`、`total` 和 `attempts` 中的逐张记录。 |

**尺寸约定**　以标签左上角为原点，X 沿走纸长向右，Y 沿纸宽向下，单位为 mm。按纸面坐标返回 PNG，独立于编辑器旋转。P0 的 12 × 30 mm 使用 `0 0 30 12`，P2 的 40 × 30 mm 使用 `0 0 30 40`。纸型决定实际点阵和裁切方式。安全边界只提示。

下面两个示例使用内置 P0 纸型。PNG 载荷省略，摘要来自本机模拟测试。实际调用请使用本次预览返回的摘要、目标设备 UUID 和新生成的任务 UUID。

#### 整张 SVG svg-v1

箭头占用一张 P0 的 12 × 30 mm 纸。先提交 `POST /api/preview`。

```json
{
  "format": "svg-v1",
  "model": "P0",
  "media_id": "50919b0f-87e0-4230-a14c-05e23811ba62",
  "svg": "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 30 12'><path d='M3 5H21V2L27 6L21 10V7H3Z'/></svg>"
}
```

预览返回以下 JSON。

```json
{
  "image": "data:image/png;base64,…",
  "preview_id": "2676b2164fbbb4191969cdacba86c7f156c3996931baa9f48538760b963063c6",
  "items": [
    {"error":null,"outside":false,"overflow":false,"excess":[0,0,0,0]}
  ],
  "warnings": []
}
```

调用方确认后提交 `POST /api/print`。

```json
{
  "format": "svg-v1",
  "model": "P0",
  "media_id": "50919b0f-87e0-4230-a14c-05e23811ba62",
  "device": "72a149fe-ff60-4c90-afca-a56e996fd091",
  "job_id": "a634e71a-ccbf-4a33-b840-fc5180d053d7",
  "copies": 1,
  "pages": [
    {
      "svg": "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 30 12'><path d='M3 5H21V2L27 6L21 10V7H3Z'/></svg>",
      "preview_id": "2676b2164fbbb4191969cdacba86c7f156c3996931baa9f48538760b963063c6"
    }
  ]
}
```

入队成功返回 `{"id":"a634e71a-ccbf-4a33-b840-fc5180d053d7"}`。

#### 区域图文 regions-v1

文字、分隔线和第二行文字分占三个区域，区域内的 SVG 使用局部坐标。先提交 `POST /api/preview`。

```json
{
  "format": "regions-v1",
  "model": "P0",
  "media_id": "50919b0f-87e0-4230-a14c-05e23811ba62",
  "regions": [
    {"type":"text","x":1,"y":1,"w":28,"h":6,"text":"SS8050"},
    {"type":"svg","x":1,"y":7,"w":28,"h":0.5,"svg":"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 28 0.5'><rect y='0.125' width='28' height='0.25'/></svg>"},
    {"type":"text","x":1,"y":8,"w":28,"h":3,"text":"UMW · NPN"}
  ]
}
```

预览返回以下 JSON。

```json
{
  "image": "data:image/png;base64,…",
  "preview_id": "19d128ff7a245bd5f41eb5b6cac17928ee08e6843e4f110ada26b24f1313716e",
  "items": [
    {"error":null,"outside":false,"overflow":false,"excess":[0,0,0,0]},
    {"error":null,"outside":false,"overflow":false,"excess":[0,0,0,0]},
    {"error":null,"outside":false,"overflow":false,"excess":[0,0,0,0]}
  ],
  "warnings": []
}
```

调用方确认后提交 `POST /api/print`。

```json
{
  "format": "regions-v1",
  "model": "P0",
  "media_id": "50919b0f-87e0-4230-a14c-05e23811ba62",
  "device": "72a149fe-ff60-4c90-afca-a56e996fd091",
  "job_id": "e4bc89f7-7993-4812-bbf2-fc6ec270b163",
  "copies": 1,
  "pages": [
    {
      "regions": [
        {"type":"text","x":1,"y":1,"w":28,"h":6,"text":"SS8050"},
        {"type":"svg","x":1,"y":7,"w":28,"h":0.5,"svg":"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 28 0.5'><rect y='0.125' width='28' height='0.25'/></svg>"},
        {"type":"text","x":1,"y":8,"w":28,"h":3,"text":"UMW · NPN"}
      ],
      "preview_id": "19d128ff7a245bd5f41eb5b6cac17928ee08e6843e4f110ada26b24f1313716e"
    }
  ]
}
```

入队成功返回 `{"id":"e4bc89f7-7993-4812-bbf2-fc6ec270b163"}`。

#### 图文和尺寸校验

- 整页 SVG 的 `viewBox` 为 `0 0 走纸长 纸宽`。省略时按纸型补齐。显式宽高和坐标范围必须与纸型一致，尺寸不符直接拒绝。
- 区域 SVG 的物理尺寸由 `w` 和 `h` 确定。可使用独立的 `viewBox`，例如将 `0 0 160 100` 放入 16 × 10 mm 的区域。原点可偏移，宽高须为正。按比例居中适配，多出的空间留白。未提供 `viewBox` 时使用 `0 0 w h`，显式宽高须匹配区域。
- `items` 按输入顺序返回，整页 SVG 对应一项，混排中的空文字区域也保留一项。`outside` 表示该层有墨点落在打印头范围或刀模之外。`excess` 依次给出左、右、上、下超出安全边界的点数，逐层独立测量。整页 `warnings` 按叠放裁切后的实际可见墨点计算。文字溢出或区域无效时直接返回 HTTP 400。
- SVG 文字须转为路径。允许内部引用和内嵌图片，拒绝脚本、外部资源、本地文件及外部实体。内嵌 SVG 同样检查。
- 区域 `x/y/w/h` 可使用小数，宽高须为正数，换算后至少各占一个点。区域须位于纸内。按数组顺序绘制，后绘制的区域覆盖前面内容，透明位置保留下层。
- `text` 按原文渲染，含花括号的内容也按字面打印。内置思源黑体按实际墨点自动选取可容纳的最大字号，水平、垂直居中。支持显式换行、中文自然换行、英文按词换行和已知料号断点。最低 16 点仍放不下会报错。
- 单个请求沿用 64 MiB 上限。每个文字区域使用现有 4096 字节限制。单个 SVG 的内嵌位图解码与图案渲染分别按 2400 万像素预算检查，内嵌 SVG 文档递归最多 16 层。

#### 批量与重试

同一请求共用 `format`、机型、设备和纸型。单页也放入 `pages`。多页分别预览，确认后按顺序加入数组。`copies` 默认为 1，按页连续出纸。例如 A、B 各两份的顺序为 A、A、B、B。含份数每批最多 500 张。

每页重新渲染并核对摘要，任意一页失败整批不入队。装纸以设备登记为准，未登记或纸型不符时拒绝，无法通过 `confirm_stock` 修改登记。设备离线时沿用队列重连，手动断开时等待用户连接。入队后换纸会等待恢复原装纸。实际出纸中断时请核对逐张回执。

断线时使用相同的 `job_id` 和原请求重试。已接收的任务返回原编号，改动内容后复用编号会收到 `JOB_CONFLICT`。改稿请重新预览并换新编号。

内容校验失败返回 HTTP 400，`page` 和 `region` 从 1 开始，按错误位置提供。以下示例表示第二页的第二个区域使用了零宽度的 `viewBox`。

```json
{
  "code": "INVALID_SVG",
  "error": "第 2 页，第 2 个区域，SVG viewBox 须包含四个有限数值，宽高须为正数",
  "page": 2,
  "region": 2
}
```

完整错误码和验证记录见[通用打印接口设计](dhf/HTTP-ARTWORK-001.md)。

## 设备准入与第三方协议资料

准入依据是打印 API 完全透明：上位机使用的命令格式、图像编码、传输过程以及成功状态的含义均可审阅。项目独立实现或使用授权明确的开源代码，打印链路无需厂商闭源 SDK。

| 型号 | 可核查的实现或实机记录 | 本项目状态 |
| --- | --- | --- |
| 德佟 P0 | 已查阅的第三方项目分别记录了 P2 蓝牙打印和 DP27P USB 打印，本项目已完成 P0 USB 和 BLE 单张点阵试打。[P2 协议项目](https://github.com/IvanLi-CN/detonger) · [DP27P 驱动](https://github.com/sb-child/dz-print) | 打印中心支持 12 × 30 mm、12 × 22 mm。12 × 30 mm 已核对 USB、BLE 正式队列的逐张回执。 |
| 德佟 P1 / DT01 | 第三方实机抓包记录显示，打印使用经典蓝牙 RFCOMM 通道 1，BLE 可读取状态和计数器。其 Python 打印入口默认选择 `sdk-compact`，编码器会加载随附 SDK。可参考独立抓包记录和传输逻辑。[逆向记录](https://github.com/NicoSeg735/label-printer/blob/main/HISTORIAL_INVESTIGACION.md) · [传输源码](https://github.com/NicoSeg735/label-printer/blob/main/printer.py) | 仅作协议研究。无厂商 SDK 的完整编码与出纸链路待验证。 |
| 德佟 P2 | 第三方 Rust 项目报告在 P2 上测试了 BLE 打印。协议编码与传输分包实现，公开入口有 `scan`、`connect` 和 `PrinterConnection::print_png`。[项目与测试型号](https://github.com/IvanLi-CN/detonger) · [Rust API](https://github.com/IvanLi-CN/detonger/blob/3ef5904738bb528e8145ab3b9eb71bafc542341f/crates/detonger-printer/src/lib.rs) · [帧格式与点阵编码](https://github.com/IvanLi-CN/detonger/blob/3ef5904738bb528e8145ab3b9eb71bafc542341f/docs/protocol.md) | 本项目依据公开协议独立实现 BLE 驱动，安装时无需上游库。除第三方记录的 49535343 系列外，实机还发现 FF00 服务下的 FF02 可写特征。该通道已用于实机标定试打。[本项目 P2 驱动](src/p2.rs) · [BLE 服务与特征说明](https://github.com/IvanLi-CN/detonger/blob/3ef5904738bb528e8145ab3b9eb71bafc542341f/docs/ble.md) |

### 其他有公开协议的候选机型

- **德佟 DP27P（USB）**。`dz-print` 有本型号的实机记录及 MPL-2.0 驱动。P2 和 DP27P 都出现 `0x1F 0x2B` 点阵行命令。P2 的参考实现走 BLE，每行最多 384 点；DP27P 样机的打印宽度为 576 点，USB 还涉及 HID 分包、缓冲区流控和按版本计算的校验。两者的打印数据不能直接互换。[DP27P 逆向协议](https://github.com/sb-child/dz-print/blob/master/protocol.md) · [USB 流控](https://github.com/sb-child/dz-print/blob/master/flow-control.md) · [开源驱动](https://github.com/sb-child/dz-print)
- **Zebra ZD421**。该系列支持公开的 ZPL II 指令集，可独立生成打印数据。接口随具体配置变化，网络打印需要带网络接口的机型。[型号规格](https://www.zebra.com/content/dam/zebra_dam/en/tech-specs/zd421-tech-specs-en-us.pdf) · [ZPL 指令手册](https://www.zebra.com/content/dam/support-dam/en/documentation/unrestricted/guide/software/zpl-zbi2-pg-en.pdf) · [第三方 ZPL 生成器](https://github.com/cod3monk/zpl)

## 验证边界

测试覆盖媒体、Excel、CSV、列匹配、图层排序、序号、条码、96 × 200 点阵旋转、BLE 封包与行编码，以及画布移动/缩放边界和模板文件往返。P2 测试覆盖居中点阵转换与 BLE 消息编码。

## 边界标定

在打印中心选择 P0 或 P2 和实际装纸规格，点击「边界标定」。离线也能预览。点击「打印这张」只提交一张，实际链路和回执见任务详情。

将箭头朝上，从四边各自的纸边向内读数。每阶 1 点，203 dpi 时约 0.125 mm，每个长刻度间隔 8 点，约 1 mm。标定图覆盖整张标签，独立于编辑器裁剪和安全边界。P2 整张固定浓度 9，P0 沿用设备协议。
