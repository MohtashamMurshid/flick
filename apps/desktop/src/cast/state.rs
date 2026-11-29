use super::{Device, Playback, SessionEvent};

#[derive(Default)]
pub(crate) struct Session {
    pub id: u64,
    pub state: SessionState,
}

#[derive(Default)]
pub(crate) enum SessionState {
    #[default]
    Local,
    Starting(Target),
    Active(Target),
    Returning {
        target: Target,
        started: bool,
    },
    Failed {
        device: Device,
        message: String,
    },
}

pub(crate) struct Target {
    pub device: Device,
    playback: Playback,
}

impl Session {
    pub(crate) fn begin(&mut self, device: Device, playback: Playback) -> u64 {
        self.id = self.id.wrapping_add(1);
        self.state = SessionState::Starting(Target { device, playback });
        self.id
    }

    pub(crate) fn return_here(&mut self) -> Option<(u64, bool)> {
        let (target, started) = match std::mem::take(&mut self.state) {
            SessionState::Starting(target) => (target, false),
            SessionState::Active(target) => (target, true),
            state => {
                self.state = state;
                return None;
            }
        };
        self.state = SessionState::Returning { target, started };
        Some((self.id, started))
    }

    pub(crate) fn clear(&mut self) -> Option<(u64, Playback)> {
        let previous = self.state.playback().map(|playback| (self.id, playback));
        self.state = SessionState::Local;
        self.id = self.id.wrapping_add(1);
        previous
    }

    /// Apply an event for the current video. A returned playback snapshot is
    /// the point where the local player should take over.
    pub(crate) fn apply(&mut self, id: u64, event: SessionEvent) -> Option<Playback> {
        use SessionEvent::{Ended, Started, Status, Stopped};
        use SessionState::*;

        if id != self.id || self.state.target().is_none() {
            return None;
        }
        let state = std::mem::take(&mut self.state);
        match (state, event) {
            (Starting(mut target), Started(playback)) => {
                target.playback = playback;
                self.state = Active(target);
                None
            }
            (Active(mut target), Status(playback)) => {
                target.playback = playback;
                self.state = Active(target);
                None
            }
            (
                Returning {
                    mut target,
                    started: true,
                },
                Status(playback),
            ) => {
                target.playback = playback;
                self.state = Returning {
                    target,
                    started: true,
                };
                None
            }
            (state, SessionEvent::Failed(message, playback)) => {
                let target = state.target().expect("session has a target");
                self.state = Failed {
                    device: target.device.clone(),
                    message,
                };
                Some(handoff(&state, playback))
            }
            (state, Stopped(playback) | Ended(playback)) => Some(handoff(&state, Some(playback))),
            (state, _) => {
                self.state = state;
                None
            }
        }
    }
}

impl SessionState {
    pub(crate) fn target(&self) -> Option<&Target> {
        match self {
            Self::Starting(target) | Self::Active(target) | Self::Returning { target, .. } => {
                Some(target)
            }
            _ => None,
        }
    }

    pub(crate) fn playback(&self) -> Option<Playback> {
        self.target().map(|target| target.playback)
    }
}

fn handoff(state: &SessionState, playback: Option<Playback>) -> Playback {
    let mut local = state.playback().expect("session has playback");
    if matches!(
        state,
        SessionState::Active(_) | SessionState::Returning { started: true, .. }
    ) && let Some(device) = playback
    {
        local.set_duration(Some(device.duration));
        local.set_position(device.position);
        local.paused = device.paused;
    }
    local.buffering = false;
    local
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cast::SessionEvent;

    fn playback(position: f64, paused: bool) -> Playback {
        Playback {
            position,
            paused,
            duration: 120.,
            volume: 73.,
            muted: false,
            buffering: false,
        }
    }

    fn device() -> Device {
        Device::Cast(flick_cast::Device {
            id: "abc".into(),
            name: "Living Room".into(),
            model: String::new(),
            address: "127.0.0.1:8009".parse().unwrap(),
            capabilities: 0,
        })
    }

    #[test]
    fn status_and_handoff_follow_the_current_session() {
        let mut session = Session::default();
        let id = session.begin(device(), playback(21., false));
        session.apply(id - 1, SessionEvent::Started(playback(99., false)));
        assert!(matches!(session.state, SessionState::Starting(_)));

        session.apply(id, SessionEvent::Started(playback(21.5, false)));
        session.apply(id, SessionEvent::Status(playback(48., false)));
        assert_eq!(session.state.playback().unwrap().position, 48.);
        assert_eq!(session.return_here(), Some((id, true)));
        let local = session
            .apply(id, SessionEvent::Stopped(playback(48.7, true)))
            .unwrap();
        assert_eq!((local.position, local.paused), (48.7, true));
        assert!(matches!(session.state, SessionState::Local));
        assert!(
            session
                .apply(id, SessionEvent::Status(playback(70., false)))
                .is_none()
        );
    }

    #[test]
    fn start_failure_cancel_and_retry_preserve_the_local_position() {
        let mut session = Session::default();
        let local = playback(17., true);
        let first = session.begin(device(), local);
        assert_eq!(
            session.apply(first, SessionEvent::Failed("TV refused".into(), None)),
            Some(local)
        );
        assert!(matches!(session.state, SessionState::Failed { .. }));
        let second = session.begin(device(), local);
        assert_eq!(session.return_here(), Some((second, false)));
        assert!(
            session
                .apply(second, SessionEvent::Started(playback(18., false)))
                .is_none()
        );
        assert_eq!(
            session.apply(second, SessionEvent::Stopped(playback(18., false))),
            Some(local)
        );
    }

    #[test]
    fn disconnect_uses_the_last_known_position_and_a_new_video_ignores_it() {
        let mut session = Session::default();
        let id = session.begin(device(), playback(9., false));
        session.apply(id, SessionEvent::Started(playback(9., false)));
        session.apply(id, SessionEvent::Status(playback(37., false)));
        let failed = session.apply(id, SessionEvent::Failed("TV went away".into(), None));
        assert_eq!(failed, Some(playback(37., false)));
        let other = session.begin(device(), playback(4., false));
        assert_eq!(session.clear().unwrap().0, other);
        assert!(
            session
                .apply(other, SessionEvent::Started(playback(4., false)))
                .is_none()
        );
    }

    #[test]
    fn clamps_position_to_duration_and_preserves_the_last_valid_time() {
        let mut status = playback(67., false);
        status.set_position(f64::NAN);
        assert_eq!(status.position, 67.);
        status.set_duration(Some(60.));
        assert_eq!(status.position, 60.);
        status.set_position(-1.);
        assert_eq!(status.position, 60.);
    }
}
