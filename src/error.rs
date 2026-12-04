use serde::{Deserialize, Serialize};

/// Status run seperti yang disimpan di `state.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Running,
    Done,
    Error,
    Refused,
    WaitingManual,
    WaitingDecision,
    Aborted,
    NeedsAttention,
    Blocked,
    WaitingApproval,
    Cancelled,
}

impl Status {
    #[must_use]
    pub fn exit_code(self) -> u8 {
        match self {
            Status::Running | Status::Done | Status::Cancelled => 0,
            Status::Error => 1,
            Status::Refused => 2,
            Status::WaitingManual => 3,
            Status::WaitingDecision => 4,
            Status::Aborted => 5,
            Status::NeedsAttention | Status::Blocked => 6,
            Status::WaitingApproval => 10,
        }
    }
}

/// Penghentian run dengan status tertentu; pesannya untuk Key.
#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct Stop {
    pub status: Status,
    pub message: String,
}

impl Stop {
    pub fn new(status: Status, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }
}

#[must_use]
pub fn exit_code(err: &anyhow::Error) -> u8 {
    err.downcast_ref::<Stop>().map_or(1, |s| s.status.exit_code())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes_match_python() {
        use Status::*;
        let expected = [
            (Done, 0),
            (Error, 1),
            (Refused, 2),
            (WaitingManual, 3),
            (WaitingDecision, 4),
            (Aborted, 5),
            (NeedsAttention, 6),
            (Blocked, 6),
            (WaitingApproval, 10),
            (Cancelled, 0),
            (Running, 0),
        ];
        for (s, code) in expected {
            assert_eq!(s.exit_code(), code, "{s:?}");
        }
        assert_eq!(serde_json::to_string(&WaitingDecision).unwrap(), "\"waiting_decision\"");
        let e = anyhow::Error::new(Stop::new(Aborted, "pagar"));
        assert_eq!(exit_code(&e), 5);
        assert_eq!(exit_code(&anyhow::anyhow!("lain")), 1);
    }
}
