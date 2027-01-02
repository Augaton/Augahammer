//! One call that works for each tool whose arguments do not speak for themselves. An AI copies a call it has seen
//! far better than it fills a schema: several arguments depend on each other, and some are free objects.

/// A line is a tool and its arguments. A test of the editor runs all of them on a small map.
const EXAMPLES: &str = include_str!("examples.txt");

pub fn all() -> impl Iterator<Item = (&'static str, &'static str)> {
    EXAMPLES.lines().filter_map(|l| l.split_once(' '))
}

pub fn of(tool: &str) -> Option<&'static str> {
    all().find(|(name, _)| *name == tool).map(|(_, args)| args)
}
