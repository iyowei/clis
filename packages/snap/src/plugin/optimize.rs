use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ExtendedColorType, ImageEncoder};
use serde::{Deserialize, Serialize};

use crate::export::{
    OutputFormat, encode_avif_preset, encode_fast_png, encode_standard_image, encode_webp_preset,
    has_transparent_pixels, validate_rgba_dimensions,
};
use crate::plugin::ExportOptimizePlugin;

/// 无损图像优化压缩档位 (`builtin.optimize` 插件配置, 与 `@iyowei/slim` 保持一致的数学无损保证).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LosslessLevel {
    Off,
    #[default]
    Balanced,
    Max,
}

impl LosslessLevel {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Balanced => "balanced",
            Self::Max => "max",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" => Some(Self::Off),
            "balanced" => Some(Self::Balanced),
            "max" => Some(Self::Max),
            _ => None,
        }
    }
}

/// 内置数学 100% 像素级无损压缩保存插件 (`builtin.optimize`, 快捷键 `Shift+S`).
/// 仅当当前预设或 `--plugins` 显式启用 `builtin.optimize` 时才由 `LoadedPlugins` 实例化;
/// 未激活时内核不加载该插件, 所有导出自动回退至 `crate::export::encode_standard_image`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OptimizePlugin {
    pub level: LosslessLevel,
}

impl OptimizePlugin {
    #[must_use]
    pub const fn new(level: LosslessLevel) -> Self {
        Self { level }
    }

    /// 供工具栏「无损压缩保存 (`Shift+S`)」或 `Option+点击` 显式触发时解析有效压缩档位:
    /// 若用户已启用 `builtin.optimize` 插件但默认档位设为 `Off`, 显式点击压缩动作时自动升级为 `Balanced`.
    #[must_use]
    pub const fn explicit_action_level(self) -> LosslessLevel {
        match self.level {
            LosslessLevel::Off => LosslessLevel::Balanced,
            other => other,
        }
    }

    /// 按显式触发动作 (`Shift+S` / `SaveOptimized` 按钮) 执行无损优化编码.
    pub fn encode_explicit_action(
        &self,
        width: u32,
        height: u32,
        rgba: &[u8],
        format: OutputFormat,
    ) -> Result<Vec<u8>, String> {
        encode_lossless_image(width, height, rgba, format, self.explicit_action_level())
    }

    /// 在受控线程预算下执行无损优化编码: 当 `max_threads` 为 `Some(n)` 时,
    /// 将 `oxipng`、`rayon::join` 与 `libavif` (`rayon::current_num_threads()`) 全部限定在独立有界线程池内,
    /// 避免 3~6 路并发压缩任务争抢全部 CPU 导致桌面卡顿或拖慢新快捷键唤醒.
    pub fn encode_optimized_with_threads(
        &self,
        rgba: &[u8],
        width: u32,
        height: u32,
        format: OutputFormat,
        max_threads: Option<usize>,
    ) -> Result<Vec<u8>, String> {
        run_with_optional_thread_limit(max_threads, || {
            encode_lossless_image(width, height, rgba, format, self.level)
        })
    }

    /// 按显式触发动作 (`Shift+S` / `SaveOptimized`) 在受控线程预算下执行无损优化编码.
    pub fn encode_explicit_action_with_threads(
        &self,
        rgba: &[u8],
        width: u32,
        height: u32,
        format: OutputFormat,
        max_threads: Option<usize>,
    ) -> Result<Vec<u8>, String> {
        run_with_optional_thread_limit(max_threads, || {
            encode_lossless_image(width, height, rgba, format, self.explicit_action_level())
        })
    }
}

fn cached_bounded_pool(threads: usize) -> Result<Arc<rayon::ThreadPool>, String> {
    static POOLS: OnceLock<Mutex<HashMap<usize, Arc<rayon::ThreadPool>>>> = OnceLock::new();
    let map = POOLS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = map
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(pool) = guard.get(&threads) {
        return Ok(Arc::clone(pool));
    }
    let pool = Arc::new(
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .map_err(|e| format!("failed to build bounded optimize thread pool: {e}"))?,
    );
    guard.insert(threads, Arc::clone(&pool));
    Ok(pool)
}

