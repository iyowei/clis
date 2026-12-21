use std::collections::BTreeMap;
use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};

use flate2::read::DeflateDecoder;
use rayon::prelude::*;

/// Default hard cap on compressed 3MF archive size (512 MiB).
pub const HARD_MAX_COMPRESSED_BYTES: usize = 512 * 1024 * 1024;
/// Default hard cap on total uncompressed archive size (512 MiB).
pub const HARD_MAX_UNCOMPRESSED_BYTES: u64 = 512 * 1024 * 1024;
/// Suspicious compression ratio guard when a single entry inflates past 16 MiB.
pub const MAX_SUSPICIOUS_RATIO: f64 = 250.0;
pub const RATIO_CHECK_MIN_UNCOMPRESSED: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct ZipReadLimits {
    pub max_compressed_bytes: usize,
    pub max_uncompressed_bytes: u64,
    pub max_entries: usize,
}

impl Default for ZipReadLimits {
    fn default() -> Self {
        Self {
            max_compressed_bytes: HARD_MAX_COMPRESSED_BYTES,
            max_uncompressed_bytes: HARD_MAX_UNCOMPRESSED_BYTES,
            max_entries: 65_535,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ZipEntryMeta {
    pub name: String,
    pub method: u16,
    pub crc32: u32,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
    pub local_header_offset: u64,
}

#[derive(Debug, Clone)]
pub enum ZipError {
    TooLarge(String),
    BadZip(String),
    UnsafePath(String),
    UnsupportedMethod {
        name: String,
        method: u16,
    },
    CrcMismatch {
        name: String,
        expected: u32,
        actual: u32,
    },
    ZipBomb(String),
    DecompressFailed {
        name: String,
        detail: String,
    },
    MissingEntry(String),
}

impl std::fmt::Display for ZipError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLarge(m) => write!(f, "{m}"),
            Self::BadZip(m) => write!(f, "ZIP 归档损坏: {m}"),
            Self::UnsafePath(p) => write!(f, "ZIP 归档含非法路径穿越成员: {p:?}"),
            Self::UnsupportedMethod { name, method } => {
                write!(f, "ZIP 成员 {name:?} 使用不支持的压缩方法 {method}")
            }
            Self::CrcMismatch {
                name,
                expected,
                actual,
            } => write!(
                f,
                "ZIP CRC 校验失败: 损坏成员 {name:?} (expected={expected:#010x}, actual={actual:#010x})"
            ),
            Self::ZipBomb(m) => write!(f, "ZIP Bomb 安全拦截: {m}"),
            Self::DecompressFailed { name, detail } => {
                write!(f, "ZIP 成员 {name:?} 解压失败: {detail}")
            }
            Self::MissingEntry(name) => write!(f, "ZIP 缺少成员: {name}"),
        }
    }
}

impl std::error::Error for ZipError {}

#[derive(Debug, Clone)]
pub struct ZipArchive {
    raw: Vec<u8>,
    entries: BTreeMap<String, ZipEntryMeta>,
    total_declared_uncompressed: u64,
}

