use sha2::{Digest, Sha256};

/// Formats the wire client id from injected time, sequence and entropy.
pub(crate) fn client_msg_id(ts: u64, seq: u64, random: u128) -> String {
    let entropy = format!("{ts}-{seq}-{random}");

    // 3. SHA256 哈希（飞书标准算法）
    let mut hasher = Sha256::new();
    hasher.update(entropy.as_bytes());
    let hash = hasher.finalize();

    // 4. 转32位小写十六进制（取16字节 = 32个十六进制字符）
    hex::encode(&hash[..16])
}
