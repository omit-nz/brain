//! The one way to name a media file, from parts checked here, since a message id comes from
//! whoever sent the message.

use std::path::{Path, PathBuf};

/// The kinds of file a media path may end in.
const EXTENSIONS: [&str; 5] = ["ogg", "jpg", "mp4", "webp", "bin"];

/// `data_dir/media/<chat_id>/<wa_id>.<ext>`, or `None` unless `chat_id` is a UUID, `wa_id` is
/// 1 to 64 ASCII letters and digits, and `ext` is one of `EXTENSIONS`.
pub fn media_path(data_dir: &Path, chat_id: &str, wa_id: &str, ext: &str) -> Option<PathBuf> {
    let uuid = chat_id.len() == 36
        && chat_id.char_indices().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        });
    let id = (1..=64).contains(&wa_id.len()) && wa_id.bytes().all(|b| b.is_ascii_alphanumeric());
    (uuid && id && EXTENSIONS.contains(&ext)).then(|| {
        data_dir
            .join("media")
            .join(chat_id)
            .join(format!("{wa_id}.{ext}"))
    })
}
