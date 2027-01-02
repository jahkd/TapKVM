//! One page of a long list (D272): the same rule for each route that has pages.

use serde::{Deserialize, Serialize};
use std::ops::Range;

/// The rows of a page when the caller does not say, and the most that it gets.
pub const ROWS: u32 = 200;
pub const MAX_ROWS: u32 = 1000;

/// `?offset=…&limit=…` of a route.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    #[serde(default)]
    pub offset: usize,
    #[serde(default)]
    pub limit: Option<u32>,
}

impl Page {
    /// The rows of this page in a list of `total`. After the end of a list that became shorter,
    /// it is the last page that has rows.
    pub fn of(self, total: usize) -> Range<usize> {
        let size = self.limit.unwrap_or(ROWS).clamp(1, MAX_ROWS) as usize;
        let start = if self.offset < total { self.offset } else { total.saturating_sub(1) / size * size };
        start..start.saturating_add(size).min(total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(offset: usize, limit: Option<u32>, total: usize) -> Range<usize> {
        Page { offset, limit }.of(total)
    }

    #[test]
    fn a_page_stays_in_the_list() {
        assert_eq!(page(0, Some(100), 250), 0..100);
        assert_eq!(page(200, Some(100), 250), 200..250);
        assert_eq!(page(300, Some(100), 250), 200..250, "the list became shorter");
        assert_eq!(page(200, Some(100), 200), 100..200);
        assert_eq!(page(500, Some(100), 0), 0..0);
        assert_eq!(page(usize::MAX, Some(u32::MAX), 5), 0..5);
    }

    #[test]
    fn nobody_gets_an_endless_page() {
        assert_eq!(page(0, None, 100_000).len(), ROWS as usize);
        assert_eq!(page(0, Some(u32::MAX), 100_000).len(), MAX_ROWS as usize);
        assert_eq!(page(0, Some(0), 10).len(), 1);
    }
}
