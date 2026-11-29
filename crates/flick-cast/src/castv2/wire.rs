use anyhow::{Context, Result, ensure};
use prost::Message;
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio_util::codec::{FramedRead, LengthDelimitedCodec};

pub(super) const CONNECTION: &str = "urn:x-cast:com.google.cast.tp.connection";
pub(super) const HEARTBEAT: &str = "urn:x-cast:com.google.cast.tp.heartbeat";
pub(super) const RECEIVER: &str = "urn:x-cast:com.google.cast.receiver";
pub(super) const MEDIA: &str = "urn:x-cast:com.google.cast.media";
pub(super) const PLATFORM: &str = "receiver-0";
pub(super) const SENDER: &str = "sender-0";
const MAX_FRAME: usize = 64 * 1024;

#[derive(Clone, PartialEq, Message)]
pub(super) struct CastMessage {
    #[prost(int32, required, tag = "1")]
    protocol_version: i32,
    #[prost(string, required, tag = "2")]
    pub(super) source_id: String,
    #[prost(string, required, tag = "3")]
    pub(super) destination_id: String,
    #[prost(string, required, tag = "4")]
    pub(super) namespace: String,
    #[prost(int32, required, tag = "5")]
    payload_type: i32,
    #[prost(string, optional, tag = "6")]
    payload_utf8: Option<String>,
}

impl CastMessage {
    pub(super) fn json(source: &str, destination: &str, namespace: &str, payload: &Value) -> Self {
        Self {
            protocol_version: 0, // CASTV2_1_0
            source_id: source.to_owned(),
            destination_id: destination.to_owned(),
            namespace: namespace.to_owned(),
            payload_type: 0, // STRING
            payload_utf8: Some(payload.to_string()),
        }
    }

    pub(super) fn payload(&self) -> Result<Option<Value>> {
        ensure!(
            self.protocol_version == 0,
            "unsupported Cast protocol version"
        );
        ensure!(
            !self.source_id.is_empty()
                && !self.destination_id.is_empty()
                && !self.namespace.is_empty(),
            "Cast message is missing routing fields"
        );
        // Other namespaces can carry binary data such as device authentication.
        if self.payload_type == 1 {
            return Ok(None);
        }
        ensure!(self.payload_type == 0, "unsupported Cast payload type");
        let text = self
            .payload_utf8
            .as_deref()
            .context("Cast message is missing its JSON payload")?;
        serde_json::from_str(text)
            .map(Some)
            .context("invalid Cast JSON payload")
    }

    pub(super) fn frame(&self) -> Result<Vec<u8>> {
        let len = self.encoded_len();
        ensure!(
            len <= MAX_FRAME,
            "Cast message exceeds the {MAX_FRAME}-byte frame limit"
        );
        let mut frame = Vec::with_capacity(4 + len);
        frame.extend_from_slice(&(len as u32).to_be_bytes());
        self.encode(&mut frame)?;
        Ok(frame)
    }
}

pub(super) fn reader<R: AsyncRead>(read: R) -> FramedRead<R, LengthDelimitedCodec> {
    LengthDelimitedCodec::builder()
        .max_frame_length(MAX_FRAME)
        .new_read(read)
}

pub(super) async fn write_frame<W: AsyncWrite + Unpin>(writer: &mut W, frame: &[u8]) -> Result<()> {
    writer.write_all(frame).await.context("write Cast frame")?;
    writer.flush().await.context("flush Cast frame")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use futures_util::StreamExt;
    use serde_json::json;

    use super::*;

    #[test]
    fn protobuf_round_trip_and_wire_tags() {
        let msg = CastMessage::json("a", "b", "c", &json!({}));
        let frame = msg.frame().unwrap();
        assert_eq!(
            frame,
            [
                0, 0, 0, 17, 8, 0, 18, 1, b'a', 26, 1, b'b', 34, 1, b'c', 40, 0, 50, 2, b'{', b'}'
            ]
        );
        let decoded = CastMessage::decode(&frame[4..]).unwrap();
        assert_eq!(decoded, msg);
        assert_eq!(decoded.payload().unwrap(), Some(json!({})));
    }

    #[tokio::test]
    async fn rejects_oversized_and_malformed_frames() {
        let oversized = ((MAX_FRAME + 1) as u32).to_be_bytes();
        assert!(reader(oversized.as_slice()).next().await.unwrap().is_err());
        let truncated = [0, 0, 0, 4, 0x12, 0x03];
        assert!(reader(truncated.as_slice()).next().await.unwrap().is_err());
        assert!(CastMessage::decode(&truncated[4..]).is_err());
        assert!(CastMessage::decode(&[][..]).unwrap().payload().is_err());

        let too_long = CastMessage::json("a", "b", "c", &json!("x".repeat(MAX_FRAME)));
        assert!(too_long.frame().is_err());
        let mut bad_json = CastMessage::json("a", "b", "c", &json!({}));
        bad_json.payload_utf8 = Some("{".to_owned());
        assert!(bad_json.payload().is_err());
    }
}
