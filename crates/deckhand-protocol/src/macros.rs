//! How a wire type is written down here, so that every one of them has the same derives, says which ids
//! it holds, and can be made up for the round-trip tests:
//!
//! - `wire!` a struct the core sends. A client ignores a field it doesn't know, so fields can be added.
//! - `args!` a struct a client sends. An unknown field is refused, never quietly left out.
//! - `checked!` the same with a rule: its `check` says why a value isn't one, and no reader gets past it. For the
//!   tests it has a `mended` in `sample.rs`.
//! - `choice!` a word out of a few. `names!` the same with the words written out, and a list of them all.
//! - `union!` one of several structs, told apart by the field in quotes.
//! - `one_of!` one of several fields, each of its own type: exactly one of them is there.
//!
//! In a struct, what comes after the `;` may be left out.
//!
//! What they write is kept small, and as little as can be of it is generic: there are more than a thousand types,
//! and whoever builds the core compiles them all.

macro_rules! wire {
    ($( $(#[$m:meta])* pub struct $name:ident { $($body:tt)* } )*) => {
        $( $crate::macros::a_struct! { [open] $(#[$m])* $name { $($body)* } } )*
    };
}

macro_rules! args {
    ($( $(#[$m:meta])* pub struct $name:ident { $($body:tt)* } )*) => {
        $( $crate::macros::a_struct! { [strict] $(#[$m])* $name { $($body)* } } )*
    };
}

macro_rules! checked {
    ($( $(#[$m:meta])* pub struct $name:ident { $($body:tt)* } )*) => {
        $( $crate::macros::a_struct! { [strict check] $(#[$m])* $name { $($body)* } } )*
    };
}

/// What moved in something: a `wire!` whose fields may all be left out. A made-up one comes from two of the things.
macro_rules! delta {
    ($( $(#[$m:meta])* pub struct $name:ident { $($body:tt)* } )*) => {
        $( $crate::macros::a_struct! { [delta] $(#[$m])* $name { ; $($body)* } } )*
    };
}

macro_rules! a_struct {
    (@others open $fields:ident $known:expr) => {};
    (@others delta $fields:ident $known:expr) => {};
    (@others strict $fields:ident $known:expr) => { $fields.no_others($known)?; };
    (@sample delta $name:ident [$($r:ident)*]) => {};
    (@sample $others:ident $name:ident [$($r:ident)*]) => {
        #[cfg(test)]
        impl $crate::sample::Sample for $name {
            fn sample(_from: &mut $crate::sample::Source) -> Self {
                #[allow(unused_imports, reason = "a type with a rule has a `mended` of its own")]
                use $crate::sample::Mend as _;
                let made = Self {
                    $( $r: $crate::sample::Sample::sample(_from), )*
                };
                made.mended()
            }
        }
    };
    ([$others:ident $($rule:ident)?] $(#[$m:meta])* $name:ident {
        $( $(#[$rm:meta])* $r:ident : $rt:ty ),*
        $( ; $( $(#[$om:meta])* $o:ident : $ot:ty ),* )? $(,)?
    }) => {
        $crate::macros::a_struct! { @type $others $(#[$m])* $name { $( $(#[$rm])* $r: $rt, )* ; $($( $(#[$om])* $o: $ot, )*)? } }
        impl $crate::json::Object for $name {
            #[allow(unused_mut, reason = "some have no fields")]
            fn from_fields(mut _fields: $crate::json::Fields) -> Result<Self, serde_json::Error> {
                let made = Self {
                    $( $r: _fields.needed(stringify!($r))?, )*
                    $($( $o: _fields.optional(stringify!($o))?, )*)?
                };
                $crate::macros::a_struct!(@others $others _fields &[$( stringify!($r), )* $($( stringify!($o) ),*)?]);
                $( made.$rule().map_err(serde::de::Error::custom)?; )?
                Ok(made)
            }
            fn put_fields<M: serde::ser::SerializeMap>(&self, _to: &mut M) -> Result<(), M::Error> {
                $( _to.serialize_entry(stringify!($r), &self.$r)?; )*
                $($( if let Some(it) = &self.$o { _to.serialize_entry(stringify!($o), it)?; } )*)?
                Ok(())
            }
        }
        $crate::macros::by_fields!($name);
        impl $crate::id::HasIds for $name {
            fn each_id(&mut self, _see: $crate::id::SeeId<'_>) {
                $( self.$r.each_id(_see); )*
                $($( self.$o.each_id(_see); )*)?
            }
        }
        $crate::macros::a_struct!(@sample $others $name [$($r)* $($($o)*)?]);
    };
    // (the serde attributes are for the generators: they read them, and nothing else does)
    (@type open $($rest:tt)*) => { $crate::macros::a_struct! { @type [] $($rest)* } };
    (@type delta $($rest:tt)*) => { $crate::macros::a_struct! { @type [] $($rest)* } };
    (@type strict $($rest:tt)*) => { $crate::macros::a_struct! { @type [#[cfg_attr(feature = "export", serde(deny_unknown_fields))]] $($rest)* } };
    (@type [$($attr:tt)*] $(#[$m:meta])* $name:ident {
        $( $(#[$rm:meta])* $r:ident : $rt:ty, )* ; $( $(#[$om:meta])* $o:ident : $ot:ty, )*
    }) => {
        $(#[$m])*
        #[derive(Debug, Clone, PartialEq)]
        #[cfg_attr(feature = "export", derive(ts_rs::TS, schemars::JsonSchema), ts(optional_fields))]
        $($attr)*
        pub struct $name {
            $( $(#[$rm])* pub $r: $rt, )*
            $( $(#[$om])* #[cfg_attr(feature = "export", serde(default, skip_serializing_if = "Option::is_none"))] pub $o: Option<$ot>, )*
        }
    };
}

/// Read and written as its fields: see `json::Object`.
macro_rules! by_fields {
    ($name:ty $(, $t:ident: $bound:path)?) => {
        impl$(<$t: $bound>)? serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
                $crate::json::write_object(self, to)
            }
        }
        impl<'de $(, $t: $bound)?> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
                $crate::json::read_object(from)
            }
        }
    };
}

/// Read and written as one of its words, which are in the order of its kinds. `else`: what any other is read as.
macro_rules! by_words {
    ($name:ident [$( $v:ident ),*] $words:expr $(, else $other:ident)?) => {
        impl $name {
            pub const ALL: &'static [Self] = &[$( Self::$v ),*];
            fn known(word: &str) -> Option<Self> {
                $words.iter().position(|known| *known == word).map(|at| Self::ALL[at])
            }
        }
        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
                to.serialize_str($words[*self as usize])
            }
        }
        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
                $crate::json::read_word(from, |word| Self::known(word)$(.or(Some(Self::$other)))?, $words)
            }
        }
        $crate::id::no_ids!($name);
        #[cfg(test)]
        impl $crate::sample::Sample for $name {
            fn sample(from: &mut $crate::sample::Source) -> Self { from.one_of(Self::ALL) }
        }
    };
}

macro_rules! choice {
    ($( $(#[$m:meta])* pub enum $name:ident { $( $(#[$vm:meta])* $v:ident ),* $(,)? } )*) => { $(
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[cfg_attr(feature = "export", derive(ts_rs::TS, schemars::JsonSchema), serde(rename_all = "snake_case"))]
        pub enum $name { $( $(#[$vm])* $v ),* }
        impl $name {
            fn words() -> &'static [&'static str] {
                static WORDS: std::sync::LazyLock<Vec<&str>> = std::sync::LazyLock::new(|| $crate::json::snake_case(&[$( stringify!($v) ),*]));
                &WORDS
            }
        }
        $crate::macros::by_words!($name [$( $v ),*] Self::words());
    )* };
}

macro_rules! names {
    ($(#[$m:meta])* pub enum $name:ident { $( $(#[$vm:meta])* $v:ident = $s:tt ),* $(,)? } $(else $other:ident)?) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[cfg_attr(feature = "export", derive(ts_rs::TS, schemars::JsonSchema))]
        pub enum $name { $( $(#[$vm])* #[cfg_attr(feature = "export", serde(rename = $s))] $v ),* }
        impl $name {
            const WORDS: &'static [&'static str] = &[$( $s ),*];
            pub const fn as_str(self) -> &'static str {
                Self::WORDS[self as usize]
            }
            pub fn from_name(name: &str) -> Option<Self> {
                Self::known(name)
            }
        }
        $crate::macros::by_words!($name [$( $v ),*] Self::WORDS $(, else $other)?);
        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(self.as_str()) }
        }
    };
}

macro_rules! union {
    ($( $tag:literal $(#[$m:meta])* pub enum $name:ident { $( $(#[$vm:meta])* $v:ident($t:ty) = $s:tt ),* $(,)? } )*) => { $(
        $(#[$m])*
        #[derive(Debug, Clone, PartialEq)]
        #[cfg_attr(feature = "export", derive(ts_rs::TS, schemars::JsonSchema), serde(tag = $tag))]
        pub enum $name { $( $(#[$vm])* #[cfg_attr(feature = "export", serde(rename = $s))] $v($t) ),* }
        impl $name {
            /// The words that tell its kinds apart.
            pub const KINDS: &'static [&'static str] = &[$($s),*];
        }
        impl $crate::json::Object for $name {
            fn from_fields(mut fields: $crate::json::Fields) -> Result<Self, serde_json::Error> {
                match fields.needed::<String>($tag)?.as_str() {
                    $( $s => $crate::json::Object::from_fields(fields).map(Self::$v), )*
                    unknown => Err($crate::json::at($tag, &serde::de::Error::unknown_variant(unknown, Self::KINDS))),
                }
            }
            fn put_fields<M: serde::ser::SerializeMap>(&self, to: &mut M) -> Result<(), M::Error> {
                match self { $( Self::$v(it) => {
                    to.serialize_entry($tag, $s)?;
                    it.put_fields(to)
                } )* }
            }
        }
        $crate::macros::by_fields!($name);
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

macro_rules! one_of {
    ($( $(#[$m:meta])* pub enum $name:ident { $( $(#[$vm:meta])* $v:ident($t:ty) = $s:tt ),* $(,)? } )*) => { $(
        $(#[$m])*
        #[derive(Debug, Clone, PartialEq)]
        #[cfg_attr(feature = "export", derive(ts_rs::TS, schemars::JsonSchema))]
        pub enum $name { $( $(#[$vm])* #[cfg_attr(feature = "export", serde(rename = $s))] $v($t) ),* }
        impl $crate::json::Object for $name {
            fn from_fields(mut fields: $crate::json::Fields) -> Result<Self, serde_json::Error> {
                match fields.only_one_of(&[$( $s ),*])? {
                    $( $s => fields.needed($s).map(Self::$v), )*
                    other => unreachable!("{other} isn't one of them"),
                }
            }
            fn put_fields<M: serde::ser::SerializeMap>(&self, to: &mut M) -> Result<(), M::Error> {
                match self { $( Self::$v(it) => to.serialize_entry($s, it) ),* }
            }
        }
        $crate::macros::by_fields!($name);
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

pub(crate) use {a_struct, args, by_fields, by_words, checked, choice, delta, names, one_of, union, wire};
