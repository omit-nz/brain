//! The filters: named rules, each holding the notes it matches back from an audience. Every door
//! asks here what is held, so a filter in the list holds wherever one does.

use crate::frontmatter::Split;
use crate::no_ai::kept_from_ai;

/// Who a filter holds a note from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Audience {
    /// A model, whoever runs it.
    Model,
}

pub struct Filter {
    /// What the index and the record keep of a note it matches.
    pub name: &'static str,
    pub from: Audience,
    /// What it does with a note nobody has said anything of, as a person is told it.
    pub new_note: &'static str,
    /// Whether the note matches, or may: what cannot be told matches.
    matches: fn(&Split<'_>) -> bool,
}

pub const FILTERS: &[Filter] = &[Filter {
    name: "no-ai",
    from: Audience::Model,
    new_note: "a new note passes unless tagged",
    matches: kept_from_ai,
}];

/// The filters that match the note.
pub fn matching<'a>(split: &'a Split<'a>) -> impl Iterator<Item = &'static Filter> + 'a {
    FILTERS.iter().filter(move |f| (f.matches)(split))
}

/// Whether a filter that holds from `audience` matches the note.
pub fn held_from(split: &Split<'_>, audience: Audience) -> bool {
    matching(split).any(|f| f.from == audience)
}

/// The filter this brain knows by `name`.
pub fn filter_named(name: &str) -> Option<&'static Filter> {
    FILTERS.iter().find(|f| f.name == name)
}

/// `held_from` by the names of the filters kept with a note. One this brain does not know may hold
/// from anyone.
pub fn any_held_from(names: &[impl AsRef<str>], audience: Audience) -> bool {
    names
        .iter()
        .any(|name| filter_named(name.as_ref()).is_none_or(|f| f.from == audience))
}
