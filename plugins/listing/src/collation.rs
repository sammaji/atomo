//! Locale-aware natural ordering of names (ICU4X collation with numeric ordering).
//!
//! Two strategies, switchable with `ATOMO_SORT_STRATEGY`:
//! - `keys` (default): a collation sort key per entry, computed once in parallel when
//!   the batch arrives; sorting and merging are then `memcmp`.
//! - `compare`: no keys; every comparison runs the collator. Less memory, more CPU.

use std::cmp::Ordering;

use icu_collator::preferences::CollationNumericOrdering;
use icu_collator::{Collator, CollatorBorrowed, CollatorPreferences};
use icu_locale_core::Locale;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Strategy {
    Keys,
    Compare,
}

impl Strategy {
    pub fn from_env() -> Self {
        match std::env::var("ATOMO_SORT_STRATEGY").as_deref() {
            Ok("compare") => Strategy::Compare,
            _ => Strategy::Keys,
        }
    }
}

pub struct Collation {
    collator: CollatorBorrowed<'static>,
    pub strategy: Strategy,
    pub locale: String,
}

impl Collation {
    pub fn new(locale: &str, strategy: Strategy) -> Self {
        let parsed: Locale = locale.parse().unwrap_or(Locale::UNKNOWN);
        let mut prefs = CollatorPreferences::from(&parsed);
        prefs.numeric_ordering = Some(CollationNumericOrdering::True);
        let collator =
            Collator::try_new(prefs, Default::default()).expect("compiled collation data");
        Self {
            collator,
            strategy,
            locale: parsed.to_string(),
        }
    }

    /// Locale from `ATOMO_LOCALE`, else `LANG` (`en_US.UTF-8` → `en-US`), else root.
    pub fn from_env() -> Self {
        let raw = std::env::var("ATOMO_LOCALE")
            .or_else(|_| std::env::var("LANG"))
            .unwrap_or_default();
        let tag = raw.split(['.', '@']).next().unwrap_or("").replace('_', "-");
        Self::new(
            if tag.is_empty() || tag == "C" || tag == "POSIX" {
                "und"
            } else {
                &tag
            },
            Strategy::from_env(),
        )
    }

    pub fn write_key(&self, name: &str, out: &mut Vec<u8>) {
        let Ok(()) = self.collator.write_sort_key_to(name, out);
    }

    pub fn compare(&self, a: &str, b: &str) -> Ordering {
        self.collator.compare(a, b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sorted(c: &Collation, names: &[&str]) -> Vec<String> {
        let mut v: Vec<&str> = names.to_vec();
        match c.strategy {
            Strategy::Compare => v.sort_by(|a, b| c.compare(a, b)),
            Strategy::Keys => v.sort_by_cached_key(|n| {
                let mut k = Vec::new();
                c.write_key(n, &mut k);
                k
            }),
        }
        v.into_iter().map(String::from).collect()
    }

    #[test]
    fn natural_and_locale_aware_both_strategies() {
        let input = [
            "file10.txt",
            "File2.txt",
            "file1.txt",
            "été",
            "ete",
            "Zebra",
            "apple",
            "IMG_0100",
            "IMG_99",
        ];
        for strategy in [Strategy::Keys, Strategy::Compare] {
            let c = Collation::new("en", strategy);
            assert_eq!(
                sorted(&c, &input),
                [
                    "apple",
                    "ete",
                    "été",
                    "file1.txt",
                    "File2.txt",
                    "file10.txt",
                    "IMG_99",
                    "IMG_0100",
                    "Zebra"
                ],
                "{strategy:?}"
            );
        }
    }
}
