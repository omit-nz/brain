//! Scripts written without spaces between words, where a word ends without one.

/// Thai, Lao, Myanmar, Khmer, Hiragana, Katakana (halfwidth too) and Han (with its marks 々, 〆 and 〇).
pub fn written_unspaced(c: char) -> bool {
    matches!(
        c as u32,
        0x0E00..=0x0EFF
            | 0x1000..=0x109F
            | 0x1780..=0x17FF
            | 0x3005..=0x3007
            | 0x3040..=0x30FF
            | 0x31F0..=0x31FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0xFF66..=0xFF9F
            | 0x20000..=0x2FA1F
    )
}
