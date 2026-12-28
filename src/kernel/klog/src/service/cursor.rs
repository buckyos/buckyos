use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct MetaCursor {
    pub version: u8,
    pub prefix: Option<String>,
    pub strong_read: bool,
    pub after: String,
    pub revision: u64,
}

impl MetaCursor {
    pub fn encode(&self) -> String {
        let bytes = bincode::serde::encode_to_vec(self, bincode::config::legacy())
            .expect("encode meta cursor");
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    pub fn decode(raw: &str) -> Result<Self, String> {
        if raw.is_empty()
            || raw.len() > 2048
            || !raw.len().is_multiple_of(2)
            || !raw.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err("Invalid meta cursor encoding or length".into());
        }
        let bytes = raw
            .as_bytes()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect::<Vec<_>>();
        let (cursor, used): (Self, usize) = bincode::serde::decode_from_slice(
            &bytes,
            bincode::config::legacy().with_limit::<1024>(),
        )
        .map_err(|_| "Invalid meta cursor payload")?;
        if used != bytes.len()
            || cursor.version != 1
            || cursor.after.is_empty()
            || cursor.after.len() > super::META_KEY_MAX_BYTES
            || cursor.prefix.as_ref().is_some_and(|prefix| {
                prefix.len() > super::META_KEY_MAX_BYTES || !cursor.after.starts_with(prefix)
            })
        {
            return Err("Invalid meta cursor version or key range".into());
        }
        Ok(cursor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_round_trip_and_invalid_payloads() {
        let mut cursor = MetaCursor {
            version: 1,
            prefix: Some("p/".into()),
            strong_read: true,
            after: format!("p/{}", "a".repeat(254)),
            revision: u64::MAX,
        };
        let encoded = cursor.encode();
        let decoded = MetaCursor::decode(&encoded).unwrap();
        assert_eq!(decoded.after, cursor.after);
        assert_eq!(decoded.revision, u64::MAX);
        for raw in [
            "".into(),
            "z0".into(),
            "0".into(),
            "00".repeat(1025),
            format!("{encoded}00"),
        ] {
            assert!(MetaCursor::decode(&raw).is_err());
        }
        cursor.version = 2;
        assert!(MetaCursor::decode(&cursor.encode()).is_err());
        cursor.version = 1;
        cursor.after.push('a');
        assert!(MetaCursor::decode(&cursor.encode()).is_err());
        cursor.after = "q/a".into();
        assert!(MetaCursor::decode(&cursor.encode()).is_err());
    }
}
