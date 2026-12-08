# @iyowei/watermark

> 基于 libvips ([sharp](https://sharp.pixelplumbing.com/)) 的可编程图片水印 API: 在单条流式管线内完成解码、缩放、透明度、裁切与合成。运行时 Bun 优先, 其次 Node.js LTS。

[English](https://github.com/iyowei/clis/blob/main/packages/watermark/README.md) · [命令行 (`@iyowei/watermark-cli`)](https://github.com/iyowei/clis/tree/main/packages/watermark-cli)

## 安装

> **发布状态**: 当前为 `0.1.0` (仓内工作区包, `private: true`, 待首发 npm), 在仓库克隆内经工作区引用。

需要 Bun 或 Node.js >= 22.18.0, 唯一运行期依赖是 `sharp` (预编译二进制, 无需本机编译器)。

```shell
bun add @iyowei/watermark
npm install @iyowei/watermark
```

## 使用

```ts
import { watermark } from '@iyowei/watermark';

const result = await watermark('./mark.png', './paper.png', {
  gap: 10,
  mark: { position: 'center', scale: 0.2, opacity: 0.8 },
  output: { path: './out', filename: 'result.webp', quality: 90 },
});

console.log(result.output, result.placement);
```

纯内存模式, 字节进字节出:

```ts
import { watermarkToBuffer } from '@iyowei/watermark';

const { data, format } = await watermarkToBuffer(markBytes, paperBytes, {
  mark: { position: { x: 12, y: 12 } },
  output: { filename: 'x.jpg', quality: 85 },
});
```

## API

- `watermark(mark, paper, options?)` → `Promise<WatermarkResult>`: 合成并原子写入文件 (临时文件加 rename, 目标可以就是画布本身)。
- `watermarkToBuffer(mark, paper, options?)` → `Promise<WatermarkBufferResult>`: 合成并返回编码后的字节。
- `mark` / `paper`: 本地路径、`http(s)` URL 字符串、`URL` 或 `Uint8Array`。
- `options.gap`: 四角位置的留边像素 (默认 `8`)。
- `options.mark.opacity` (`0 ~ 1`, 默认 `1`)、`options.mark.scale` (`> 0`, 默认 `1`)、`options.mark.position` (`center`、`top-left` / `left-top`、`top-right` / `right-top`、`bottom-left` / `left-bottom`、`bottom-right` / `right-bottom` (默认) 或 `{ x, y }`)。
- `options.output.path` (默认 `process.cwd()`, 缺失时自动创建)、`options.output.filename` (后缀决定格式: `png` / `jpg` / `webp` / `avif` / `tiff` / `gif` / `bmp`; 默认 `output` 加画布后缀)、`options.output.quality` (`1 ~ 100`, 默认 `92`)。
- `options.locale` (默认 `zh`, 可选 `en`) 控制错误文案语言, `options.signal` (`AbortSignal`), `options.fetchTimeoutMs` (默认 `30000`)、`options.allowRemote` (默认 `true`; 服务端处理不可信输入时设为 `false`, 远程取数会跟随重定向且不做内网地址过滤, 请自行取数后传字节)。
- `output.filename` 不能含路径分隔符; 写入时继承已有文件的权限位, 并对符号链接写穿。
- 返回值: `{ ok, format, width, height, bytes, placement: { x, y, width, height, visible }, elapsedMs }`, 另含 `output` (文件) 或 `data` (字节)。
- 错误一律为带稳定 `code` 的 `WatermarkError`: `INVALID_ARGUMENT`、`INPUT_NOT_FOUND`、`INPUT_READ_FAILED`、`INPUT_TOO_LARGE`、`FETCH_FAILED`、`UNSUPPORTED_FORMAT`、`DECODE_FAILED`、`ENCODE_FAILED`、`WRITE_FAILED`、`CANCELLED` (`isWatermarkError()` 用于收窄未知值)。
- 供自定义布局的纯函数: `normalizeOptions`、`normalizePosition`、`scaledSize`、`resolveOrigin`、`clipToPaper`、`planPlacement`; BMP 编解码: `decodeBmp` / `encodeBmp` / `isBmp`。

## 设计说明

- **引擎**: 经 `sharp` 使用 libvips, 是 Bun 与 Node.js 上解码 / 重采样 / 编码最快的方案 (24 MP 照片约 0.23 s、峰值内存约 0.4 GiB); `Bun.Image` 目前没有合成能力, 暂无法替代。
- **单条惰性管线**: 只物化缩放后水印的可见部分 (缩放 → 裁切 → 透明度 → 原始像素) 再并入画布流, 内存随画布而非超大水印增长。
- **alpha 正确**: 重采样在预乘空间进行, 透明度只乘 alpha 通道, 合成为直通 alpha 的 source-over; 已与独立参考混合器逐像素对拍。
- **方向与色彩**: 两张图都应用 EXIF 方向; CMYK / 灰度 / 调色板 / 16 位输入在混合前统一到 sRGB; 不透明画布保持不透明 (输出 RGB), 透明画布输出 JPEG 时铺白底。
- **BMP**: libvips 没有 BMP 编解码, 因此内置一个零依赖的小型编解码 (1 / 4 / 8 / 16 / 24 / 32 位、位域、自顶向下; 不支持 RLE) 以覆盖 sharp 不支持的这一常见格式。
- **SVG** 水印由 librsvg 栅格化, 并禁用外部资源加载。

## 许可

MIT © iTonyYo
