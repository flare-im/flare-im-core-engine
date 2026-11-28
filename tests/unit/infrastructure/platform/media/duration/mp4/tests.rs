use super::duration_ms;
use std::io::{Cursor, Read, Seek, SeekFrom};

fn mvhd_v1(timescale: u32, duration: u64) -> Vec<u8> {
    let mut body = vec![1, 0, 0, 0];
    body.extend_from_slice(&[0; 16]);
    body.extend_from_slice(&timescale.to_be_bytes());
    body.extend_from_slice(&duration.to_be_bytes());
    body.extend_from_slice(&[0; 80]);
    mp4_box(b"mvhd", &body)
}

fn probe(bytes: &[u8]) -> Option<u64> {
    duration_ms(&mut Cursor::new(bytes))
}

/// 记下实际读了多少字节，用来证明 `mdat` 是跳过去的而不是读过去的。
struct CountingReader<R> {
    inner: R,
    read: usize,
}

impl<R: Read> Read for CountingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.read += n;
        Ok(n)
    }
}

impl<R: Seek> Seek for CountingReader<R> {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(pos)
    }
}

#[test]
fn version_0_movie_header_gives_milliseconds() {
    assert_eq!(probe(&tiny_mp4(1000, 4000)), Some(4000));
    // 常见的 600 / 90000 时基
    assert_eq!(probe(&tiny_mp4(600, 2400)), Some(4000));
    assert_eq!(probe(&tiny_mp4(90_000, 373_500)), Some(4150));
}

#[test]
fn version_1_movie_header_gives_milliseconds() {
    let mut bytes = mp4_box(b"ftyp", b"qt  \0\0\0\0qt  ");
    bytes.extend(mp4_box(b"moov", &mvhd_v1(90_000, 360_000)));
    assert_eq!(probe(&bytes), Some(4000));

    // 64 位时长：10 小时，44.1kHz 时基
    let mut long = mp4_box(b"ftyp", b"M4A \0\0\0\0M4A ");
    long.extend(mp4_box(b"moov", &mvhd_v1(44_100, 44_100 * 36_000)));
    assert_eq!(probe(&long), Some(36_000_000));
}

#[test]
fn moov_after_a_large_mdat_is_found_without_reading_the_media() {
    let mut bytes = mp4_box(b"ftyp", b"isom\0\0\x02\0isom");
    bytes.extend(mp4_box(b"mdat", &vec![0xAB; 1 << 20]));
    bytes.extend(mp4_box(b"moov", &mvhd_v1(1000, 4000)));
    let mut reader = CountingReader {
        inner: Cursor::new(bytes),
        read: 0,
    };
    assert_eq!(duration_ms(&mut reader), Some(4000));
    assert!(
        reader.read < 256,
        "should seek past mdat, but read {} bytes",
        reader.read
    );
}

#[test]
fn a_64_bit_box_size_is_followed() {
    let payload = [0u8; 40];
    let mut bytes = mp4_box(b"ftyp", b"isom\0\0\x02\0isom");
    bytes.extend_from_slice(&1u32.to_be_bytes());
    bytes.extend_from_slice(b"mdat");
    bytes.extend_from_slice(&((16 + payload.len()) as u64).to_be_bytes());
    bytes.extend_from_slice(&payload);
    bytes.extend(mp4_box(b"moov", &mvhd_v1(1000, 4000)));
    assert_eq!(probe(&bytes), Some(4000));
}

#[test]
fn a_zero_size_moov_runs_to_the_end_of_the_file() {
    let mut bytes = mp4_box(b"ftyp", b"isom\0\0\x02\0isom");
    bytes.extend(mp4_box(b"mdat", &[0; 32]));
    let moov_at = bytes.len();
    bytes.extend(mp4_box(b"moov", &mvhd_v1(1000, 4000)));
    bytes[moov_at..moov_at + 4].copy_from_slice(&0u32.to_be_bytes());
    assert_eq!(probe(&bytes), Some(4000));
}

