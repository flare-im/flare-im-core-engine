use super::*;
use std::collections::HashMap;

fn content(payload: &[u8]) -> ExtensionContent {
    let mut attributes = HashMap::new();
    attributes.insert("conv".to_string(), "c-1".to_string());
    ExtensionContent {
        content_type: "text/plain".to_string(),
        payload: payload.to_vec(),
        attributes,
    }
}

#[test]
fn ecdh_round_trips_content_type_and_attributes() {
    let (a_sec, a_pub) = X25519AeadCodec::generate_keypair();
    let (b_sec, b_pub) = X25519AeadCodec::generate_keypair();
    let alice = X25519AeadCodec::new(a_sec, b_pub).unwrap();
    let bob = X25519AeadCodec::new(b_sec, a_pub).unwrap();

    let original = content(b"hello");
    let sealed = alice.encode(&original).unwrap();
    // 双方从未传输过密钥，bob 用自己的私钥 + alice 的公钥就能解开
    let opened = bob.decode(&sealed).unwrap();

    assert_eq!(opened.payload, original.payload);
    // content_type 与 attributes 必须原样回来 —— 它们是被认证的头，
    // 不是可以丢掉的附属信息
    assert_eq!(opened.content_type, original.content_type);
    assert_eq!(opened.attributes, original.attributes);
}

#[test]
fn tampered_attributes_are_rejected_even_with_intact_ciphertext() {
    // 属性以明文随载荷同行（收端要先读到才知道内容类型），所以必须被认证：
    // 否则中间人不碰密文、只改属性就能让接收方按错误的类型去解读内容。
    let (a_sec, a_pub) = X25519AeadCodec::generate_keypair();
    let (b_sec, b_pub) = X25519AeadCodec::generate_keypair();
    let alice = X25519AeadCodec::new(a_sec, b_pub).unwrap();
    let bob = X25519AeadCodec::new(b_sec, a_pub).unwrap();

    let mut sealed = alice.encode(&content(b"hello")).unwrap();
    // 头部里 "c-1" 的最后一个字节改掉（密文一个 bit 都没动）
    let pos = sealed
        .windows(3)
        .position(|w| w == b"c-1")
        .expect("属性值应以明文出现在头部");
    sealed[pos + 2] = b'2';
    assert!(bob.decode(&sealed).is_err());
}

#[test]
fn ciphertext_is_not_plaintext_and_differs_per_call() {
    let (a_sec, _) = X25519AeadCodec::generate_keypair();
    let (_, b_pub) = X25519AeadCodec::generate_keypair();
    let codec = X25519AeadCodec::new(a_sec, b_pub).unwrap();
    let plain = ExtensionContent {
        content_type: "t".into(),
        payload: b"attack at dawn".to_vec(),
        attributes: Default::default(),
    };
    let c1 = codec.encode(&plain).unwrap();
    let c2 = codec.encode(&plain).unwrap();
    // 明文不得出现在密文里
    assert!(
        !c1.windows(14).any(|w| w == b"attack at dawn"),
        "明文泄漏在密文中"
    );
    // 随机 nonce ⇒ 同样的明文两次加密结果不同，否则可做重放/关联分析
    assert_ne!(c1, c2);
}

#[test]
fn wrong_key_fails_to_decrypt() {
    let (a_sec, _) = X25519AeadCodec::generate_keypair();
    let (_, b_pub) = X25519AeadCodec::generate_keypair();
    let (c_sec, _) = X25519AeadCodec::generate_keypair();
    let (_, d_pub) = X25519AeadCodec::generate_keypair();
    let alice = X25519AeadCodec::new(a_sec, b_pub).unwrap();
    let stranger = X25519AeadCodec::new(c_sec, d_pub).unwrap();
    let plain = ExtensionContent {
        content_type: "t".into(),
        payload: b"secret".to_vec(),
        attributes: Default::default(),
    };
    let sealed = alice.encode(&plain).unwrap();
    assert!(stranger.decode(&sealed).is_err());
}

#[test]
fn tampered_ciphertext_is_rejected() {
    let (a_sec, _) = X25519AeadCodec::generate_keypair();
    let (_, b_pub) = X25519AeadCodec::generate_keypair();
    let codec = X25519AeadCodec::new(a_sec, b_pub).unwrap();
    let plain = ExtensionContent {
        content_type: "t".into(),
        payload: b"transfer 100".to_vec(),
        attributes: Default::default(),
    };
    let mut sealed = codec.encode(&plain).unwrap();
    let last = sealed.len() - 1;
    sealed[last] ^= 0x01; // 翻一个 bit
    // AEAD 的意义就在这里：篡改必须被发现，而不是解出一段乱码
    assert!(codec.decode(&sealed).is_err());
}

#[test]
fn truncated_payload_is_rejected() {
    let (a_sec, _) = X25519AeadCodec::generate_keypair();
    let (_, b_pub) = X25519AeadCodec::generate_keypair();
    let codec = X25519AeadCodec::new(a_sec, b_pub).unwrap();
    assert!(codec.decode(&[0u8; 8]).is_err());
}
