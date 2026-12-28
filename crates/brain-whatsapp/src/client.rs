//! The library's client as the helper's `Wa`.

use crate::run::{Fetch, Wa};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use brain_whatsapp_wire::proto::{DownloadKind, MediaRef};
use std::error::Error;
use std::sync::Arc;
use whatsapp_rust::ErrorChainExt;
use whatsapp_rust::download::{DownloadParams, MediaType};

pub struct Client(pub Arc<whatsapp_rust::Client>);

impl Wa for Client {
    async fn logout(&self) {
        self.0.logout().await;
    }

    async fn download(&self, kind: DownloadKind, media: &MediaRef) -> Result<Vec<u8>, Fetch> {
        let params = params(kind, media).ok_or(Fetch::Gone)?;
        self.0
            .download_from_params(&params)
            .await
            .map_err(|e| failure(&e))
    }
}

/// A 404 or 410 means the reference is dead; anything else may work on a later connection.
pub fn failure(e: &whatsapp_rust::anyhow::Error) -> Fetch {
    match AsRef::<dyn Error + Send + Sync>::as_ref(e).http_status() {
        Some(404 | 410) => Fetch::Gone,
        _ => Fetch::Failed,
    }
}

/// What the library fetches a reference by, or none when brain's copy of it doesn't decode.
pub fn params(kind: DownloadKind, media: &MediaRef) -> Option<DownloadParams> {
    let bytes = |s: &str| STANDARD.decode(s).ok();
    Some(DownloadParams::encrypted(
        media.direct_path.clone(),
        &bytes(&media.media_key)?,
        &bytes(&media.file_sha256)?,
        &bytes(&media.file_enc_sha256)?,
        media.file_length,
        match kind {
            DownloadKind::Voice => MediaType::Audio,
            DownloadKind::Image => MediaType::Image,
            DownloadKind::Video => MediaType::Video,
            DownloadKind::Document => MediaType::Document,
            DownloadKind::Sticker => MediaType::Sticker,
        },
    ))
}
