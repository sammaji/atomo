//! Ranking candidates for `ranked` extension points.

use atomo_kernel::Tier;

use super::{Associations, Priority, ResourceInfo, Selector, Specificity};

/// A contribution that can be ranked for a `ranked` extension point.
pub trait Rankable {
    /// The contribution ID that user associations name.
    fn id(&self) -> &str;
    fn selector(&self) -> &Selector;
    fn priority(&self) -> Priority {
        Priority::Default
    }
    /// The contributing plugin's tier; first-party (`core`) wins ties.
    fn tier(&self) -> Tier {
        Tier::Core
    }
}

/// A plain rankable candidate wrapping any value.
#[derive(Debug, Clone)]
pub struct Candidate<T> {
    pub id: String,
    pub selector: Selector,
    pub priority: Priority,
    pub tier: Tier,
    pub value: T,
}

impl<T> Rankable for Candidate<T> {
    fn id(&self) -> &str {
        &self.id
    }
    fn selector(&self) -> &Selector {
        &self.selector
    }
    fn priority(&self) -> Priority {
        self.priority
    }
    fn tier(&self) -> Tier {
        self.tier
    }
}

/// One ranked result: the winner is first, the rest are the "Open With…" alternatives.
#[derive(Debug)]
pub struct Ranked<'c, T> {
    pub candidate: &'c T,
    /// `None` when the candidate applies only because the user associated it.
    pub specificity: Option<Specificity>,
    /// Chosen by a user association.
    pub associated: bool,
}

impl<T> Clone for Ranked<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Ranked<'_, T> {}

/// Tie-break order for tiers: first-party plugins first.
pub fn tier_rank(tier: Tier) -> u8 {
    match tier {
        Tier::Core => 0,
        Tier::Verified => 1,
        Tier::Community => 2,
        Tier::Dev => 3,
    }
}

/// Rank candidates for one item. See [`rank_selection`].
pub fn rank<'c, T: Rankable>(
    candidates: &'c [T],
    item: &ResourceInfo,
    associations: &Associations,
) -> Vec<Ranked<'c, T>> {
    rank_selection(candidates, std::slice::from_ref(item), associations)
}

/// Rank the candidates applicable to a selection, winner first:
/// user association, then selector specificity, then `priority`, then tier, then
/// contribution order. Candidates whose selector doesn't match are dropped,
/// unless the user associated them: an explicit association is honored even if
/// the contribution's selector would not have matched.
pub fn rank_selection<'c, T: Rankable>(
    candidates: &'c [T],
    items: &[ResourceInfo],
    associations: &Associations,
) -> Vec<Ranked<'c, T>> {
    let associated = associations.lookup_all(items);
    let mut out: Vec<(usize, Ranked<'c, T>)> = candidates
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let specificity = c.selector().selection_specificity(items);
            let associated = associated == Some(c.id());
            (specificity.is_some() || associated).then_some((
                i,
                Ranked {
                    candidate: c,
                    specificity,
                    associated,
                },
            ))
        })
        .collect();
    out.sort_by(|(ia, a), (ib, b)| {
        b.associated
            .cmp(&a.associated)
            .then(b.specificity.cmp(&a.specificity))
            .then(a.candidate.priority().cmp(&b.candidate.priority()))
            .then(tier_rank(a.candidate.tier()).cmp(&tier_rank(b.candidate.tier())))
            .then(ia.cmp(ib))
    });
    out.into_iter().map(|(_, r)| r).collect()
}
