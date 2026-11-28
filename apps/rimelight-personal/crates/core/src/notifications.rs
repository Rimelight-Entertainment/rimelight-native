use serde::{Deserialize, Serialize};

use crate::api::ApiError;

/// One stored notification. `GET /api/notifications` returns these newest first. Timestamps are ISO 8601 strings.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notification {
    pub id: String,
    /// One of `bill`, `budget`, `todo`, `habit`, `fasting`.
    pub kind: String,
    pub title: String,
    pub body: String,
    /// The in-app path to open, for example `/finances/bills`. Absent when there is nowhere to go.
    pub route: Option<String>,
    pub created_at: String,
    /// Set when the notification has been read.
    pub read_at: Option<String>,
}

impl Notification {
    pub fn is_unread(&self) -> bool {
        self.read_at.is_none()
    }
}

/// The body of `GET /api/notifications`: the newest notifications and how many are unread.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotificationList {
    pub notifications: Vec<Notification>,
    pub unread_count: u32,
}

/// Body for `PATCH /api/notifications`.
#[derive(Debug, Serialize)]
pub struct NotificationRead<'a> {
    pub id: &'a str,
}

pub fn decode_notifications(bytes: &[u8]) -> Result<NotificationList, ApiError> {
    serde_json::from_slice(bytes).map_err(|e| ApiError::Decode(e.to_string()))
}
