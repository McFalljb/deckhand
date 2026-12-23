//! Odin enums as the core's wire codec writes and reads them (src/core/state_wire.odin's
//! wire_write, state_read.odin's wire_read): written as the variant's name lowercased
//! (`Not_Started` → `"not_started"`); read case-insensitively, or as the variant's number; a name
//! or number this window does not know reads as the zero value (a newer core's).

/// Declares an enum whose variants are numbered 0, 1, … as in Odin, with its wire names.
/// The first variant is the zero value (Default, and what an unknown name reads as).
#[macro_export]
macro_rules! wire_enum {
    ($(#[$m:meta])* $vis:vis enum $name:ident { $($(#[$vm:meta])* $var:ident = $wire:literal),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        $vis enum $name { $($(#[$vm])* $var),+ }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$var),+];

            pub fn wire_name(self) -> &'static str {
                match self { $($name::$var => $wire),+ }
            }

            /// Case-insensitive, as the core reads it; None: a name this window does not know.
            pub fn from_wire_name(s: &str) -> Option<$name> {
                Self::ALL.iter().copied().find(|v| v.wire_name().eq_ignore_ascii_case(s))
            }

            pub fn from_index(n: i64) -> Option<$name> {
                usize::try_from(n).ok().and_then(|i| Self::ALL.get(i).copied())
            }
        }

        impl Default for $name {
            fn default() -> Self { Self::ALL[0] }
        }

        impl ::serde::Serialize for $name {
            fn serialize<S: ::serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_str(self.wire_name())
            }
        }

        impl<'de> ::serde::Deserialize<'de> for $name {
            fn deserialize<D: ::serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                match ::serde_json::Value::deserialize(d)? {
                    ::serde_json::Value::String(s) => Ok(Self::from_wire_name(&s).unwrap_or_default()),
                    ::serde_json::Value::Number(n) => Ok(n.as_i64().and_then(Self::from_index).unwrap_or_default()),
                    _ => Err(::serde::de::Error::custom(concat!("wants an enum name (", stringify!($name), ")"))),
                }
            }
        }
    };
}

#[cfg(test)]
mod tests {
    wire_enum! {
        enum Probe { Zero = "zero", NotStarted = "not_started", Ui = "ui" }
    }

    #[test]
    fn names_numbers_and_unknowns() {
        assert_eq!(serde_json::to_string(&Probe::NotStarted).unwrap(), r#""not_started""#);
        let read = |s: &str| serde_json::from_str::<Probe>(s).unwrap();
        assert_eq!(read(r#""Not_Started""#), Probe::NotStarted); // case-insensitive (equal_fold)
        assert_eq!(read(r#""UI""#), Probe::Ui);
        assert_eq!(read("2"), Probe::Ui);
        assert_eq!(read(r#""from_a_newer_core""#), Probe::Zero);
        assert_eq!(read("99"), Probe::Zero);
        assert!(serde_json::from_str::<Probe>("true").is_err());
        for v in Probe::ALL {
            assert_eq!(read(&serde_json::to_string(v).unwrap()), *v); // round trip
        }
    }
}