#[inline]
fn read_u16_le(buf: &[u8], off: usize) -> Option<u16> {
    let slice = buf.get(off..off + 2)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

#[inline]
fn read_u32_le(buf: &[u8], off: usize) -> Option<u32> {
    let slice = buf.get(off..off + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

#[inline]
fn read_u64_le(buf: &[u8], off: usize) -> Option<u64> {
    let slice = buf.get(off..off + 8)?;
    Some(u64::from_le_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}

fn validate_entry_path(name: &str) -> Result<(), ZipError> {
    if name.is_empty() || name.contains('\0') {
        return Err(ZipError::UnsafePath(name.to_string()));
    }
    if name.starts_with('/') || name.starts_with('\\') {
        return Err(ZipError::UnsafePath(name.to_string()));
    }
    // Reject Windows drive-letter prefixes like C:\foo
    let bytes = name.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(ZipError::UnsafePath(name.to_string()));
    }
    for seg in name.split(['/', '\\']) {
        if seg == ".." {
            return Err(ZipError::UnsafePath(name.to_string()));
        }
    }
    Ok(())
}

fn find_eocd(data: &[u8]) -> Option<usize> {
    if data.len() < 22 {
        return None;
    }
    let min_pos = data.len().saturating_sub(22 + 65_535);
    let mut pos = data.len() - 22;
    loop {
        if read_u32_le(data, pos) == Some(0x0605_4b50) {
            let comment_len = read_u16_le(data, pos + 20)? as usize;
            if pos + 22 + comment_len == data.len() {
                return Some(pos);
            }
        }
        if pos == min_pos {
            break;
        }
        pos -= 1;
    }
    None
}

fn parse_zip64_extra(
    extra: &[u8],
    need_uncomp: bool,
    need_comp: bool,
    need_lho: bool,
) -> (Option<u64>, Option<u64>, Option<u64>) {
    let mut i = 0usize;
    while i + 4 <= extra.len() {
        let tag = u16::from_le_bytes([extra[i], extra[i + 1]]);
        let sz = u16::from_le_bytes([extra[i + 2], extra[i + 3]]) as usize;
        i += 4;
        if i + sz > extra.len() {
            break;
        }
        if tag == 0x0001 {
            let field = &extra[i..i + sz];
            let mut off = 0usize;
            let uncomp = if need_uncomp && off + 8 <= field.len() {
                let v = read_u64_le(field, off);
                off += 8;
                v
            } else {
                None
            };
            let comp = if need_comp && off + 8 <= field.len() {
                let v = read_u64_le(field, off);
                off += 8;
                v
            } else {
                None
            };
            let lho = if need_lho && off + 8 <= field.len() {
                read_u64_le(field, off)
            } else {
                None
            };
            return (uncomp, comp, lho);
        }
        i += sz;
    }
    (None, None, None)
}

impl ZipArchive {
    pub fn from_bytes(raw: Vec<u8>, limits: &ZipReadLimits) -> Result<Self, ZipError> {
        if raw.len() > limits.max_compressed_bytes {
            return Err(ZipError::TooLarge(format!(
                "ZIP 压缩体积 {} B 超出上限 {} B",
                raw.len(),
                limits.max_compressed_bytes
            )));
        }
        let eocd_pos = find_eocd(&raw)
            .ok_or_else(|| ZipError::BadZip("找不到合法 EOCD (End of Central Directory)".into()))?;

        let mut total_entries = read_u16_le(&raw, eocd_pos + 10)
            .ok_or_else(|| ZipError::BadZip("EOCD 截断".into()))?
            as u64;
        let mut cd_size = read_u32_le(&raw, eocd_pos + 12)
            .ok_or_else(|| ZipError::BadZip("EOCD 截断".into()))? as u64;
        let mut cd_offset = read_u32_le(&raw, eocd_pos + 16)
            .ok_or_else(|| ZipError::BadZip("EOCD 截断".into()))?
            as u64;

        // Handle ZIP64 EOCD locator if present immediately before EOCD
        if eocd_pos >= 20 && read_u32_le(&raw, eocd_pos - 20) == Some(0x0706_4b50) {
            let z64_off = read_u64_le(&raw, eocd_pos - 12)
                .ok_or_else(|| ZipError::BadZip("ZIP64 locator 截断".into()))?
                as usize;
            if read_u32_le(&raw, z64_off) == Some(0x0606_4b50) {
                if total_entries == 0xFFFF {
                    total_entries = read_u64_le(&raw, z64_off + 32)
                        .ok_or_else(|| ZipError::BadZip("ZIP64 EOCD 截断".into()))?;
                }
                if cd_size == 0xFFFF_FFFF {
                    cd_size = read_u64_le(&raw, z64_off + 40)
                        .ok_or_else(|| ZipError::BadZip("ZIP64 EOCD 截断".into()))?;
                }
                if cd_offset == 0xFFFF_FFFF {
                    cd_offset = read_u64_le(&raw, z64_off + 48)
                        .ok_or_else(|| ZipError::BadZip("ZIP64 EOCD 截断".into()))?;
                }
            }
        }

        if total_entries as usize > limits.max_entries {
            return Err(ZipError::ZipBomb(format!(
                "ZIP 成员数量 {total_entries} 超出上限 {}",
                limits.max_entries
            )));
        }

        let cd_start =
            usize::try_from(cd_offset).map_err(|_| ZipError::BadZip("中央目录偏移溢出".into()))?;
        let cd_len =
            usize::try_from(cd_size).map_err(|_| ZipError::BadZip("中央目录长度溢出".into()))?;
        let cd_end = cd_start
            .checked_add(cd_len)
            .ok_or_else(|| ZipError::BadZip("中央目录范围溢出".into()))?;
        if cd_end > raw.len() {
            return Err(ZipError::BadZip("中央目录越出文件末尾".into()));
        }

        let mut entries = BTreeMap::new();
        let mut cursor = cd_start;
        let mut total_uncomp: u64 = 0;

        for _ in 0..total_entries {
            if cursor + 46 > cd_end {
                return Err(ZipError::BadZip("中央目录条目截断".into()));
            }
            if read_u32_le(&raw, cursor) != Some(0x0201_4b50) {
                return Err(ZipError::BadZip("中央目录签名不匹配".into()));
            }
            let method = read_u16_le(&raw, cursor + 10).unwrap_or(0);
            let crc32 = read_u32_le(&raw, cursor + 16).unwrap_or(0);
            let comp32 = read_u32_le(&raw, cursor + 20).unwrap_or(0);
            let uncomp32 = read_u32_le(&raw, cursor + 24).unwrap_or(0);
            let name_len = read_u16_le(&raw, cursor + 28).unwrap_or(0) as usize;
            let extra_len = read_u16_le(&raw, cursor + 30).unwrap_or(0) as usize;
            let comment_len = read_u16_le(&raw, cursor + 32).unwrap_or(0) as usize;
            let lho32 = read_u32_le(&raw, cursor + 42).unwrap_or(0);

            let name_start = cursor + 46;
            let name_end = name_start + name_len;
            let extra_end = name_end + extra_len;
            let next_cursor = extra_end + comment_len;
            if next_cursor > cd_end {
                return Err(ZipError::BadZip("中央目录变长字段越界".into()));
            }
            let name = String::from_utf8(raw[name_start..name_end].to_vec())
                .map_err(|_| ZipError::BadZip("ZIP 成员名非合法 UTF-8".into()))?;
            validate_entry_path(&name)?;

            let mut compressed_size = u64::from(comp32);
            let mut uncompressed_size = u64::from(uncomp32);
            let mut local_header_offset = u64::from(lho32);

            if comp32 == 0xFFFF_FFFF || uncomp32 == 0xFFFF_FFFF || lho32 == 0xFFFF_FFFF {
                let (u64_opt, c64_opt, l64_opt) = parse_zip64_extra(
                    &raw[name_end..extra_end],
                    uncomp32 == 0xFFFF_FFFF,
                    comp32 == 0xFFFF_FFFF,
                    lho32 == 0xFFFF_FFFF,
                );
                if let Some(v) = u64_opt {
                    uncompressed_size = v;
                }
                if let Some(v) = c64_opt {
                    compressed_size = v;
                }
                if let Some(v) = l64_opt {
                    local_header_offset = v;
                }
            }

            total_uncomp = total_uncomp.saturating_add(uncompressed_size);
            entries.insert(
                name.clone(),
                ZipEntryMeta {
                    name,
                    method,
                    crc32,
                    compressed_size,
                    uncompressed_size,
                    local_header_offset,
                },
            );
            cursor = next_cursor;
        }

        Ok(Self {
            raw,
            entries,
            total_declared_uncompressed: total_uncomp,
        })
    }

    pub fn compressed_bytes(&self) -> usize {
        self.raw.len()
    }

    pub fn declared_uncompressed_bytes(&self) -> u64 {
        self.total_declared_uncompressed
    }

    pub fn entries(&self) -> &BTreeMap<String, ZipEntryMeta> {
        &self.entries
    }

    pub fn contains(&self, name: &str) -> bool {
        self.entries.contains_key(name)
    }

    pub fn entry_names(&self) -> Vec<&str> {
        self.entries.keys().map(String::as_str).collect()
    }

    pub fn read_entry(&self, name: &str, max_bytes: u64) -> Result<Vec<u8>, ZipError> {
        let meta = self
            .entries
            .get(name)
            .ok_or_else(|| ZipError::MissingEntry(name.to_string()))?;
        let lho = usize::try_from(meta.local_header_offset)
            .map_err(|_| ZipError::BadZip(format!("成员 {name:?} 本地头偏移溢出")))?;
        if lho + 30 > self.raw.len() || read_u32_le(&self.raw, lho) != Some(0x0403_4b50) {
            return Err(ZipError::BadZip(format!("成员 {name:?} 本地文件头损坏")));
        }
        let local_name_len = read_u16_le(&self.raw, lho + 26).unwrap_or(0) as usize;
        let local_extra_len = read_u16_le(&self.raw, lho + 28).unwrap_or(0) as usize;
        let data_start = lho
            .checked_add(30)
            .and_then(|v| v.checked_add(local_name_len))
            .and_then(|v| v.checked_add(local_extra_len))
            .ok_or_else(|| ZipError::BadZip(format!("成员 {name:?} 数据偏移溢出")))?;
        let comp_len = usize::try_from(meta.compressed_size)
            .map_err(|_| ZipError::BadZip(format!("成员 {name:?} 压缩长度溢出")))?;
        let data_end = data_start
            .checked_add(comp_len)
            .ok_or_else(|| ZipError::BadZip(format!("成员 {name:?} 数据长度溢出")))?;
        if data_end > self.raw.len() {
            return Err(ZipError::BadZip(format!("成员 {name:?} 压缩数据截断")));
        }
        let compressed = &self.raw[data_start..data_end];

        if meta.uncompressed_size > max_bytes {
            return Err(ZipError::ZipBomb(format!(
                "成员 {name:?} 声明解压大小 {} B 超过上限 {} B",
                meta.uncompressed_size, max_bytes
            )));
        }

        let out = match meta.method {
            0 => {
                if compressed.len() as u64 > max_bytes {
                    return Err(ZipError::ZipBomb(format!(
                        "成员 {name:?} 体积超过上限 {max_bytes} B"
                    )));
                }
                compressed.to_vec()
            }
            8 => {
                let cap = usize::try_from(meta.uncompressed_size.min(max_bytes)).unwrap_or(0);
                let mut buf = Vec::with_capacity(cap.min(32 * 1024 * 1024));
                let mut dec = DeflateDecoder::new(compressed).take(max_bytes.saturating_add(1));
                dec.read_to_end(&mut buf)
                    .map_err(|e| ZipError::DecompressFailed {
                        name: name.to_string(),
                        detail: e.to_string(),
                    })?;
                if (buf.len() as u64) > max_bytes {
                    return Err(ZipError::ZipBomb(format!(
                        "成员 {name:?} 实际解压超过上限 {max_bytes} B"
                    )));
                }
                let actual_len = buf.len() as u64;
                if actual_len >= RATIO_CHECK_MIN_UNCOMPRESSED {
                    let ratio = actual_len as f64 / (comp_len.max(1) as f64);
                    if ratio > MAX_SUSPICIOUS_RATIO {
                        return Err(ZipError::ZipBomb(format!(
                            "成员 {name:?} 压缩比 {ratio:.1}x 超过防炸弹阈值 {MAX_SUSPICIOUS_RATIO:.0}x"
                        )));
                    }
                }
                buf
            }
            other => {
                return Err(ZipError::UnsupportedMethod {
                    name: name.to_string(),
                    method: other,
                });
            }
        };

        let actual_crc = crc32fast::hash(&out);
        if actual_crc != meta.crc32 {
            return Err(ZipError::CrcMismatch {
                name: name.to_string(),
                expected: meta.crc32,
                actual: actual_crc,
            });
        }
        Ok(out)
    }

    /// Read and CRC-verify all entries in deterministic sorted order while enforcing a cumulative
    /// decompressed byte ceiling across the entire archive.
    pub fn read_all_checked(
        &self,
        max_total_bytes: u64,
    ) -> Result<BTreeMap<String, Vec<u8>>, ZipError> {
        let mut out = BTreeMap::new();
        let mut running_total: u64 = 0;
        for name in self.entries.keys() {
            let remaining = max_total_bytes.saturating_sub(running_total);
            let data = self.read_entry(name, remaining)?;
            running_total = running_total.saturating_add(data.len() as u64);
            if running_total > max_total_bytes {
                return Err(ZipError::ZipBomb(format!(
                    "归档累计解压体积 {running_total} B 超出上限 {max_total_bytes} B"
                )));
            }
            out.insert(name.clone(), data);
        }
        Ok(out)
    }

    /// Parallel bounded decompression + CRC-32 verification across all entries, returning results
    /// in deterministic sorted member-name order (100% identical across `-j 1` and `-j 0`).
    pub fn read_all_parallel(&self, hard_cap: u64) -> Vec<(String, Result<Vec<u8>, ZipError>)> {
        let names: Vec<String> = self.entries.keys().cloned().collect();
        if self.total_declared_uncompressed > hard_cap || names.len() <= 2 {
            let mut actual_uncomp: u64 = 0;
            let mut out = Vec::with_capacity(names.len());
            for name in names {
                let remaining = hard_cap.saturating_sub(actual_uncomp);
                let res = self.read_entry(&name, remaining);
                if let Ok(ref b) = res {
                    actual_uncomp = actual_uncomp.saturating_add(b.len() as u64);
                }
                out.push((name, res));
            }
            return out;
        }

        let atomic_total = AtomicU64::new(0);
        let raw_results: Vec<(String, Result<Vec<u8>, ZipError>)> = names
            .into_par_iter()
            .map(|name| {
                let cur = atomic_total.load(Ordering::Relaxed);
                let budget = hard_cap.saturating_sub(cur);
                let res = self.read_entry(&name, budget);
                if let Ok(ref b) = res {
                    atomic_total.fetch_add(b.len() as u64, Ordering::Relaxed);
                }
                (name, res)
            })
            .collect();

        // Deterministic cumulative check in sorted member order (guards against lying headers).
        let mut actual_uncomp: u64 = 0;
        let mut out = Vec::with_capacity(raw_results.len());
        for (name, res) in raw_results {
            match res {
                Ok(bytes) => {
                    let remaining = hard_cap.saturating_sub(actual_uncomp);
                    if (bytes.len() as u64) > remaining {
                        out.push((
                            name.clone(),
                            Err(ZipError::ZipBomb(format!(
                                "成员 {name:?} 实际解压超过上限 {remaining} B"
                            ))),
                        ));
                    } else {
                        actual_uncomp = actual_uncomp.saturating_add(bytes.len() as u64);
                        out.push((name, Ok(bytes)));
                    }
                }
                Err(e) => out.push((name, Err(e))),
            }
        }
        out
    }
}
