use crate::ProtocolError;

pub fn read_varint(buf: &[u8]) -> Result<(i32, usize), ProtocolError> {
    let mut num = 0i32;
    let mut shift = 0u32;
    for (i, &b) in buf.iter().enumerate().take(5) {
        num |= ((b & 0x7F) as i32) << shift;
        if b & 0x80 == 0 {
            return Ok((num, i + 1));
        }
        shift += 7;
    }
    Err(ProtocolError::VarIntTooBig)
}

pub fn write_varint(value: i32, out: &mut Vec<u8>) {
    // 按 wiki.vg 用 u32 逻辑右移，否则负数算术右移永不为 0 会死循环。
    let mut u = value as u32;
    loop {
        let mut temp = (u & 0x7F) as u8;
        u >>= 7;
        if u != 0 {
            temp |= 0x80;
        }
        out.push(temp);
        if u == 0 {
            break;
        }
    }
}

/// VarLong 读（最多 10 字节；超长/截断都拒绝，调用方不断线）。
/// 口径：wiki.vg VarLong（与 VarInt 同算法，位宽 64）。
pub fn read_varlong(buf: &[u8]) -> Result<(i64, usize), ProtocolError> {
    let mut num = 0u64;
    for (i, &b) in buf.iter().enumerate().take(10) {
        num |= ((b & 0x7F) as u64) << (7 * i as u32);
        if b & 0x80 == 0 {
            return Ok((num as i64, i + 1));
        }
    }
    Err(ProtocolError::VarIntTooBig)
}

/// VarLong 写（u64 逻辑右移；负数恒 10 字节）。
pub fn write_varlong(value: i64, out: &mut Vec<u8>) {
    let mut u = value as u64;
    loop {
        let mut temp = (u & 0x7F) as u8;
        u >>= 7;
        if u != 0 {
            temp |= 0x80;
        }
        out.push(temp);
        if u == 0 {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip() {
        for v in [0, 1, 127, 128, 255, 2147483647] {
            let mut b = Vec::new();
            write_varint(v, &mut b);
            let (r, _) = read_varint(&b).unwrap();
            assert_eq!(v, r);
        }
    }

    /// P80 VarLong（`section_blocks_update` 条目用）：与 VarInt 同算法，
    /// 位宽换成 64（最多 10 字节；负数按 u64 逻辑右移，全 10 字节）。
    #[test]
    fn varlong_roundtrip_and_negative_is_10_bytes() {
        for v in [0i64, 1, 127, 128, 37336, 573912, 4294963200, i64::MAX, -1] {
            let mut b = Vec::new();
            write_varlong(v, &mut b);
            let (r, used) = read_varlong(&b).unwrap();
            assert_eq!(used, b.len(), "varlong must consume exactly, v={v}");
            assert_eq!(v, r, "varlong roundtrip v={v}");
        }
        let mut neg = Vec::new();
        write_varlong(-1, &mut neg);
        assert_eq!(neg.len(), 10, "negative varlong must be 10 bytes");
        assert!(neg.iter().take(9).all(|&x| x == 0xFF));
        assert_eq!(neg[9], 0x01);
        // 11 字节不断续的 VarLong 必须拒绝（第 10 字节仍带 continuation 位）。
        assert!(read_varlong(&[0x80; 11]).is_err());
        assert!(read_varlong(&[]).is_err());
        assert!(read_varlong(&[0x80]).is_err());
    }
}
