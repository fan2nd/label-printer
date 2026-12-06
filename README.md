# label-printer

这是 **Dioxus Desktop 原生桌面版**，不是旧的浏览器版。不用 Python，不需 Chrome/Edge 浏览器，也不启动 HTTP 服务。界面由操作系统的 WebView 渲染，Excel、CSV、模板、图像转换和设备通信都在本机 Rust 进程执行。

当前提供德佟 P0 和 P2（USB HID、BLE）打印驱动。设备连接、耗材匹配、点阵转换和逐张发送通过 `src/device.rs` 接入；预览、模板和批量任务共用同一套流程。


## macOS 打包与部署

开发机首次安装打包工具，运行 `cargo install cargo-bundle --version 0.12.0 --locked`。在项目根目录生成应用包并做本机临时签名：

```sh
cargo bundle --release
app=target/release/bundle/osx/label-printer.app
codesign --force --sign - "$app"
codesign --verify --strict "$app"
```

只部署 `label-printer.app`。将它复制到目标 Mac 上有写权限的目录，例如 `~/Applications/`。更新时等任务结束，退出应用和无头服务后替换整个应用包。用户模板、装纸记录、队列和编辑器设置位于应用包旁的 `label-printer-data/`。沿用原部署目录即可继续读取原数据。

在 Finder 双击应用打开工作台，首次使用蓝牙时允许访问。下文的 `label-printer` 命令均可直接调用包内程序。在目标 Mac 的终端中可为当前会话设置别名：

```sh
alias label-printer="$HOME/Applications/label-printer.app/Contents/MacOS/label-printer"
label-printer service devices
```

要单独运行无头打印中心，执行 `label-printer service run`。登录启动项的可执行路径填写包内程序的绝对路径，参数分别为 `service` 和 `run`。

## 命令行

直接启动打开桌面工作台。传入子命令可在终端查看规格、生成点阵 PNG 或打印一张。以下示例使用 P2 与 40 × 30 mm 标签。

```sh
label-printer media
label-printer preview p2 /tmp/label.png --template label.json
label-printer print p2 usb --template label.json
label-printer print p2 ble --template label.json
```

桌面导出的模板可用 `--template` 读取，序号默认取 0001，当前命令只处理单张内容。运行 `--help` 查看连接方式和用法。失败信息写入标准错误并返回非零退出码。

桌面「复制为新模板」保留当前规格、元素和变量，并生成独立名称。修改副本后点「保存模板」即可复用。「新建空白」沿用当前耗材规格。

CLI 与桌面共用本机模板库。`templates` 列出名称，`--saved` 按名称载入。文件模板和本机模板都可重复使用 `--set 字段=值` 填写变量，用 `--seq` 设置本张序号。例如模板内容为「{名称} {seq}」时可运行：

```sh
label-printer templates
label-printer preview p2 /tmp/label.png --saved '物料标签' --set '名称=接线端子' --seq 0018
```

## Windows x64