fn run_with_optional_thread_limit<T: Send>(
    max_threads: Option<usize>,
    work: impl FnOnce() -> Result<T, String> + Send,
) -> Result<T, String> {
    match max_threads {
        Some(raw) => {
            let n = raw.max(1);
            if n >= rayon::current_num_threads() {
                work()
            } else {
                let pool = cached_bounded_pool(n)?;
                pool.install(work)
            }
        }
        None => work(),
    }
}

impl ExportOptimizePlugin for OptimizePlugin {
    fn id(&self) -> &'static str {
        crate::config::BUILTIN_OPTIMIZE
    }

    fn level(&self) -> LosslessLevel {
        self.level
    }

    fn encode_optimized(
        &self,
        width: u32,
        height: u32,
        rgba: &[u8],
        format: OutputFormat,
    ) -> Result<Vec<u8>, String> {
        encode_lossless_image(width, height, rgba, format, self.level)
    }
}

/// 统一无损图像优化编码入口: 分发至 PNG (`oxipng`) / WebP (`libwebp` VP8L 无损) / AVIF (`libaom` Identity YUV444 无损).
pub fn encode_lossless_image(
    width: u32,
    height: u32,
    rgba: &[u8],
    format: OutputFormat,
    level: LosslessLevel,
) -> Result<Vec<u8>, String> {
    if level == LosslessLevel::Off {
        return encode_standard_image(width, height, rgba, format);
    }
    match format {
        OutputFormat::Png => encode_lossless_png(width, height, rgba, level),
        OutputFormat::Webp => encode_lossless_webp(width, height, rgba, level),
        OutputFormat::Avif => encode_lossless_avif(width, height, rgba, level),
    }
}

/// 将紧致 RGBA8 像素直接编码为数学 100% 像素级无损优化的 PNG 字节流.
/// 对非透明图开启完整无损色彩/位深/调色板归约; 对含透明裁剪像素保持标准 32-bit RGBA, 规避 `tRNS` 索引调色板在部分 IM 解码器变白/丢透明的兼容问题.
pub fn encode_lossless_png(
    width: u32,
    height: u32,
    rgba: &[u8],
    level: LosslessLevel,
) -> Result<Vec<u8>, String> {
    validate_rgba_dimensions(width, height, rgba)?;

    let has_alpha = has_transparent_pixels(rgba);
    match level {
        LosslessLevel::Off => encode_fast_png(width, height, rgba),
        LosslessLevel::Balanced => optimize_with_oxipng_preset(width, height, rgba, 2, has_alpha),
        LosslessLevel::Max => {
            let (cand_a, (cand_b, cand_c)) = rayon::join(
                || optimize_with_oxipng_preset(width, height, rgba, 6, has_alpha),
                || {
                    rayon::join(
                        || optimize_with_oxipng_preset(width, height, rgba, 2, has_alpha),
                        || encode_adaptive_best_png(width, height, rgba),
                    )
                },
            );
            let mut first_err: Option<String> = None;
            let mut best: Option<Vec<u8>> = None;
            for cand in [cand_a, cand_b, cand_c] {
                match cand {
                    Ok(bytes) => {
                        if best.as_ref().is_none_or(|b| bytes.len() < b.len()) {
                            best = Some(bytes);
                        }
                    }
                    Err(e) => {
                        if first_err.is_none() {
                            first_err = Some(e);
                        }
                    }
                }
            }
            best.ok_or_else(|| first_err.unwrap_or_else(|| "PNG optimization failed".to_string()))
        }
    }
}

/// 将紧致 RGBA8 像素编码为数学 100% 像素级无损 WebP (`VP8L`, `lossless=1, exact=1`).
pub fn encode_lossless_webp(
    width: u32,
    height: u32,
    rgba: &[u8],
    level: LosslessLevel,
) -> Result<Vec<u8>, String> {
    validate_rgba_dimensions(width, height, rgba)?;

    match level {
        LosslessLevel::Off => encode_webp_preset(width, height, rgba, 0, 25.0),
        LosslessLevel::Balanced => encode_webp_preset(width, height, rgba, 4, 75.0),
        LosslessLevel::Max => {
            let (cand_max, cand_bal) = rayon::join(
                || encode_webp_preset(width, height, rgba, 6, 100.0),
                || encode_webp_preset(width, height, rgba, 4, 75.0),
            );
            match (cand_max, cand_bal) {
                (Ok(a), Ok(b)) => Ok(if a.len() <= b.len() { a } else { b }),
                (Ok(a), Err(_)) | (Err(_), Ok(a)) => Ok(a),
                (Err(e), Err(_)) => Err(e),
            }
        }
    }
}

