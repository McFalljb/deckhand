//! How a wire type is written down here, so that every one of them has the same derives, says which ids
//! it holds, and can be made up for the round-trip tests:
//!
//! - `wire!` a struct the core sends. A client ignores a field it doesn't know, so fields can be added.
//! - `args!` a struct a client sends. An unknown field is refused, never quietly left out.
//! - `choice!` a word out of a few. `names!` the same with the words written out, and a list of them all.
//! - `union!` one of several structs, told apart by the field in quotes.
//!
//! In a struct, what comes after the `;` may be left out.

macro_rules! wire {
    ($( $(#[$m:meta])* pub struct $name:ident { $($body:tt)* } )*) => {
        $( $crate::macros::a_struct! { [] $(#[$m])* $name { $($body)* } } )*
    };
}

macro_rules! args {
    ($( $(#[$m:meta])* pub struct $name:ident { $($body:tt)* } )*) => {
        $( $crate::macros::a_struct! { [#[serde(deny_unknown_fields)]] $(#[$m])* $name { $($body)* } } )*
    };
}

macro_rules! a_struct {
    ([$($attr:tt)*] $(#[$m:meta])* $name:ident {
        $( $(#[$rm:meta])* $r:ident : $rt:ty ),*
        $( ; $( $(#[$om:meta])* $o:ident : $ot:ty ),* )? $(,)?
    }) => {
        $(#[$m])*
        #[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
        #[cfg_attr(feature = "export", derive(ts_rs::TS, schemars::JsonSchema), ts(optional_fields))]
        $($attr)*
        pub struct $name {
            $( $(#[$rm])* pub $r: $rt, )*
            $($( $(#[$om])* #[serde(default, skip_serializing_if = "Option::is_none")] pub $o: Option<$ot>, )*)?
        }
        impl $crate::id::HasIds for $name {
            fn each_id(&mut self, _see: $crate::id::SeeId<'_>) {
                $( self.$r.each_id(_see); )*
                $($( self.$o.each_id(_see); )*)?
            }
        }
        #[cfg(test)]
        impl $crate::sample::Sample for $name {
            fn sample(_from: &mut $crate::sample::Source) -> Self {
                Self {
                    $( $r: $crate::sample::Sample::sample(_from), )*
                    $($( $o: $crate::sample::Sample::sample(_from), )*)?
                }
            }
        }
    };
}

macro_rules! choice {
    ($( $(#[$m:meta])* pub enum $name:ident { $( $(#[$vm:meta])* $v:ident ),* $(,)? } )*) => { $(
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize)]
        #[cfg_attr(feature = "export", derive(ts_rs::TS, schemars::JsonSchema))]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $( $(#[$vm])* $v ),* }
        impl $name {
            pub const ALL: &'static [Self] = &[$( Self::$v ),*];
        }
        $crate::id::no_ids!($name);
        #[cfg(test)]
        impl $crate::sample::Sample for $name {
            fn sample(from: &mut $crate::sample::Source) -> Self { from.one_of(Self::ALL) }
        }
    )* };
}

macro_rules! names {
    ($(#[$m:meta])* pub enum $name:ident { $( $(#[$vm:meta])* $v:ident = $s:tt ),* $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize)]
        #[cfg_attr(feature = "export", derive(ts_rs::TS, schemars::JsonSchema))]
        pub enum $name { $( $(#[$vm])* #[serde(rename = $s)] $v ),* }
        impl $name {
            pub const ALL: &'static [Self] = &[$( Self::$v ),*];
            pub const fn as_str(self) -> &'static str {
                match self { $( Self::$v => $s ),* }
            }
            pub fn from_name(name: &str) -> Option<Self> {
                match name { $( $s => Some(Self::$v), )* _ => None }
            }
        }
        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(self.as_str()) }
        }
        $crate::id::no_ids!($name);
        #[cfg(test)]
        impl $crate::sample::Sample for $name {
            fn sample(from: &mut $crate::sample::Source) -> Self { from.one_of(Self::ALL) }
        }
    };
}

macro_rules! union {
    ($( $tag:literal $(#[$m:meta])* pub enum $name:ident { $( $(#[$vm:meta])* $v:ident($t:ty) = $s:tt ),* $(,)? } )*) => { $(
        $(#[$m])*
        #[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
        #[cfg_attr(feature = "export", derive(ts_rs::TS, schemars::JsonSchema))]
        #[serde(tag = $tag)]
        pub enum $name { $( $(#[$vm])* #[serde(rename = $s)] $v($t) ),* }
        impl $crate::id::HasIds for $name {
            fn each_id(&mut self, see: $crate::id::SeeId<'_>) {
                match self { $( Self::$v(it) => it.each_id(see) ),* }
            }
        }
        #[cfg(test)]
        impl $crate::sample::Sample for $name {
            fn sample(from: &mut $crate::sample::Source) -> Self {
                let makers: &[fn(&mut $crate::sample::Source) -> Self] =
                    &[$( |from| Self::$v(<$t as $crate::sample::Sample>::sample(from)) ),*];
                from.one_of(makers)(from)
            }
        }
    )* };
}

pub(crate) use {a_struct, args, choice, names, union, wire};
