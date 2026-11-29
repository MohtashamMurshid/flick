//! Streaming the playing file to other devices on the network, as VLC's
//! Stream output does for its simplest case: an HTTP link that VLC, a
//! browser, a TV, or another Flick opens, with seeking. The file is served
//! as it is, through `flick-cast`'s media server, behind an unguessable
//! link, until streaming stops.

use crate::i18n::tr;
use anyhow::{Context, Result};
use std::path::Path;

pub struct StreamOut {
    runtime: Option<tokio::runtime::Runtime>,
    _server: flick_cast::MediaServer,
    /// The link at each of this computer's network addresses.
    pub urls: Vec<String>,
}

impl StreamOut {
    pub fn start(path: &Path) -> Result<Self> {
        let addresses = crate::web_remote::addresses();
        let first = *addresses
            .first()
            .context(tr("This computer has no network address to stream from"))?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("flick-stream-out")
            .enable_all()
            .build()
            .context(tr("Start the stream's runtime"))?;
        let (server, served) = runtime.block_on(async {
            let server = flick_cast::MediaServer::start(0).await?;
            let served = server.serve_file(path, first).await?;
            anyhow::Ok((server, served))
        })?;
        let first_host = first.to_string();
        let urls = addresses
            .iter()
            .map(|address| served.url.replacen(&first_host, &address.to_string(), 1))
            .collect();
        Ok(Self {
            runtime: Some(runtime),
            _server: server,
            urls,
        })
    }
}

impl Drop for StreamOut {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_is_served_at_every_address_until_dropped() -> Result<()> {
        if crate::web_remote::addresses().is_empty() {
            return Ok(());
        }
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("clip.mp4");
        std::fs::write(&path, b"0123456789")?;
        let stream = StreamOut::start(&path)?;
        assert!(!stream.urls.is_empty());
        let url = stream.urls[0].clone();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let body = runtime.block_on(async {
            reqwest::Client::new()
                .get(&url)
                .header("Range", "bytes=2-5")
                .send()
                .await?
                .bytes()
                .await
        })?;
        assert_eq!(&body[..], b"2345");
        drop(stream);
        Ok(())
    }
}