/// 将紧致 RGBA8 像素编码为数学 100% 像素级无损 AVIF (`YUV444` + `Identity Matrix` + `AVIF_QUALITY_LOSSLESS` + 全量程 Alpha).
pub fn encode_lossless_avif(
    width: u32,
    height: u32,
    rgba: &[u8],
    level: LosslessLevel,
) -> Result<Vec<u8>, String> {
    validate_rgba_dimensions(width, height, rgba)?;

    match level {
        LosslessLevel::Off => encode_avif_preset(width, height, rgba, 9),
        LosslessLevel::Balanced => encode_avif_preset(width, height, rgba, 6),
        LosslessLevel::Max => {
            let (cand_slow, cand_bal) = rayon::join(
                || encode_avif_preset(width, height, rgba, 3),
                || encode_avif_preset(width, height, rgba, 6),
            );
            match (cand_slow, cand_bal) {
                (Ok(a), Ok(b)) => Ok(if a.len() <= b.len() { a } else { b }),
                (Ok(a), Err(_)) | (Err(_), Ok(a)) => Ok(a),
                (Err(e), Err(_)) => Err(e),
            }
        }
    }
}

fn build_oxipng_options(preset: u8, has_alpha: bool) -> oxipng::Options {
    let mut opts = oxipng::Options::from_preset(preset);
    // 含透明像素时禁止转 Indexed+tRNS 或删透明通道, 保持真 RGBA8 兼容性; 透明区保持 [0,0,0,0] 防止涂抹溢色
    opts.bit_depth_reduction = !has_alpha;
    opts.color_type_reduction = !has_alpha;
    opts.palette_reduction = !has_alpha;
    opts.grayscale_reduction = !has_alpha;
    opts.idat_recoding = true;
    opts.optimize_alpha = false;
    opts.strip = oxipng::StripChunks::Safe;
    opts
}

fn optimize_with_oxipng_preset(
    width: u32,
    height: u32,
    rgba: &[u8],
    preset: u8,
    has_alpha: bool,
) -> Result<Vec<u8>, String> {
    let raw = oxipng::RawImage::new(
        width,
        height,
        oxipng::ColorType::RGBA,
        oxipng::BitDepth::Eight,
        rgba.to_vec(),
    )
    .map_err(|e| format!("oxipng RawImage failed: {e}"))?;
    let opts = build_oxipng_options(preset, has_alpha);
    raw.create_optimized_png(&opts)
        .map_err(|e| format!("oxipng optimization failed: {e}"))
}