#[test]
fn mvhd_is_found_behind_other_moov_children() {
    let mut moov = mp4_box(b"iods", &[0; 16]);
    moov.extend(mvhd_v1(1000, 1500));
    let mut bytes = mp4_box(b"ftyp", b"isom\0\0\x02\0isom");
    bytes.extend(mp4_box(b"moov", &moov));
    assert_eq!(probe(&bytes), Some(1500));
}

#[test]
fn anything_that_is_not_a_parsable_mp4_gives_nothing() {
    // 空文件、太短
    assert_eq!(probe(&[]), None);
    assert_eq!(probe(&[0, 0, 0]), None);
    // webm（EBML 头）
    assert_eq!(
        probe(&[
            0x1A, 0x45, 0xDF, 0xA3, 0x9F, 0x42, 0x86, 0x81, 0x01, 0x42, 0xF7, 0x81, 0x01
        ]),
        None
    );
    // wav
    let mut wav = b"RIFF".to_vec();
    wav.extend_from_slice(&36u32.to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&[0; 40]);
    assert_eq!(probe(&wav), None);
    // 文本垃圾
    assert_eq!(probe(b"hello, this is definitely not a video file"), None);
    // 没有 moov
    assert_eq!(probe(&mp4_box(b"ftyp", b"isom\0\0\x02\0isom")), None);
    // box 声明的长度小于头长度
    let mut bad = 4u32.to_be_bytes().to_vec();
    bad.extend_from_slice(b"ftyp");
    assert_eq!(probe(&bad), None);
}

#[test]
fn a_truncated_file_gives_nothing() {
    let full = tiny_mp4(1000, 4000);
    // 截在 moov 中间
    assert_eq!(probe(&full[..40]), None);
    // mdat 在前、声明的长度超过实际文件（录制中断）
    let mut cut = mp4_box(b"ftyp", b"isom\0\0\x02\0isom");
    cut.extend(mp4_box(b"mdat", &[0; 64]));
    cut.truncate(cut.len() - 10);
    assert_eq!(probe(&cut), None);
}

#[test]
fn zero_unknown_or_unscaled_durations_give_nothing() {
    assert_eq!(probe(&tiny_mp4(1000, 0)), None);
    assert_eq!(probe(&tiny_mp4(0, 4000)), None);
    assert_eq!(probe(&tiny_mp4(1000, u32::MAX)), None);
    let mut v1_unknown = mp4_box(b"ftyp", b"isom\0\0\x02\0isom");
    v1_unknown.extend(mp4_box(b"moov", &mvhd_v1(1000, u64::MAX)));
    assert_eq!(probe(&v1_unknown), None);
    // 未知 version
    let mut v2 = mp4_box(b"ftyp", b"isom\0\0\x02\0isom");
    let mut body = vec![2, 0, 0, 0];
    body.extend_from_slice(&[0; 40]);
    v2.extend(mp4_box(b"moov", &mp4_box(b"mvhd", &body)));
    assert_eq!(probe(&v2), None);
    // mvhd 被截短（声明长度够不到 duration 字段）
    let mut short = mp4_box(b"ftyp", b"isom\0\0\x02\0isom");
    short.extend(mp4_box(
        b"moov",
        &mp4_box(b"mvhd", &[0, 0, 0, 0, 0, 0, 0, 0]),
    ));
    assert_eq!(probe(&short), None);
}

/// 测试用的极简 MP4：`ftyp` + `moov{mvhd v0}` + 一段 `mdat`。
pub(crate) fn tiny_mp4(timescale: u32, duration: u32) -> Vec<u8> {
    let mut mvhd = vec![0, 0, 0, 0];
    mvhd.extend_from_slice(&[0; 8]);
    mvhd.extend_from_slice(&timescale.to_be_bytes());
    mvhd.extend_from_slice(&duration.to_be_bytes());
    mvhd.extend_from_slice(&[0; 80]);
    let mut out = mp4_box(b"ftyp", b"isom\0\0\x02\0isomiso2mp41");
    out.extend(mp4_box(b"moov", &mp4_box(b"mvhd", &mvhd)));
    out.extend(mp4_box(b"mdat", &[0; 64]));
    out
}

fn mp4_box(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(body);
    out
}
