use std::time::Duration;

use anyhow::{Context, Result, ensure};
use reqwest::{Client, ClientBuilder, Response, Url};

pub(crate) fn client_builder() -> ClientBuilder {
    Client::builder()
        .user_agent(concat!("Flick/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(10))
}

pub(crate) fn require_http(url: &Url) -> Result<()> {
    ensure!(
        matches!(url.scheme(), "http" | "https") && url.has_host(),
        "expected an HTTP or HTTPS URL, got {url}"
    );
    Ok(())
}

pub(crate) fn endpoint(base: &Url, segments: &[&str]) -> Result<Url> {
    let mut url = base.clone();
    url.set_query(None);
    url.set_fragment(None);
    url.path_segments_mut()
        .ok()
        .context("API base URL needs a path")?
        .pop_if_empty()
        .extend(segments.iter().copied());
    Ok(url)
}

pub(crate) async fn read_body(mut response: Response, limit: usize) -> Result<(Url, Vec<u8>)> {
    let url = response.url().clone();
    let check_size = |size| {
        ensure!(
            size <= limit as u64,
            "response from {url} exceeds {limit} bytes"
        );
        Ok(())
    };
    if let Some(length) = response.content_length() {
        check_size(length)?;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .with_context(|| format!("reading response from {url}"))?
    {
        check_size((bytes.len() as u64).saturating_add(chunk.len() as u64))?;
        bytes.extend_from_slice(&chunk);
    }
    Ok((url, bytes))
}