1. 解压 Windows 运行包，双击 `label-printer.exe`。请将 `WebView2Loader.dll` 与 exe 放在同一目录。
2. Windows 须有 [Microsoft Edge WebView2 Evergreen Runtime](https://developer.microsoft.com/microsoft-edge/webview2/)。很多 Windows 10/11 已预装；它是界面运行时，不需要打开浏览器。
3. 开启打印机或插入 USB，打开「打印中心」查看自动连接的机器，登记装纸并设为编辑器目标。蓝牙设备被其他应用占用时先释放连接。
4. P2 将热敏间隙标签居中装入，选择对应纸张规格。用「打印这张」核对方向、边距和条码，再运行批量打印。

系统适配：Windows 用系统 WinRT BLE，macOS 用 CoreBluetooth，Linux 用 BlueZ/D-Bus；P0 和 P2 的 USB 使用 hidapi 访问 HID 接口。**Windows x64 文件在 Linux 交叉构建，未在 Windows 真机启动；Windows 上的设备连接和打印仍待验证。**

## 标签规格方向公约

耗材规格统一写作 **纸宽 × 走纸长（mm）**。纸宽沿打印头，垂直于走纸方向，对应 `width_mm`。走纸长沿纸带，对应 `length_mm`。模切标签取单张外形尺寸。

编辑画布以左上角为原点。**X 沿走纸轴向右增加，Y 沿纸宽轴向下增加**。四边标定按实物出纸方向读图。箭头朝上，T 是先出纸边，B 是最后出纸边，L/R 是此时纸面的左/右边。点阵尺寸按 X × Y 书写。例如 P2 的 40 × 30 mm 标签，纸宽 40 mm、走纸长 30 mm，在 203 dpi 下画布为 240 × 320 点。

编辑区首次按长边水平显示标签，箭头指向出纸边。点击「出纸 · 旋转」顺时针转动 90°，方向立即按机型和标签规格保存在本机。换模板、切回该规格或重启后都会恢复。拖动和方向键跟随屏幕方向，位置输入框仍使用标签的 X/Y 坐标。保存模板、导出和打印均使用标签坐标。选中元素后，可用「元素旋转」单独指定顺时针角度（0°、90°、180°、270°）。元素占用区域的左上角保持在原 X/Y，角度随模板保存，并用于预览和打印。

## 打印范围与自动断行

“范围”按标签正向阅读时的上下左右定义，默认整张。在「规格」中按毫米分别设置左、右、上、下留白，范围按钮显示剩余宽高。范围外的墨点在预览和打印时留白。手动移动、旋转、试打均可照常操作；选回整张即可显示完整元素。保存模板会保存范围，打印确认窗口里的调整只用于本次。

英语按词换行。连续料号只在已确认的字符间断开。预览中编辑料号断点只影响当前记录；主动记住后，本机遇到相同的完整料号才复用。显示换行保留原始字符串，二维码使用绑定的原值。

```sh
label-printer preview p0 /tmp/part.png --saved 'P0 元器件 · 全宽' --set '型号=CW32L012C8U6' --area left=18
```

预览和打印均可通过 `--area` 临时覆盖模板范围。以阅读方向为准，`left=18` 表示左侧 18 mm，`right=18`、`top=8`、`bottom=8` 分别从对应边量取，`2,1,18,8` 指定距左、距上、宽和高（毫米），`full` 使用整张纸。选区外保持纸色，实际走纸长度由装入的纸型决定。

CLI 和任务 JSON 使用同一范围规则。例如 `--area 2,1,18,10` 对应 `"area":{"kind":"rect","x_mm":2,"y_mm":1,"width_mm":18,"height_mm":10}`。CLI 的 `preview` 会输出完整纸张的点阵 PNG。

## 元器件模板

德佟 P0 的 12 × 30 mm 和 12 × 22 mm 圆角纸各有电阻、电容、MOS 管和三极管料盒模板。选好规格后在「模板」中点选即可。

## 操作

在「规格 → 安全边界」独立设置四边留白，默认各 1 mm。设置随当前机型和纸型保存。虚线和越界提示用于编辑，仍可自由拖动、试打和打印。「打印范围」决定最终输出区域。

默认标签字体为随应用分发的俐方体 Cubic 11。新建文字和序号使用 12 个打印点，可在元素属性中修改字号或选择系统字体。FreeType 生成单色墨点，换行和居中使用字形的实际宽度。P0 元器件模板在元素内部调整字号、居中并按指定断点换行。预览和打印共用同一份点阵。画布初次打开时长边水平，旋转后插入元素按当前视角正放。[俐方体项目](https://github.com/ACh-K/Cubic-11)

本软件的文字栅格化使用 FreeType。Portions of this software are copyright © The FreeType Project. All rights reserved. [FreeType 许可证](assets/fonts/FreeType-LICENSE.txt)

左侧元素列表从前层到后层排列，拖动一行或使用上移、下移可调整叠放顺序。顺序随模板保存，并用于预览和打印。

从「插入组件」选择文字、图片、码图或序号，选中后在「属性」调整。元素工具可添加直线、矩形和椭圆。直线可调长度和线宽，矩形和椭圆可选空心或实心。选中任意元素可复制，副本使用独立 ID，并在 X、Y 方向各错开 4 点。

- P2 可选蓝牙或 USB。USB 自动识别 HID 设备，通过命令查询实际型号；部分系统将它显示为 “DP27 Label Printer”。已在同一台 P2 的 USB 和 BLE 上分别发送一张 40 × 30 mm 四边标定图，设备印张计数各增 1。选该规格后，在「规格 → 标定四边范围」可重打。图上的实线位于纸面坐标边缘，虚线内缩 8 点（约 1 mm）。[HID 封装](https://github.com/sb-child/dz-print/blob/8792cac50749c29273ee6fe05ea02af5bbe0abb9/protocol.md) · [USB 缓冲区流控](https://github.com/sb-child/dz-print/blob/8792cac50749c29273ee6fe05ea02af5bbe0abb9/flow-control.md)
- P2 默认使用 40 × 30 mm 规格。自定义规格最大纸宽 57 mm，203 dpi 下可打印宽度最多 384 点，可打印长度最多 1600 点。窄幅内容按居中装纸转换为完整的 48 字节点阵行。
- [标签类型库](assets/labels.yaml) 定义内置规格，每个机型的第一项是默认规格。每项填写整数毫米的 `width_mm`、`length_mm`，可选 `name`。Cargo 构建时校验并嵌入规格。每个方向按毫米 × 机型分辨率 ÷ 25.4 四舍五入到整点，纸宽方向再取打印头宽度上限（P0 为 96 点，P2 为 384 点）。在「规格」选择标签。自定义规格可预览。切换规格不会静默缩放或裁切版面，已有元素超界会提示。
- YAML 规格的 `cut` 可记录 `rounded`（圆角）和 `combined`（组合标签）。如有实测刀模，可用 `radius_dots` 指定圆角半径，组合标签用 `regions_dots` 列出各区的 `[x, y, 宽, 高]`，坐标单位为打印点，x 沿走纸方向。已配置的圆角和分区按刀模裁切。
- 工作台默认显示「打印预览」。P0 和 P2 均按 203 dpi 输出，预览使用对应机型的单色打印数据。可直接拖动选框调整位置。
- 「加 图片」支持 PNG、JPEG 和 BMP。导入时按比例适配标签，透明区域按白底处理。可拖动右下角或输入宽高调整尺寸，在「黑白阈值」「抖动」「反色」中调整取模效果。模板内保存灰度图和参数，重新打开仍可调整。
- 文字字号用打印点指定。增删字符、切换表格记录时，选框按当前字形自动收紧或展开，字号保持固定。
- 二维码和 Code 128 的选框贴合码图。拖动右下角按整模块缩放；二维码保持正方形，条码的条高可以单独调整。方向键移动元素，Shift 加大步长，Alt + 方向键调整码图尺寸。
- 启动和「载入默认」均使用空白标签。「删除越界元素」按当前记录和耗材规格一次移除越界元素，包括墨点落在首尾留白或刀模间隙中的元素。
- 元素可拖出标签四边，也可直接输入负坐标。预览提示当前记录的越界元素和码图遮挡；试打和批量打印均保留走纸间隙内的图案，空白标签也可打印。布局时请在二维码四周、条码左右留出扫码所需的空白，并试打核对。
- `{seq}` 是递增序号，`{字段名}` 引用模板数据。手动填写时按记录数生成，导入表格后每行一条记录。每条记录可连续打印多份，各份使用相同序号，单批最多 500 张。可逐张预览和试打，其他记录的排版错误在整批打印前检查。
- 在「数据 → 导入表格」选择 Excel（.xlsx、.xls、.xlsm）或 UTF-8 CSV，也可以直接粘贴 CSV。Excel 取工作表第一行有内容的行作表头，跳过空行，多工作表可切换。
- 表头优先按字段名匹配，再识别常见写法，如 MPN 对应型号、Footprint 对应封装。只有缺列或有歧义的字段需要指定列，也可给整批填写固定值。没有引用的列不会印到标签上。
- 使用「保存模板」加入本机列表，用模板面板的「导出」得到可移交的版本化 JSON。新版导出 v2，可读取 v1 模板。文件保存介质和全部元素（保留 `{seq}`、表格字段占位符），不保存导入的表格数据、当前张数或蓝牙设备。另一台机器可用「导入模板」打开，若希望加入本机列表再点保存。
- 模板写入程序旁数据目录的 `templates.json`。模板保存纸张尺寸与可打印点数。此版本不读取旧浏览器版的站点存储。
- 编辑时的排版警告用于即时修正；连接、读写、保存、打印等已执行操作失败时出现独立弹窗。右下角「确认」只关闭提示，不重试、不重发，不改变已有数据。
- P0 和 P2 蓝牙意外断开时会弹窗提示，并展开连接面板。批量打印会停止发送后续标签，并显示已确认或已发送的张数。
- P2 可在顶栏设备按钮旁选择打印浓度（1～15，默认 1）。USB 和蓝牙共用该设置，命令行打印可用 `--density 10` 指定。
- 预览上方的「打印这张」只打当前一份。总张数大于一时，「打印全部」按记录数和份数提交。单台在线且装纸匹配时直接入队。多台或需要换纸时在编辑器内确认，指定链路或临时调整范围使用「打印选项」。结果在预览上方显示。批量打印期间可点「停止后续打印」，正在发送的当前张会完成本次传输。P0 显示逐张回执，P2 显示已发送张数，实际出纸需核对实物。
- 发送前整批检查并生成点阵，逐张发送。失败后不会自动重发；按界面显示的进度核对实物再继续。桌面端与 CLI 共用字库和点阵渲染。

## 从源码构建

桌面 UI 构建使用 Rust/Cargo，无需 Dioxus CLI 或 Python。随包构建以 Rust 1.100 为验收工具链。

```sh
cargo build --release --locked
cargo test --no-default-features --features ble --locked
```

- Windows 与 macOS：在目标机上安装 Rust 及目标平台的工具链。
- Debian/Ubuntu 系 Linux：构建 UI 需要 GTK 3、WebKitGTK 4.1、适用的系统托盘开发包、pkg-config 和 libudev-dev。BLE 需要运行中的 BlueZ、系统 D-Bus 和可用的蓝牙适配器。当前提供 Linux 源码。
- 窗口与样式由 Dioxus Desktop 0.7 运行；蓝牙由 `btleplug` 执行。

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

Windows 包随附微软 x64 `WebView2Loader.dll`，按 [Microsoft 的桌面分发说明](https://learn.microsoft.com/microsoft-edge/webview2/concepts/distribution) 部署；不捆绑 WebView2 Runtime 安装程序。

## P2 打印质量校准

桌面端选中 P2，在「规格」打开「打印质量校准」。40 × 30 mm 纸每档一张，共四张。按实物分别评价黑条、字体和机器码，保存评价后可随时查阅。打印浓度在顶栏手选 1–15 档，默认 1。

CLI 与桌面共用本机校准记录。用创建命令返回的 UUID 替换下文的 UUID，用实际设备名及纸材建立记录。

```console
label-printer quality new --device P2 --material 白色热敏纸 --media 40x30
label-printer quality preview UUID sample.png
label-printer quality print UUID ble
label-printer quality items
label-printer quality rate UUID 5 large 清晰
label-printer quality list
```

USB 打印时将 `ble` 改为 `usb`。普通打印命令用 `--density 5` 指定本次浓度。

## 多机打印中心与 MQTT

编辑器和设备页的「连接设备」窗口按 USB、BLE 列出连接端点，可查看连接结果并重连。任务页的「状态」支持筛选，默认全部。

编辑器内可直接打印这张或批量打印。确认框按当前装纸匹配设备，多台时手选；需要换纸时，在换纸后点击「已换纸，打印」登记并入队。整批使用同一设备。

打开桌面客户端或运行 `label-printer service run` 即开始扫描 USB 和蓝牙。打印中心列出在线和已登记的设备。点设备行可命名工位、登记**实际装入的纸型和纸材**，再点「设为编辑器目标」。USB 与蓝牙对应同一物理机时共用队列，每张开始前优先使用 USB；身份有歧义时在设备详情选择另一接口并确认。首次启动桌面版时，窗口和打印中心共用一个进程，关窗时一起退出。先运行无头中心再打开窗口时，窗口连接已有中心，关窗后无头中心继续接单。单独运行 CLI 提交或恢复任务时，若由此次命令托管中心，命令会等待任务完成或挂起再退出。

在打印中心的「MQTT」填写已有服务器和实例名，或将配置保存为 JSON 后运行 `label-printer service broker broker.json`。例如：

```json
{"host":"localhost","port":1883,"instance":"workshop","tls":false}
```

可填写 `username`、`password`，TLS 连接设置 `tls: true` 及对应端口。向 `label-printer/workshop/print` 发布 QoS 1 非保留消息，订阅 `label-printer/workshop/status/+` 接收回执。以下示例从桌面导出的固定模板生成任务 JSON，并按其纸型和指定纸材派单。

```sh
jq --arg id "$(uuidgen)" '{job_id:$id,media:.template.media.id,material:"白色热敏纸",template:.template,fields:{"名称":"接线端子"}}' label.json > job.json
```

- 每个新任务使用新的 `job_id`。相同内容重发同一 UUID 返回现有状态，改过内容的重复 UUID 会收到冲突回执。回执包含状态及递增版本，可用版本去除重复回执。
- 指定设备时填 `device`（打印中心设备 UUID，可由 `service devices` 查询）。同时给出纸型或纸材时会核对装纸。MQTT 任务使用内嵌 `template` 与变量。本机 `service submit` 也接受已生成的打印头点阵 `raster`。可指定 `copies`、P2 的 `density` 和模板序号 `sequence`。
- 缺匹配设备时保持排队。旧任务若没有模板、原始点阵或已生成的页面，将提示使用模板重新提交。断连时当前张结果不明，核对纸面后选择已出或补打。P2 的「已发送」表示数据已送出。
- P0 作业可用 `"transport":"usb"` 或 `"transport":"ble"` 固定接口，省略时优先 USB。任务详情和 `service jobs` 显示本张实际链路与回执；MQTT 状态含 `page`、`actual_transport`、`page_id`、`received_page_id` 和 `receipt`。
- 同一 JSON 可用 `label-printer service preview job.json page.png` 预览固定页面。用 `service submit job.json` 入队，`service jobs` 查看进度，`service resume UUID printed` 或 `reprint` 处理结果不明的张。挂起任务支持 `retry`、`density=5`。
