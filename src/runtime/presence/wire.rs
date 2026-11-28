//! Wire-only presence request DTOs shared with native-target tests.

use serde::Serialize;

/// The API gateway intentionally accepts snake_case for this request body.
#[derive(Debug, Serialize)]
pub(crate) struct BatchGetUserPresenceHttpRequest {
    pub(crate) user_ids: Vec<String>,
}

#[cfg(test)]
#[path = "../../../tests/unit/runtime/presence/wire/tests.rs"]
mod tests;
