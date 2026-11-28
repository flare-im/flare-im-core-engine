//! WAV（RIFF/WAVE）时长探测。
//!
//! `fmt ` 取 byte_rate，`data` 取块大小，按 `data_size * 1000 / byte_rate` 换成毫秒。
//! 录音中途或流式写入的文件，`data` 大小常是 0xFFFFFFFF 或还没回填准：越过文件末尾时
//! 按实际剩余字节算。`WAVE_FORMAT_EXTENSIBLE` 同样只看 byte_rate。RF64、非 RIFF、
//! 截断在 `fmt `/`data` 之前的文件一律 `None`。

use std::io::{Read, Seek, SeekFrom};

/// chunk 数量上限：正常文件就 fmt/LIST/fact/data 几个，防止在垃圾数据上一直 seek。
const MAX_CHUNKS: usize = 64;
/// 流式写入时 `data` 大小的占位值。
const UNKNOWN_DATA_SIZE: u32 = u32::MAX;

/// 读 WAV 时长（毫秒）。不是 RIFF/WAVE、缺 `fmt `/`data`、byte_rate 为 0 或没有音频数据时返回 `None`。
pub fn duration_ms<R: Read + Seek>(reader: &mut R) -> Option<u64> {
    let len = reader.seek(SeekFrom::End(0)).ok()?;
    reader.seek(SeekFrom::Start(0)).ok()?;
    let mut header = [0u8; 12];
    reader.read_exact(&mut header).ok()?;
    if &header[0..4] != b"RIFF" || &header[8..12] != b"WAVE" {
        return None;
    }

    let mut byte_rate = None;
    let mut data_size = None;
    let mut pos = header.len() as u64;
    for _ in 0..MAX_CHUNKS {
        if byte_rate.is_some() && data_size.is_some() {
            break;
        }
        if len.saturating_sub(pos) < 8 {
            break;
        }
        reader.seek(SeekFrom::Start(pos)).ok()?;
        let mut chunk = [0u8; 8];
        reader.read_exact(&mut chunk).ok()?;
        let size = u32::from_le_bytes(chunk[4..8].try_into().ok()?);
        let body = pos + 8;
        let remaining = len - body;
        match &chunk[0..4] {
            b"fmt " => {
                if size < 16 || u64::from(size) > remaining {
                    return None;
                }
                // format(2) channels(2) sample_rate(4) byte_rate(4) block_align(2) bits(2)
                let mut fmt = [0u8; 16];
                reader.read_exact(&mut fmt).ok()?;
                byte_rate = Some(u32::from_le_bytes(fmt[8..12].try_into().ok()?));
            }
            b"data" => {
                let declared = u64::from(size);
                data_size = Some(if size == UNKNOWN_DATA_SIZE || declared > remaining {
                    remaining
                } else {
                    declared
                });
            }
            _ => {}
        }
        // chunk 按偶数对齐：奇数长度后面跟一个 pad 字节。
        pos = body + u64::from(size) + u64::from(size & 1);
    }

    let byte_rate = byte_rate.filter(|rate| *rate > 0)?;
    let data_size = data_size.filter(|size| *size > 0)?;
    let millis = u128::from(data_size) * 1000 / u128::from(byte_rate);
    u64::try_from(millis).ok().filter(|millis| *millis > 0)
}

#[cfg(test)]
#[path = "../../../../../tests/unit/infrastructure/platform/media/duration/wav/tests.rs"]
pub(crate) mod tests;
