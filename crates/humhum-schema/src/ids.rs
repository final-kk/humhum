use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;
use uuid::Uuid;

macro_rules! define_id {
    ($name:ident, $doc:expr) => {
        #[doc = $doc]
        #[derive(
            Debug,
            Clone,
            Copy,
            PartialEq,
            Eq,
            Hash,
            PartialOrd,
            Ord,
            Serialize,
            Deserialize,
            JsonSchema,
        )]
        #[serde(transparent)]
        pub struct $name(pub Uuid);

        impl $name {
            #[must_use]
            pub fn new() -> Self {
                Self(Uuid::new_v4())
            }

            #[must_use]
            pub const fn from_uuid(uuid: Uuid) -> Self {
                Self(uuid)
            }

            #[must_use]
            pub const fn as_uuid(self) -> Uuid {
                self.0
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }

        impl FromStr for $name {
            type Err = uuid::Error;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Uuid::parse_str(s).map(Self)
            }
        }
    };
}

define_id!(TrackId, "Unique identifier for a mixer/arrangement track or bus.");
define_id!(ClipId, "Unique identifier for a symbolic or audio clip.");
define_id!(NoteId, "Unique identifier for a semantic MIDI note inside a clip.");
define_id!(DspNodeId, "Unique identifier for a native DSP slot or graph node.");
define_id!(ConstraintId, "Unique identifier for a cross-track semantic constraint.");
define_id!(SectionId, "Unique identifier for a musical form section marker.");
define_id!(ChordEventId, "Unique identifier for a chord event on the global chord track.");
define_id!(PluginInstanceId, "Unique identifier for an external VST3 plugin instance.");
