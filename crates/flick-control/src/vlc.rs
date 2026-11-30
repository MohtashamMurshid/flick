use axum::{
    Json,
    extract::{Query, State, rejection::QueryRejection},
    http::{HeaderMap, Method},
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    Command, PlaybackState, Status,
    http::{ApiError, ServerState},
};

#[derive(Deserialize)]
pub(crate) struct StatusQuery {
    command: Option<String>,
    id: Option<String>,
    val: Option<String>,
}

pub(crate) async fn status(
    State(server): State<ServerState>,
    method: Method,
    headers: HeaderMap,
    query: Result<Query<StatusQuery>, QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    let Query(query) = query.map_err(|_| ApiError::bad_request("Invalid VLC status query"))?;
    let status = server.playback();
    if method == Method::GET
        && let Some(command) = query.command(&status)?
    {
        server.dispatch(&headers, command)?;
    }
    Ok(Json(status_json(&status)))
}

fn status_json(status: &Status) -> Value {
    let state = match status.state {
        PlaybackState::Stopped => "stopped",
        PlaybackState::Playing | PlaybackState::Buffering => "playing",
        PlaybackState::Paused => "paused",
    };
    let position = if status.duration > 0.0 {
        (status.position / status.duration).clamp(0.0, 1.0)
    } else {
        0.0
    };
    json!({
        "state": state,
        "time": whole_seconds(status.position),
        "length": whole_seconds(status.duration),
        "position": position,
        "volume": (f64::from(status.volume.min(200)) * 2.56).round() as u32,
        "fullscreen": status.fullscreen,
        "random": status.shuffle,
        "loop": status.repeat,
        "repeat": status.loop_file,
        "rate": status.speed,
        "currentplid": status.queue_index.map_or(-1, |index| index as i64),
        "information": {"category": {"meta": {"title": status.title, "filename": status.title}}},
    })
}

pub(crate) async fn playlist(State(server): State<ServerState>) -> Json<Value> {
    let (status, queue) = server.playlist();
    let items: Vec<_> = queue
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let mut leaf = json!({
                "type": "leaf",
                "id": index.to_string(),
                "name": item.title,
                "duration": item.duration.map_or(-1, whole_seconds),
                "uri": format!("flick://queue/{index}"),
            });
            if status.queue_index == Some(index) {
                leaf["current"] = json!("current");
            }
            leaf
        })
        .collect();
    Json(json!({
        "type": "node",
        "name": "",
        "id": "0",
        "children": [{"type": "node", "name": "Playlist", "id": "-1", "children": items}],
    }))
}

fn whole_seconds(seconds: f64) -> i64 {
    seconds.max(0.0) as i64
}

impl StatusQuery {
    fn command(&self, status: &Status) -> Result<Option<Command>, ApiError> {
        let Some(command) = self.command.as_deref() else {
            return Ok(None);
        };
        let invalid = || ApiError::bad_request("Invalid or missing VLC command value");
        let val = || {
            self.val
                .as_deref()
                .filter(|value| !value.is_empty())
                .ok_or_else(invalid)
        };
        let track = || match val()?.parse::<i64>() {
            Ok(-1) => Ok(None),
            Ok(id) if id >= 0 => Ok(Some(id)),
            _ => Err(invalid()),
        };
        Ok(Some(match command {
            "pl_pause" => Command::TogglePause,
            "pl_forcepause" => Command::Pause,
            "pl_forceresume" => Command::Play,
            "pl_play" => match &self.id {
                Some(id) => Command::PlayQueueIndex(id.parse().map_err(|_| invalid())?),
                None => Command::Play,
            },
            "pl_stop" => Command::Stop,
            "pl_next" => Command::Next,
            "pl_previous" => Command::Previous,
            "seek" => seek(val()?, status.duration).ok_or_else(invalid)?,
            "volume" => Command::SetVolume(volume(val()?, status.volume).ok_or_else(invalid)?),
            "fullscreen" => Command::ToggleFullscreen,
            "rate" => Command::SetSpeed(val()?.parse().map_err(|_| invalid())?),
            "audio_track" => Command::SelectAudio(track()?),
            "subtitle_track" => Command::SelectSubtitle(track()?),
            "pl_random" => Command::SetShuffle(!status.shuffle),
            "pl_loop" => Command::SetRepeat(!status.repeat),
            "pl_repeat" => Command::SetLoop(!status.loop_file),
            _ => return Err(ApiError::bad_request("Unsupported VLC command")),
        }))
    }
}

fn sign_and_magnitude(value: &str) -> (Option<f64>, &str) {
    if let Some(value) = value.strip_prefix('-') {
        (Some(-1.0), value)
    } else if let Some(value) = value.strip_prefix(['+', ' ']) {
        // Form decoding turns a literal plus from some VLC clients into a space.
        (Some(1.0), value)
    } else {
        (None, value)
    }
}

fn nonnegative(value: &str) -> Option<f64> {
    let number = value.parse::<f64>().ok()?;
    (number.is_finite() && !number.is_sign_negative() && !value.starts_with('+')).then_some(number)
}

fn seek(value: &str, duration: f64) -> Option<Command> {
    let (direction, value) = sign_and_magnitude(value);
    let seconds = if let Some(percent) = value.strip_suffix('%') {
        if !duration.is_finite() || duration <= 0.0 {
            return None;
        }
        duration * (nonnegative(percent)? / 100.0)
    } else {
        nonnegative(value).or_else(|| timecode(value))?
    };
    Some(match direction {
        Some(sign) => Command::SeekRelative(seconds * sign),
        None => Command::Seek(seconds),
    })
}

fn timecode(value: &str) -> Option<f64> {
    let mut seconds = 0.0;
    let mut previous_unit = f64::INFINITY;
    for part in value.split_inclusive(['h', 'm', 's', 'H', 'M', 'S']) {
        let unit = match part.as_bytes().last()? {
            b'h' | b'H' => 3600.0,
            b'm' | b'M' => 60.0,
            b's' | b'S' => 1.0,
            _ => return None,
        };
        if unit >= previous_unit {
            return None;
        }
        let amount = &part[..part.len() - 1];
        let amount = if previous_unit.is_finite() {
            amount.strip_prefix(':').unwrap_or(amount)
        } else {
            amount
        };
        seconds += nonnegative(amount)? * unit;
        previous_unit = unit;
    }
    previous_unit.is_finite().then_some(seconds)
}

fn volume(value: &str, current: u32) -> Option<u32> {
    let (direction, value) = sign_and_magnitude(value);
    let percent = match value.strip_suffix('%') {
        Some(value) => nonnegative(value)?,
        None => nonnegative(value)? / 2.56,
    };
    let percent = match direction {
        Some(sign) => f64::from(current.min(200)) + percent * sign,
        None => percent,
    };
    Some(percent.round().clamp(0.0, 200.0) as u32)
}
