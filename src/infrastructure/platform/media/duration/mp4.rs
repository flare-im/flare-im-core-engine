//! MP4 / MOV / M4A（ISO-BMFF）容器时长探测。
//!
//! 只走顶层 box 找到 `moov`，再在它下面找 `mvhd`，按
//! `duration * 1000 / timescale` 换成毫秒。`mdat` 等大 box 直接 seek 跳过，
//! 整个过程只读十几个字节的头；读不出来（webm、wav、截断、垃圾）一律返回 `None`，
//! 不报错 —— 调用方拿它补时长，补不上就维持原样。

use std::io::{Read, Seek, SeekFrom};

/// 顶层 box 数量上限：正常文件只有 ftyp/free/mdat/moov/udta 这么几个，
/// 超过说明是恰好能解析成小 box 的垃圾数据，别在上面一直 seek。
const MAX_TOP_LEVEL_BOXES: usize = 64;
/// `moov` 子 box 上限（`mvhd` 按规范在最前，多轨也就几十个 `trak`）。
const MAX_MOOV_CHILDREN: usize = 256;

struct BoxHeader {
    kind: [u8; 4],
    body_start: u64,
    end: u64,
}

/// 读容器时长（毫秒）。不是可解析的 ISO-BMFF、没有 `mvhd` 或时长为 0/未知时返回 `None`。
pub fn duration_ms<R: Read + Seek>(reader: &mut R) -> Option<u64> {
    let len = reader.seek(SeekFrom::End(0)).ok()?;
    let mut pos = 0;
    for _ in 0..MAX_TOP_LEVEL_BOXES {
        let header = read_box_header(reader, pos, len)?;
        if &header.kind == b"moov" {
            return movie_header_duration_ms(reader, &header);
        }
        pos = header.end;
    }
    None
}

fn movie_header_duration_ms<R: Read + Seek>(reader: &mut R, moov: &BoxHeader) -> Option<u64> {
    let mut pos = moov.body_start;
    for _ in 0..MAX_MOOV_CHILDREN {
        let child = read_box_header(reader, pos, moov.end)?;
        if &child.kind == b"mvhd" {
            return parse_movie_header(reader, &child);
        }
        pos = child.end;
    }
    None
}

/// `mvhd` 是 full box：version(1) flags(3)，之后
/// v0 = creation(4) modification(4) timescale(4) duration(4)；
/// v1 = creation(8) modification(8) timescale(4) duration(8)。
/// 时长全 1 表示「未知」。
fn parse_movie_header<R: Read + Seek>(reader: &mut R, mvhd: &BoxHeader) -> Option<u64> {
    let available = mvhd.end - mvhd.body_start;
    reader.seek(SeekFrom::Start(mvhd.body_start)).ok()?;
    let mut version_flags = [0u8; 4];
    reader.read_exact(&mut version_flags).ok()?;
    let (timescale, duration) = match version_flags[0] {
        0 => {
            let mut fields = [0u8; 16];
            if available < 4 + fields.len() as u64 {
                return None;
            }
            reader.read_exact(&mut fields).ok()?;
            let duration = u32::from_be_bytes(fields[12..16].try_into().ok()?);
            if duration == u32::MAX {
                return None;
            }
            (
                u32::from_be_bytes(fields[8..12].try_into().ok()?),
                u64::from(duration),
            )
        }
        1 => {
            let mut fields = [0u8; 28];
            if available < 4 + fields.len() as u64 {
                return None;
            }
            reader.read_exact(&mut fields).ok()?;
            let duration = u64::from_be_bytes(fields[20..28].try_into().ok()?);
            if duration == u64::MAX {
                return None;
            }
            (
                u32::from_be_bytes(fields[16..20].try_into().ok()?),
                duration,
            )
        }
        _ => return None,
    };
    if timescale == 0 || duration == 0 {
        return None;
    }
    let millis = u128::from(duration) * 1000 / u128::from(timescale);
    u64::try_from(millis).ok().filter(|millis| *millis > 0)
}

/// 读 `start` 处的 box 头。size==1 取后面 8 字节的 largesize，size==0 表示延伸到 `limit`；
/// box 越出 `limit`（截断）或类型不是可打印 ASCII（多半不是 ISO-BMFF）时返回 `None`。
fn read_box_header<R: Read + Seek>(reader: &mut R, start: u64, limit: u64) -> Option<BoxHeader> {
    if limit.checked_sub(start)? < 8 {
        return None;
    }
    reader.seek(SeekFrom::Start(start)).ok()?;
    let mut head = [0u8; 8];
    reader.read_exact(&mut head).ok()?;
    let kind: [u8; 4] = head[4..8].try_into().ok()?;
    if !kind.iter().all(|b| b.is_ascii_graphic() || *b == b' ') {
        return None;
    }
    let (size, header_len) = match u32::from_be_bytes(head[0..4].try_into().ok()?) {
        0 => (limit - start, 8),
        1 => {
            let mut large = [0u8; 8];
            reader.read_exact(&mut large).ok()?;
            (u64::from_be_bytes(large), 16)
        }
        size => (u64::from(size), 8),
    };
    if size < header_len {
        return None;
    }
    let end = start.checked_add(size)?;
    if end > limit {
        return None;
    }
    Some(BoxHeader {
        kind,
        body_start: start + header_len,
        end,
    })
}

#[cfg(test)]
#[path = "../../../../../tests/unit/infrastructure/platform/media/duration/mp4/tests.rs"]
pub(crate) mod tests;
