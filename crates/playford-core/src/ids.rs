//! Stable IDs (DESIGN §3.4).
//!
//! Every ID kind is a typed newtype over a `u64`, but all kinds are issued by one
//! counter, so an ID is unique across the whole score whatever its kind. That lets
//! annotations point at any object.
//!
//! The [`IdAllocator`] lives outside undo snapshots: undoing a step or rejecting a
//! preview never rewinds it, so an ID is never reused.

use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

macro_rules! id_type {
    ($(#[$meta:meta])* $name:ident, $prefix:literal) => {
        $(#[$meta])*
        #[derive(
            Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
        )]
        #[serde(transparent)]
        pub struct $name(pub u64);

        impl $name {
            pub fn raw(self) -> u64 {
                self.0
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, concat!($prefix, "{}"), self.0)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Debug::fmt(self, f)
            }
        }
    };
}

id_type!(
    /// A part (one instrument or player).
    PartId,
    "p"
);
id_type!(
    /// One staff of a part.
    StaffId,
    "s"
);
id_type!(
    /// A column of the shared measure grid.
    MeasureId,
    "m"
);
id_type!(
    /// A rest or a pitched event (one or more notes sounding together).
    EventId,
    "e"
);
id_type!(
    /// One note inside a pitched event.
    NoteId,
    "n"
);
id_type!(
    /// A tuplet group.
    TupletId,
    "t"
);
id_type!(
    /// A slur (DESIGN §3.7).
    SlurId,
    "sp"
);
id_type!(
    /// An annotation, such as a harmony span (DESIGN §3.9).
    AnnotationId,
    "a"
);

/// An ID of any kind, used where a result or a location can refer to anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AnyId {
    Part(PartId),
    Staff(StaffId),
    Measure(MeasureId),
    Event(EventId),
    Note(NoteId),
    Tuplet(TupletId),
    Slur(SlurId),
    Annotation(AnnotationId),
}

impl AnyId {
    pub fn raw(self) -> u64 {
        match self {
            AnyId::Part(i) => i.0,
            AnyId::Staff(i) => i.0,
            AnyId::Measure(i) => i.0,
            AnyId::Event(i) => i.0,
            AnyId::Note(i) => i.0,
            AnyId::Tuplet(i) => i.0,
            AnyId::Slur(i) => i.0,
            AnyId::Annotation(i) => i.0,
        }
    }
}

impl fmt::Display for AnyId {
    /// As the ID's own kind writes it: "e12", "n13".
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AnyId::Part(i) => i.fmt(f),
            AnyId::Staff(i) => i.fmt(f),
            AnyId::Measure(i) => i.fmt(f),
            AnyId::Event(i) => i.fmt(f),
            AnyId::Note(i) => i.fmt(f),
            AnyId::Tuplet(i) => i.fmt(f),
            AnyId::Slur(i) => i.fmt(f),
            AnyId::Annotation(i) => i.fmt(f),
        }
    }
}

/// Issues IDs from one monotonic counter. IDs start at 1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdAllocator {
    next: u64,
}

impl Default for IdAllocator {
    fn default() -> Self {
        Self { next: 1 }
    }
}

impl IdAllocator {
    /// Resume from a saved counter value (the next ID to issue).
    pub fn starting_at(next: u64) -> Self {
        Self { next: next.max(1) }
    }

    /// The next ID that will be issued. Every issued ID is smaller.
    pub fn peek(&self) -> u64 {
        self.next
    }

    fn take(&mut self) -> u64 {
        let id = self.next;
        self.next = self.next.checked_add(1).expect("ID space exhausted");
        id
    }

    pub fn part(&mut self) -> PartId {
        PartId(self.take())
    }
    pub fn staff(&mut self) -> StaffId {
        StaffId(self.take())
    }
    pub fn measure(&mut self) -> MeasureId {
        MeasureId(self.take())
    }
    pub fn event(&mut self) -> EventId {
        EventId(self.take())
    }
    pub fn note(&mut self) -> NoteId {
        NoteId(self.take())
    }
    pub fn tuplet(&mut self) -> TupletId {
        TupletId(self.take())
    }

    pub fn slur(&mut self) -> SlurId {
        SlurId(self.take())
    }

    pub fn annotation(&mut self) -> AnnotationId {
        AnnotationId(self.take())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_across_kinds() {
        let mut ids = IdAllocator::default();
        let a = ids.part().raw();
        let b = ids.event().raw();
        let c = ids.note().raw();
        assert!(a < b && b < c);
    }

    #[test]
    fn ids_serialize_as_plain_numbers() {
        assert_eq!(serde_json::to_string(&EventId(42)).unwrap(), "42");
        assert_eq!(format!("{}", NoteId(7)), "n7");
    }
}
