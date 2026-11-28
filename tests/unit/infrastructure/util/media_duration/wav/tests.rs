use super::duration_ms;
use std::io::Cursor;

fn probe(bytes: &[u8]) -> Option<u64> {
    duration_ms(&mut Cursor::new(bytes))
}

/// `fmt ` + `data`，`data` 头里声明的大小可以和实际字节数不同。
fn wav_with_declared_data(byte_rate: u32, declared: u32, actual: usize) -> Vec<u8> {
    let mut body = b"WAVE".to_vec();
    body.extend(wav_chunk(b"fmt ", &pcm_fmt(byte_rate)));
    body.extend_from_slice(b"data");
    body.extend_from_slice(&declared.to_le_bytes());
    body.extend(vec![0; actual]);
    riff(&body)
}

#[test]
fn a_pcm_wav_gives_milliseconds() {
    // Flutter kit 语音：16kHz 单声道 pcm16 = 32000 B/s
    assert_eq!(probe(&tiny_wav(32_000, 96_000)), Some(3000));
    assert_eq!(probe(&tiny_wav(32_000, 40_000)), Some(1250));
    // 44.1kHz 立体声 16 位
    assert_eq!(probe(&tiny_wav(176_400, 352_800)), Some(2000));
}

#[test]
fn wave_format_extensible_only_needs_the_byte_rate() {
    let mut fmt = 0xFFFEu16.to_le_bytes().to_vec(); // WAVE_FORMAT_EXTENSIBLE
    fmt.extend_from_slice(&pcm_fmt(32_000)[2..]);
    fmt.extend_from_slice(&22u16.to_le_bytes()); // cbSize
    fmt.extend_from_slice(&[0; 22]); // valid bits / channel mask / sub-format GUID
    let mut body = b"WAVE".to_vec();
    body.extend(wav_chunk(b"fmt ", &fmt));
    body.extend(wav_chunk(b"data", &[0; 64_000]));
    assert_eq!(probe(&riff(&body)), Some(2000));
}

#[test]
fn odd_sized_chunks_are_followed_past_their_pad_byte() {
    let mut body = b"WAVE".to_vec();
    body.extend(wav_chunk(b"fmt ", &pcm_fmt(32_000)));
    body.extend(wav_chunk(b"LIST", b"INFOx")); // 5 字节 + 1 pad
    body.extend(wav_chunk(b"fact", &[1, 2, 3])); // 3 字节 + 1 pad
    body.extend(wav_chunk(b"data", &[0; 32_000]));
    assert_eq!(probe(&riff(&body)), Some(1000));
}

#[test]
fn a_data_size_past_the_end_uses_the_bytes_actually_there() {
    // 录音中途：头里写的是最终大小，文件里只有 2 秒
    assert_eq!(
        probe(&wav_with_declared_data(32_000, 1_000_000, 64_000)),
        Some(2000)
    );
    // 流式写入的占位大小
    assert_eq!(
        probe(&wav_with_declared_data(32_000, u32::MAX, 48_000)),
        Some(1500)
    );
}

#[test]
fn a_zero_byte_rate_or_empty_data_gives_nothing() {
    assert_eq!(probe(&tiny_wav(0, 32_000)), None);
    assert_eq!(probe(&tiny_wav(32_000, 0)), None);
}

#[test]
fn a_file_cut_before_its_fmt_or_data_gives_nothing() {
    let full = tiny_wav(32_000, 96_000);
    assert_eq!(probe(&full[..10]), None); // RIFF 头都不全
    assert_eq!(probe(&full[..20]), None); // 截在 fmt 中间
    assert_eq!(probe(&full[..36]), None); // fmt 完整、没有 data
    // fmt 太短
    let mut body = b"WAVE".to_vec();
    body.extend(wav_chunk(b"fmt ", &pcm_fmt(32_000)[..12]));
    body.extend(wav_chunk(b"data", &[0; 32_000]));
    assert_eq!(probe(&riff(&body)), None);
}

#[test]
fn anything_that_is_not_riff_wave_gives_nothing() {
    assert_eq!(probe(&[]), None);
    let mut rf64 = tiny_wav(32_000, 32_000);
    rf64[0..4].copy_from_slice(b"RF64");
    assert_eq!(probe(&rf64), None);
    let mut rifx = tiny_wav(32_000, 32_000);
    rifx[0..4].copy_from_slice(b"RIFX");
    assert_eq!(probe(&rifx), None);
    let mut avi = tiny_wav(32_000, 32_000);
    avi[8..12].copy_from_slice(b"AVI ");
    assert_eq!(probe(&avi), None);
    assert_eq!(probe(&super::super::mp4::tests::tiny_mp4(1000, 4000)), None);
    assert_eq!(probe(b"hello, this is definitely not audio"), None);
}

/// 测试用的 PCM WAV：单声道 16 位，采样率 = byte_rate / 2，`data_len` 字节静音。
pub(crate) fn tiny_wav(byte_rate: u32, data_len: u32) -> Vec<u8> {
    let mut body = b"WAVE".to_vec();
    body.extend(wav_chunk(b"fmt ", &pcm_fmt(byte_rate)));
    body.extend(wav_chunk(b"data", &vec![0; data_len as usize]));
    riff(&body)
}

fn pcm_fmt(byte_rate: u32) -> Vec<u8> {
    let mut fmt = 1u16.to_le_bytes().to_vec(); // WAVE_FORMAT_PCM
    fmt.extend_from_slice(&1u16.to_le_bytes()); // channels
    fmt.extend_from_slice(&(byte_rate / 2).to_le_bytes()); // sample_rate
    fmt.extend_from_slice(&byte_rate.to_le_bytes());
    fmt.extend_from_slice(&2u16.to_le_bytes()); // block_align
    fmt.extend_from_slice(&16u16.to_le_bytes()); // bits_per_sample
    fmt
}

fn wav_chunk(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = id.to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(body);
    if body.len() % 2 == 1 {
        out.push(0);
    }
    out
}

fn riff(body: &[u8]) -> Vec<u8> {
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(body);
    out
}
