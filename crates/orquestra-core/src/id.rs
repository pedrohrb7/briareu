//! Identifier newtypes. All are UUID v4, stored as hyphenated `TEXT` (spec 3.2). On the wire
//! (JSON and TypeScript) each is the hyphenated string.

use std::fmt;
use std::str::FromStr;

use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

macro_rules! id_type {
    ($(#[$meta:meta])* $name:ident) => {
        id_type!(@define [] $(#[$meta])* $name);
    };
    // An id whose first user is the conductor (phase 2a step 9).
    (unused $(#[$meta:meta])* $name:ident) => {
        id_type!(@define [
            #[cfg_attr(not(test), expect(
                dead_code,
                reason = "phase 2a step 3: the conductor (step 9) is the first to create these ids"
            ))]
        ] $(#[$meta])* $name);
    };
    (@define [$($new_attr:tt)*] $(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(
            Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, TS,
        )]
        #[ts(export, type = "string")]
        pub struct $name(Uuid);

        impl $name {
            /// A fresh random (v4) id.
            $($new_attr)*
            pub(crate) fn new() -> Self {
                Self(Uuid::new_v4())
            }
        }

        impl Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.collect_str(self)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let text = <std::borrow::Cow<'de, str>>::deserialize(deserializer)?;
                text.parse().map_err(serde::de::Error::custom)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.hyphenated().fmt(f)
            }
        }

        impl FromStr for $name {
            type Err = uuid::Error;

            fn from_str(text: &str) -> Result<Self, Self::Err> {
                Uuid::parse_str(text).map(Self)
            }
        }

        impl ToSql for $name {
            fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
                Ok(ToSqlOutput::from(self.to_string()))
            }
        }

        impl FromSql for $name {
            fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
                value
                    .as_str()?
                    .parse()
                    .map_err(|error| FromSqlError::Other(Box::new(error)))
            }
        }
    };
}

id_type!(
    /// One run of a goal with its subtasks.
    OrchestrationId
);
id_type!(
    /// One hand-written subtask of an orchestration.
    TaskId
);
id_type!(
    /// One worker process run for a task.
    WorkerId
);

id_type!(
    unused
    /// One question asked to the leader or the user (phase 2a).
    QuestionId
);
id_type!(
    unused
    /// One message Orquestra queued for the leader (phase 2a).
    InboxId
);
id_type!(
    unused
    /// One run of the allowed check commands (phase 2a).
    CheckId
);
id_type!(
    unused
    /// One review summary the leader submitted (phase 2a).
    SummaryId
);

impl OrchestrationId {
    /// The first 8 hex characters of the id, used in branch names and worktree paths.
    pub(crate) fn short(&self) -> String {
        self.0.simple().to_string()[..8].to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip_as_hyphenated_text() {
        let id = WorkerId::new();
        let text = id.to_string();

        assert_eq!(text.len(), 36);
        assert_eq!(text.parse::<WorkerId>().unwrap(), id);
        assert_eq!(serde_json::to_string(&id).unwrap(), format!("\"{text}\""));
    }

    #[test]
    fn short_id_is_the_first_eight_hex_characters() {
        let id = OrchestrationId::new();

        assert_eq!(id.short(), id.to_string()[..8]);
    }

    #[test]
    fn garbage_is_not_an_id() {
        assert!("nope".parse::<TaskId>().is_err());
    }
}
