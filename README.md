# LabelPrinter

打印机所在的电脑运行一个 Rust 后台。Vue 3 + TypeScript 管理页编译进应用，其他电脑打开浏览器即可使用。德佟 P0 和 P2 的 USB、BLE、装纸、模板、预览和逐张回执由同一打印中心管理。

在菜单栏选择「打开管理页面」，或访问 [本机管理页](http://localhost:17843/)。其他设备使用菜单里的「复制访问地址」，例如 [Mac mini 管理页](http://macmini.local:17843/)。若主机名无法解析，可改用主机 IP。关闭网页后队列继续运行，选择菜单栏「退出」才会停止后台。

**网络访问无需登录或配对。** HTTP 使用明文，所有能连接 TCP 17843 的设备都能读取任务、修改装纸和模板、发起打印。请留意网络可达范围。

## macOS 打包与部署

开发机准备 Rust、Node.js 22.12 以上和 pnpm 11，先在 web 目录执行 `pnpm install --frozen-lockfile`。首次安装打包工具，运行 `cargo install cargo-bundle --version 0.12.0 --locked`。在项目根目录生成应用包并做本机临时签名：

```sh
cargo bundle --release --format osx
app=target/release/bundle/osx/LabelPrinter.app
codesign --force --sign - "$app"
codesign --verify --strict "$app"
```

只部署 `LabelPrinter.app`。将它复制到目标 Mac 上有写权限的目录，例如 `~/Applications/`。更新时等任务结束，退出应用和无头服务后替换整个应用包。用户模板、装纸记录、队列和编辑器设置位于应用包旁的 `data/`。更新前请核对旧版待发送任务，先备份 data。新版保留旧历史，不再转发旧中心的待发任务。

在 Finder 双击后应用驻留菜单栏，首次使用蓝牙时允许访问。无需注册系统服务。可在终端为包内程序设置别名。

```sh
alias LabelPrinter="$HOME/Applications/LabelPrinter.app/Contents/MacOS/LabelPrinter"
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

在「模板」中使用「另存为」保存独立副本。「新建空白标签」沿用当前耗材规格。

CLI 与管理页共用本机模板库。`templates` 列出名称，`--saved` 按名称载入。文件模板和本机模板都可重复使用 `--set 字段=值` 填写变量，用 `--seq` 设置本张序号。例如模板内容为「{名称} {seq}」时可运行：

```sh
LabelPrinter templates
LabelPrinter preview p2 /tmp/label.png --saved '物料标签' --set '名称=接线端子' --seq 0018
```



## 标签规格方向公约

耗材规格统一写作 **纸宽 × 走纸长（mm）**。纸宽沿打印头，垂直于走纸方向，对应 `width_mm`。走纸长沿纸带，对应 `length_mm`。模切标签取单张外形尺寸。

编辑画布以左上角为原点。**X 沿走纸轴向右增加，Y 沿纸宽轴向下增加**。四边标定按实物出纸方向读图。箭头朝上，上边先出纸，下边最后出纸，左右按此方向读取。点阵尺寸按 X × Y 书写。例如 P2 的 40 × 30 mm 标签，纸宽 40 mm、走纸长 30 mm，在 203 dpi 下画布为 240 × 320 点。

编辑区首次按长边水平显示标签，箭头指向出纸边。点击「旋转标签」顺时针转动 90°，方向立即按机型和标签规格保存在本机。换模板、切回该规格或重启后都会恢复。拖动跟随屏幕方向，位置输入框仍使用标签的 X/Y 坐标。保存模板、导出和打印均使用标签坐标。选中元素后，可用「元素旋转」单独指定顺时针角度（0°、90°、180°、270°）。元素占用区域的左上角保持在原 X/Y，角度随模板保存，并用于预览和打印。

## 打印范围与自动断行

「规格」中的安全边界默认四边各 1 mm，越界只提示。打印范围另设整张、靠边区域或矩形，按默认阅读方向定位，范围外的墨点不输出。

英语按词换行。连续料号只在已确认的字符间断开。选中元器件文字，在「属性」调整料号断点，按完整原文应用；主动记住后，本机遇到相同的完整料号才复用。显示换行保留原始字符串，二维码使用绑定的原值。

```sh
LabelPrinter preview p0 /tmp/part.png --saved 'P0 元器件 · 全宽' --set '型号=CW32L012C8U6' --area left=18
```

预览和打印均可通过 `--area` 临时覆盖模板范围。以阅读方向为准，`left=18` 表示左侧 18 mm，`right=18`、`top=8`、`bottom=8` 分别从对应边量取，`2,1,18,8` 指定距左、距上、宽和高（毫米），`full` 使用整张纸。选区外保持纸色，实际走纸长度由装入的纸型决定。

CLI 和任务 JSON 使用同一范围规则。例如 `--area 2,1,18,10` 对应 `"area":{"kind":"rect","x_mm":2,"y_mm":1,"width_mm":18,"height_mm":10}`。CLI 的 `preview` 会输出完整纸张的点阵 PNG。

## 元器件模板

德佟 P0 的 12 × 30 mm 和 12 × 22 mm 圆角纸各有电阻、电容、MOS 管和三极管料盒模板。选好规格后在「模板」中点选即可。

## 编辑和打印

1. 在线设备只有一台时自动选择。多台时从顶栏选机，规格和模板随之筛选。P0 可指定 USB、BLE 或自动，P2 每张仅在页首设置一次浓度 9。
2. 选择模板或添加组件。「数据」可导入 Excel 或 CSV，核对列映射、固定值和序号。模板使用版本 2 的 JSON 交换格式，含纸型与元素，导入后可另存。画布导出 PNG。
3. 「打印这张」只提交当前记录一张，「打印全部」按记录和份数提交。装纸不符时先实际换纸再确认。确认会更新该设备的装纸登记。
4. 「打印中心」按实体设备列出 USB 和 BLE。选择标签规格会立即保存。设备设置内可改别名和连接偏好。手动断开会暂停自动重连，直到点击连接或重启。打印测试先预览再提交，任务页可筛选任务和查看逐张链路与回执。已排队或已发送均不能证明纸张已打印。结果不明时先核对实物，再选择继续或补打。

## 接口

管理页调用同源 `POST /api/{method}`，状态由 `/events` WebSocket 推送。HTTP MCP 地址为 `http://主机:17843/mcp`，支持 `catalog`、`devices`、`preview`、`print`、`job`。本机 Unix socket 为 `data/print-center.sock`，连接后读取首行 `LP1`，随后按行收发 JSON-RPC。

先查询设备和目录，用 `model`、完整 `template`、`rows` 和从零开始的 `index` 预览。打印时传入设备 UUID `device`、新任务 UUID `job_id` 和预览返回的 `preview_id`。批量时设 `all: true` 和 `copies`。断线后使用 `job` 按 `id` 查询，原参数同号重试不会重复入队，改稿需换号。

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



## 打印测试

在打印中心选择设备和实际装纸规格。离线也能预览，点击「打印这张」只提交当前一张。实际链路和回执见任务详情。

- **边界标定**适用 P0 和 P2。将箭头朝上，从四边各自的纸边向内读数。每阶 1 点，203 dpi 时约 0.125 mm，每个长刻度间隔 8 点，约 1 mm。样张独立于编辑器裁剪和安全边界。
- **质量测试**适用 P2。比较不同长度的实黑块、横竖线、两种字号的常规和加粗文字，并检查二维码和条形码。40 × 30 mm 包含 1、3、6、12、20 mm 黑块。40 × 20 mm 略过 20 mm 黑块。P2 所有打印整张固定 9 档，P0 沿用设备协议。

CLI 可按规格或规格 UUID 导出点阵和打印。页码从 1 开始，USB 可将 ble 换成 usb。

~~~console
LabelPrinter quality preview sample.png --media 40x30 --sheet 1
LabelPrinter quality print ble --media 40x30 --sheet 1
~~~
