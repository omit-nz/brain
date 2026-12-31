//! The library's client as the helper's `Wa`.

use crate::run::{Fetch, Wa};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use brain_whatsapp_wire::proto::{DownloadKind, MediaRef};
use std::error::Error;
use std::sync::Arc;
use std::time::Duration;
use whatsapp_rust::ErrorChainExt;
use whatsapp_rust::download::{DownloadParams, MediaType};
use whatsapp_rust::wacore::iq::devices::RemoveCompanionDeviceSpec;

/// How long an unlink waits for the connection before it can't be asked.
const CONNECT_WAIT: Duration = Duration::from_secs(20);

pub struct Client(pub Arc<whatsapp_rust::Client>);

impl Wa for Client {
    /// Not the library's `logout`, which hides whether WhatsApp took it.
    async fn unlink(&self) -> bool {
        // With no account the phone lists nothing to remove, and no connection would come.
        let Some(pn) = self.0.pn() else {
            return true;
        };
        if self.0.wait_for_connected(CONNECT_WAIT).await.is_err() {
            return false;
        }
        self.0
            .execute(RemoveCompanionDeviceSpec::new(&pn))
            .await
            .is_ok()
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
