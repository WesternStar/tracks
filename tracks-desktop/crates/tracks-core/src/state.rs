//! The four state columns. Each enum round-trips through the exact string
//! stored in SQLite, which is also the string the schema CHECK constraints allow.

use std::fmt;
use std::str::FromStr;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown {kind} state: {value:?}")]
pub struct ParseStateError {
    pub kind: &'static str,
    pub value: String,
}

macro_rules! state_enum {
    ($(#[$meta:meta])* $name:ident, $kind:literal, { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $name {
            $($variant),+
        }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            pub fn as_str(self) -> &'static str {
                match self {
                    $($name::$variant => $text),+
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl FromStr for $name {
            type Err = ParseStateError;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                match s {
                    $($text => Ok($name::$variant),)+
                    other => Err(ParseStateError { kind: $kind, value: other.to_owned() }),
                }
            }
        }
    };
}

state_enum!(
    /// `Pending` means blocked by an uncompleted predecessor.
    TodoState, "todo", {
        Active => "active",
        Deferred => "deferred",
        Pending => "pending",
        Completed => "completed",
    }
);

state_enum!(ProjectState, "project", {
    Active => "active",
    Hidden => "hidden",
    Completed => "completed",
});

state_enum!(ContextState, "context", {
    Active => "active",
    Hidden => "hidden",
    Closed => "closed",
});

state_enum!(RecurringState, "recurring todo", {
    Active => "active",
    Completed => "completed",
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_round_trip_through_their_stored_text() {
        for s in TodoState::ALL {
            assert_eq!(s.as_str().parse::<TodoState>().unwrap(), *s);
        }
        for s in ProjectState::ALL {
            assert_eq!(s.as_str().parse::<ProjectState>().unwrap(), *s);
        }
        for s in ContextState::ALL {
            assert_eq!(s.as_str().parse::<ContextState>().unwrap(), *s);
        }
        for s in RecurringState::ALL {
            assert_eq!(s.as_str().parse::<RecurringState>().unwrap(), *s);
        }
    }

    #[test]
    fn unknown_state_is_an_error() {
        let err = "blocked".parse::<TodoState>().unwrap_err();
        assert_eq!(err.kind, "todo");
        assert_eq!(err.value, "blocked");
    }
}