fn encode_adaptive_best_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let encoder =
        PngEncoder::new_with_quality(&mut out, CompressionType::Best, FilterType::Adaptive);
    encoder
        .write_image(rgba, width, height, ExtendedColorType::Rgba8)
        .map_err(|e| format!("PNG adaptive best encode failed: {e}"))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::decode_avif_rgba_for_test;
    use crate::scene::{SelectionShape, ShapeMask};

    fn make_noisy_ui_rgba(w: u32, h: u32) -> Vec<u8> {
        let mut noisy = vec![0_u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let idx = ((y * w + x) * 4) as usize;
                let hash = (x.wrapping_mul(37) ^ y.wrapping_mul(91) ^ (x * y)) as u8;
                noisy[idx] = ((x * 255) / w) as u8 ^ (hash & 0x0f);
                noisy[idx + 1] = ((y * 255) / h) as u8 ^ ((hash >> 2) & 0x0f);
                noisy[idx + 2] = 110_u8.wrapping_add(hash & 0x1f);
                noisy[idx + 3] = 255;
            }
        }
        noisy
    }

    #[test]
    fn lossless_png_is_bit_exact_and_smaller_than_naive() {
        let (w, h) = (160_u32, 120_u32);
        let mut rgba = vec![0_u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let idx = ((y * w + x) * 4) as usize;
                let (r, g, b) = if (x / 16 + y / 16) % 2 == 0 {
                    (28, 30, 36)
                } else {
                    (10, 132, 255)
                };
                rgba[idx] = r;
                rgba[idx + 1] = g;
                rgba[idx + 2] = b;
                rgba[idx + 3] = 255;
            }
        }

        let off_bytes = encode_lossless_png(w, h, &rgba, LosslessLevel::Off).expect("off encode");
        let bal_bytes =
            encode_lossless_png(w, h, &rgba, LosslessLevel::Balanced).expect("balanced encode");
        let max_bytes = encode_lossless_png(w, h, &rgba, LosslessLevel::Max).expect("max encode");

        assert!(bal_bytes.len() <= off_bytes.len());
        assert!(max_bytes.len() <= bal_bytes.len());

        for bytes in [&bal_bytes, &max_bytes] {
            let decoded = image::load_from_memory(bytes)
                .expect("decode optimized png")
                .to_rgba8();
            assert_eq!(decoded.dimensions(), (w, h));
            assert_eq!(decoded.as_raw().as_slice(), rgba.as_slice());
        }
    }

    #[test]
    fn max_never_exceeds_balanced_on_noisy_ui_and_preserves_rgba8_for_transparent_cutout() {
        let (w, h) = (240_u32, 160_u32);
        let noisy = make_noisy_ui_rgba(w, h);

        let off = encode_lossless_png(w, h, &noisy, LosslessLevel::Off).expect("off noisy");
        let bal = encode_lossless_png(w, h, &noisy, LosslessLevel::Balanced).expect("bal noisy");
        let max = encode_lossless_png(w, h, &noisy, LosslessLevel::Max).expect("max noisy");
        assert!(bal.len() <= off.len());
        assert!(max.len() <= bal.len());
        let decoded_noisy = image::load_from_memory(&max)
            .expect("decode max noisy")
            .to_rgba8();
        assert_eq!(decoded_noisy.as_raw().as_slice(), noisy.as_slice());

        let mut cloud = noisy;
        let mask = ShapeMask::rasterize(&SelectionShape::Cloud, w, h, 2.0);
        mask.apply_to_rgba(&mut cloud);

        let cloud_bal =
            encode_lossless_png(w, h, &cloud, LosslessLevel::Balanced).expect("cloud bal");
        let cloud_max = encode_lossless_png(w, h, &cloud, LosslessLevel::Max).expect("cloud max");
        assert!(cloud_max.len() <= cloud_bal.len());
        for bytes in [&cloud_bal, &cloud_max] {
            assert!(bytes.len() > 26);
            assert_eq!(bytes[25], 6);
            let decoded = image::load_from_memory(bytes)
                .expect("decode cloud png")
                .to_rgba8();
            assert_eq!(decoded.as_raw().as_slice(), cloud.as_slice());
        }
    }

    #[test]
    fn lossless_webp_is_bit_exact_for_opaque_and_transparent_cutout() {
        let (w, h) = (160_u32, 120_u32);
        let mut cloud = make_noisy_ui_rgba(w, h);
        let opaque_bal = encode_lossless_webp(w, h, &cloud, LosslessLevel::Balanced).unwrap();
        let opaque_max = encode_lossless_webp(w, h, &cloud, LosslessLevel::Max).unwrap();
        assert!(opaque_max.len() <= opaque_bal.len());
        let dec = webp::Decoder::new(&opaque_max)
            .decode()
            .expect("decode webp");
        assert_eq!((dec.width(), dec.height()), (w, h));
        // 含 exact=1 与不透明像素: WebP 解码可能返回 RGB 3 通道或 RGBA 4 通道
        let px_bytes = dec.len() / (w * h) as usize;
        if px_bytes == 4 {
            assert_eq!(&*dec, cloud.as_slice());
        } else {
            assert_eq!(px_bytes, 3);
            for (src, dst) in cloud.as_chunks::<4>().0.iter().zip(dec.as_chunks::<3>().0) {
                assert_eq!(&src[..3], dst);
            }
        }

        let mask = ShapeMask::rasterize(&SelectionShape::Cloud, w, h, 2.0);
        mask.apply_to_rgba(&mut cloud);
        let cloud_bal = encode_lossless_webp(w, h, &cloud, LosslessLevel::Balanced).unwrap();
        let cloud_max = encode_lossless_webp(w, h, &cloud, LosslessLevel::Max).unwrap();
        assert!(cloud_max.len() <= cloud_bal.len());
        let dec_cloud = webp::Decoder::new(&cloud_max)
            .decode()
            .expect("decode alpha webp");
        assert_eq!(&*dec_cloud, cloud.as_slice());
    }

    #[test]
    fn lossless_avif_is_bit_exact_for_opaque_and_transparent_cutout() {
        let (w, h) = (128_u32, 96_u32);
        let mut cloud = make_noisy_ui_rgba(w, h);
        let bal = encode_lossless_avif(w, h, &cloud, LosslessLevel::Balanced).unwrap();
        let max = encode_lossless_avif(w, h, &cloud, LosslessLevel::Max).unwrap();
        assert!(max.len() <= bal.len());
        let (dw, dh, decoded) = decode_avif_rgba_for_test(&max);
        assert_eq!((dw, dh), (w, h));
        assert_eq!(decoded, cloud);

        let mask = ShapeMask::rasterize(&SelectionShape::Cloud, w, h, 2.0);
        mask.apply_to_rgba(&mut cloud);
        let c_bal = encode_lossless_avif(w, h, &cloud, LosslessLevel::Balanced).unwrap();
        let c_max = encode_lossless_avif(w, h, &cloud, LosslessLevel::Max).unwrap();
        assert!(c_max.len() <= c_bal.len());
        let (cw, ch, c_decoded) = decode_avif_rgba_for_test(&c_max);
        assert_eq!((cw, ch), (w, h));
        assert_eq!(c_decoded, cloud);
    }

    #[test]
    fn optimize_plugin_explicit_action_upgrades_off_and_preserves_balanced_max() {
        let off = OptimizePlugin::new(LosslessLevel::Off);
        assert_eq!(off.id(), crate::config::BUILTIN_OPTIMIZE);
        assert_eq!(off.level(), LosslessLevel::Off);
        assert_eq!(off.explicit_action_level(), LosslessLevel::Balanced);

        let bal = OptimizePlugin::new(LosslessLevel::Balanced);
        assert_eq!(bal.explicit_action_level(), LosslessLevel::Balanced);

        let max = OptimizePlugin::new(LosslessLevel::Max);
        assert_eq!(max.explicit_action_level(), LosslessLevel::Max);
    }

    #[test]
    fn optimize_plugin_bounded_threads_produces_bit_exact_png_and_avif() {
        let (w, h) = (96_u32, 64_u32);
        let rgba = make_noisy_ui_rgba(w, h);
        let plugin = OptimizePlugin::new(LosslessLevel::Balanced);

        let png = plugin
            .encode_optimized_with_threads(&rgba, w, h, OutputFormat::Png, Some(1))
            .expect("bounded png");
        let dec_png = image::load_from_memory(&png)
            .expect("decode png")
            .to_rgba8();
        assert_eq!(dec_png.as_raw().as_slice(), rgba.as_slice());

        let avif = plugin
            .encode_explicit_action_with_threads(&rgba, w, h, OutputFormat::Avif, Some(2))
            .expect("bounded avif");
        let (aw, ah, dec_avif) = decode_avif_rgba_for_test(&avif);
        assert_eq!((aw, ah), (w, h));
        assert_eq!(dec_avif, rgba);
    }

    #[test]
    fn optimize_rejects_overflowing_dimensions_without_panicking() {
        let err = encode_lossless_png(u32::MAX, 2, &[], LosslessLevel::Balanced)
            .expect_err("overflow dimensions must fail cleanly");
        assert!(!err.is_empty());
        let err_webp = encode_lossless_webp(u32::MAX, 2, &[], LosslessLevel::Balanced)
            .expect_err("overflow webp must fail cleanly");
        assert!(!err_webp.is_empty());
    }
}
