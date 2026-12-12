import { uuid, type Obj } from "./api";
export const contentHints: Record<string, string> = {
  Text: "输入文字",
  Qr: "输入二维码内容",
  Barcode: "输入条形码内容",
};
export const tools: Record<string, [string, string]> = {
  Text: ["文字", "M4 6V4H20V6M12 4V20M8 20H16"],
  Image: ["图片", "M3 4H21V20H3ZM3 16L9 10L14 15L17 12L21 16M15 8H16"],
  Icon: [
    "图标",
    "M22 12A10 10 0 1 1 2 12A10 10 0 1 1 22 12M8 9h.5M15.5 9h.5M8 14q4 6 8 0",
  ],
  Barcode: ["条形码", "M3 4V20M6 4V20M10 4V20M12 4V20M16 4V20M21 4V20"],
  Qr: [
    "二维码",
    "M3 3H10V10H3ZM14 3H21V10H14ZM3 14H10V21H3ZM14 14H17V17H14ZM20 14V20H15",
  ],
  Date: ["日期时间", "M22 12A10 10 0 1 1 2 12A10 10 0 1 1 22 12M12 6V12H7"],
  Table: ["表格", "M2 4H22V20H2ZM2 9H22M2 14H22M10 4V20"],
  Rectangle: ["矩形", "M3 5H21V19H3Z"],
  Line: ["直线", "M4 20L20 4"],
  Ellipse: ["椭圆", "M3 12A9 7 0 1 0 21 12A9 7 0 1 0 3 12"],
  Seq: ["序号", "M9 3L5 21M18 3L14 21M3 9H21M2 15H20"],
};
export const actions: Record<string, string> = {
  新建: "M5 3H14L19 8V21H5ZM14 3V8H19M9 14H15M12 11V17",
  打开: "M3 19V5H10L13 8H20V10M3 19L6 11H22L19 19Z",
  保存: "M4 3H17L21 7V21H4ZM8 3V9H16V3M8 21V14H17V21",
  撤销: "M9 5L3 11L9 17M3 11H15A6 6 0 0 1 21 17",
  重做: "M15 5L21 11L15 17M21 11H9A6 6 0 0 0 3 17",
  复制: "M9 9H21V21H9ZM5 15H3V3H15V5",
  删除: "M3 6H21M9 6V3H15V6M6 6L7 21H17L18 6M10 10V17M14 10V17",
  打印: "M6 8V3H18V8M6 17H3V8H21V17H18M6 13H18V21H6ZM17 11H18",
};
export const icons: Record<string, string> = {
  勾选: "M3 12L9 18L21 5",
  警告: "M12 2L23 21H1ZM12 8V13M12 17V17.5",
  闪电: "M14 2L4 14H11L9 22L20 9H13Z",
  方向: "M3 12H21M13 4L21 12L13 20",
  加号: "M3 12H21M12 3V21",
  减号: "M3 12H21",
  星标: "M12 2L15 9L22 10L17 15L18 22L12 18L6 22L7 15L2 10L9 9Z",
  笑脸: tools.Icon[1],
};
// Store local icon artwork as an ordinary monochrome-capable image, portable across clients.
export function iconField(path: string) {
  const c = document.createElement("canvas");
  c.width = c.height = 96;
  const ctx = c.getContext("2d")!;
  ctx.fillStyle = "white";
  ctx.fillRect(0, 0, 96, 96);
  ctx.scale(4, 4);
  ctx.lineWidth = 2;
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  ctx.stroke(new Path2D(path));
  const pixels = ctx.getImageData(0, 0, 96, 96).data;
  let bytes = "";
  for (let k = 0; k < pixels.length; k += 4)
    bytes += String.fromCharCode(pixels[k]);
  return {
    picture: {
      width: 96,
      height: 96,
      gray: btoa(bytes),
      threshold: 128,
      dither: false,
      invert: false,
    },
  };
}
export function newField(
  kind: string,
  w: number,
  h: number,
  turns: number,
  extra: Obj = {},
): Obj {
  const text = kind === "Seq" ? "{seq}" : "";
  const type =
    kind === "Seq" || kind === "Date"
      ? "Text"
      : kind === "Icon"
        ? "Image"
        : kind;
  return {
    id: uuid(),
    kind: type,
    text,
    x: 0,
    y: 0,
    w,
    h,
    rotation: ((4 - turns) % 4) * 90,
    stroke_dots: 1,
    filled: false,
    ...(type === "Text" ? { font_size: 12 } : {}),
    ...(["Qr", "Barcode"].includes(type) ? { module_size: 2 } : {}),
    ...(["Text", "Qr", "Barcode"].includes(type)
      ? { center_anchor: true }
      : {}),
    ...extra,
  };
}
export function binding(f?: Obj): string | undefined {
  const name = f?.text?.match(/^\{([^{}]+)\}$/)?.[1];
  return name === "seq" ? undefined : name;
}
