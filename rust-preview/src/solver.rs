use std::cmp::Reverse;
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub struct Bin {
    pub capacity: u64,
    pub remainder: u64,
    pub items: Vec<u64>,
}

impl Bin {
    fn new(capacity: u64) -> Self {
        Self {
            capacity,
            remainder: capacity,
            items: vec![],
        }
    }
    fn cut(&mut self, item: u64) {
        self.remainder -= item;
        self.items.push(item);
    }
}

#[derive(Default, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Score {
    pub rolls: usize,
    pub scrap: u64,
    pub scraps: usize,
    pub consumed: Reverse<u64>,
    pub new_tail: u64,
    pub tails: usize,
    pub largest: Reverse<u64>,
}

pub fn score(plan: &[Bin], stock: usize, threshold: u64) -> Score {
    let mut s = Score::default();
    for (i, b) in plan.iter().enumerate() {
        if b.items.is_empty() {
            continue;
        }
        if i < stock {
            s.consumed.0 += b.capacity - b.remainder
        } else {
            s.rolls += 1;
            s.new_tail += b.remainder
        }
        if b.remainder == 0 {
            continue;
        }
        if b.remainder < threshold {
            s.scrap += b.remainder;
            s.scraps += 1;
        } else {
            s.tails += 1;
            s.largest.0 = s.largest.0.max(b.remainder);
        }
    }
    s
}

// Best fit with a sorted index of available space.
pub(super) fn best_fit(items: &[u64], cap: u64, stock: &[u64]) -> Vec<Bin> {
    let mut bins: Vec<_> = stock.iter().copied().map(Bin::new).collect();
    let mut space = std::collections::BTreeSet::new();
    for (i, &length) in stock.iter().enumerate() {
        space.insert((length, i));
    }
    for &item in items {
        let i = if let Some(key) = space.range((item, 0)..).next().copied() {
            space.remove(&key);
            key.1
        } else {
            bins.push(Bin::new(cap));
            bins.len() - 1
        };
        bins[i].cut(item);
        space.insert((bins[i].remainder, i));
    }
    bins
}

// Fill one roll at a time. Bounded subset sum uses the common length unit
// and a shared work budget. Greedy fill handles large or irregular orders.
#[derive(Clone, Copy)]
pub(super) enum Priority {
    Longest,
    Shortest,
    RemainingDemand,
}

pub(super) fn fill(items: &[u64], cap: u64, stock: &[u64], priority: Priority) -> Vec<Bin> {
    let mut counts = BTreeMap::new();
    let mut unit = 0;
    for &item in items {
        *counts.entry(item).or_insert(0usize) += 1;
        let mut x = item;
        while x != 0 {
            (unit, x) = (x, unit % x);
        }
    }
    let mut bins = Vec::new();
    let mut budget = 8_000_000;
    for length in stock.iter().copied().chain(std::iter::repeat(cap)) {
        if counts.is_empty() && bins.len() >= stock.len() {
            break;
        }
        let mut b = Bin::new(length);
        let n = (length / unit) as usize;
        if n > 0 && n <= 20_000 && n * counts.len() <= budget {
            let mut prev = vec![0usize; n + 1];
            let mut keys: Vec<_> = counts.range(..=length).map(|(&k, _)| k).collect();
            match priority {
                Priority::Longest => keys.reverse(),
                Priority::Shortest => (),
                Priority::RemainingDemand => {
                    keys.sort_by_cached_key(|&k| Reverse((k * counts[&k] as u64, k)))
                }
            }
            'search: for k in keys {
                let step = (k / unit) as usize;
                for _ in 0..counts[&k].min(n / step) {
                    if budget < n {
                        break 'search;
                    }
                    budget -= n;
                    for j in (step..=n).rev() {
                        if prev[j] == 0 && (j == step || prev[j - step] != 0) {
                            prev[j] = step;
                        }
                    }
                    if prev[n] != 0 {
                        break 'search;
                    }
                }
            }
            let mut j = prev.iter().rposition(|&v| v != 0).unwrap_or(0);
            while j > 0 {
                let k = prev[j] as u64 * unit;
                b.cut(k);
                *counts.get_mut(&k).unwrap() -= 1;
                if counts[&k] == 0 {
                    counts.remove(&k);
                }
                j -= prev[j];
            }
        }
        while let Some((&k, _)) = counts.range(..=b.remainder).next_back() {
            b.cut(k);
            *counts.get_mut(&k).unwrap() -= 1;
            if counts[&k] == 0 {
                counts.remove(&k);
            }
        }
        bins.push(b);
    }
    bins
}

fn initial_plan(items: &[u64], cap: u64, threshold: u64, stock: &[u64]) -> Vec<Bin> {
    // Caller supplies descending lengths, all of which fit a new roll.
    let mut best = best_fit(items, cap, stock);
    let mut rank = score(&best, stock.len(), threshold);
    for priority in [Priority::Longest, Priority::Shortest] {
        let candidate = fill(items, cap, stock, priority);
        let next = score(&candidate, stock.len(), threshold);
        if next < rank {
            best = candidate;
            rank = next;
        }
    }
    // Repack two partially filled new rolls to concentrate short tails.
    let mut partial: Vec<_> = (stock.len()..best.len())
        .filter(|&i| best[i].remainder > 0)
        .collect();
    partial.sort_unstable_by_key(|&i| best[i].remainder);
    if let Some(&last) = partial.last() {
        for &i in partial.iter().take(64) {
            if i == last || best[last].remainder == 0 {
                break;
            }
            let pair = [best[i].clone(), best[last].clone()];
            let merged: Vec<_> = pair.iter().flat_map(|b| b.items.iter().copied()).collect();
            if merged.len() > 256 {
                continue;
            }
            let mut packed = fill(&merged, cap, &[], Priority::Longest);
            // A perfect fill may be impossible. Move one cut instead so both
            // remaining lengths can be reused.
            if pair[0].remainder < threshold && pair[1].remainder >= threshold {
                if let Some(pos) = pair[0].items.iter().position(|&k| {
                    k + pair[0].remainder >= threshold
                        && k <= pair[1].remainder
                        && (k == pair[1].remainder || pair[1].remainder - k >= threshold)
                }) {
                    let mut moved = pair.to_vec();
                    let k = moved[0].items.remove(pos);
                    moved[0].remainder += k;
                    moved[1].cut(k);
                    if moved[0].items.is_empty() {
                        moved.remove(0);
                    }
                    if score(&moved, 0, threshold) < score(&packed, 0, threshold) {
                        packed = moved;
                    }
                }
            }
            if packed.len() <= 2 && score(&packed, 0, threshold) < score(&pair, 0, threshold) {
                best[i] = packed.remove(0);
                best[last] = packed.pop().unwrap_or_else(|| Bin::new(cap));
            }
        }
    }
    if let Some(&last) = partial.last() {
        if best[last].items.is_empty() {
            best.remove(last);
        }
    }
    best
}

pub fn solve(items: &[u64], cap: u64, threshold: u64, stock: &[u64]) -> Vec<Bin> {
    let mut best = initial_plan(items, cap, threshold, stock);
    concentrate(&mut best, stock.len(), cap);
    let rank = score(&best, stock.len(), threshold);
    if rank.scrap > 0 || rank.tails > 1 {
        let mut candidate = fill(items, cap, stock, Priority::RemainingDemand);
        concentrate(&mut candidate, stock.len(), cap);
        if score(&candidate, stock.len(), threshold) < rank {
            best = candidate;
        }
    }
    best
}

// Reserve the combined tail on one roll. Only accept complete assignments.
// Equal remaining capacities lead to equivalent branches.
fn assign(items: &[u64], bins: &mut [Bin], budget: &mut usize) -> bool {
    let Some((&item, rest)) = items.split_first() else {
        return true;
    };
    if *budget == 0 {
        return false;
    }
    *budget -= 1;
    for i in 0..bins.len() {
        let room = bins[i].remainder;
        if room < item || bins[..i].iter().any(|b| b.remainder == room) {
            continue;
        }
        bins[i].cut(item);
        if assign(rest, bins, budget) {
            return true;
        }
        bins[i].items.pop();
        bins[i].remainder += item;
    }
    false
}

pub(super) fn concentrate(plan: &mut [Bin], stock: usize, cap: u64) {
    let mut partial: Vec<_> = (stock..plan.len())
        .filter(|&i| plan[i].remainder > 0)
        .collect();
    partial.sort_unstable_by_key(|&i| plan[i].remainder);
    if partial.len() < 2 {
        return;
    }
    let last = *partial.last().unwrap();
    // A full roll can supply a missing length even if the two tails alone
    // cannot be combined. Try one representative of each cutting pattern.
    let mut patterns = std::collections::BTreeSet::new();
    let donors: Vec<_> = (stock..plan.len())
        .filter(|&i| plan[i].remainder == 0 && plan[i].items.len() <= 32)
        .filter(|&i| patterns.insert(&plan[i].items))
        .take(24)
        .collect();
    let mut budget = 100_000;
    for &i in partial.iter().take(64) {
        if i == last || budget == 0 {
            break;
        }
        let tail = plan[i].remainder + plan[last].remainder;
        if tail >= cap || plan[i].items.len() + plan[last].items.len() > 48 {
            continue;
        }
        for donor in std::iter::once(None).chain(donors.iter().copied().map(Some)) {
            let mut indices = vec![last, i];
            indices.extend(donor);
            let mut items: Vec<_> = indices
                .iter()
                .flat_map(|&j| plan[j].items.iter().copied())
                .collect();
            items.sort_unstable_by(|a, b| b.cmp(a));
            let mut bins = vec![Bin::new(cap); indices.len()];
            bins[0].remainder -= tail;
            let mut limit = budget.min(3000);
            budget -= limit;
            let found = assign(&items, &mut bins, &mut limit);
            budget += limit;
            if found {
                bins[0].remainder += tail;
                for (j, b) in indices.into_iter().zip(bins) {
                    plan[j] = b;
                }
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn example() {
        let items: Vec<_> = [
            (1350, 43),
            (1100, 42),
            (1050, 114),
            (800, 9),
            (600, 9),
            (200, 33),
            (150, 34),
        ]
        .into_iter()
        .flat_map(|(k, n)| std::iter::repeat_n(k, n))
        .collect();
        let bins = solve(&items, 5000, 150, &[]);
        let result = score(&bins, 0, 150);
        println!("{result:?}");
        assert_eq!((result.rolls, result.scrap), (50, 0));
        assert_eq!((result.tails, result.largest.0), (1, 1750));
        assert_eq!(items.len(), 284);
        assert_eq!(bins.iter().map(|b| b.items.len()).sum::<usize>(), 284);
    }
    #[test]
    fn batch_orders() {
        // Seeded, repeated sizes exercise the choice of which cuts to save
        // for later rolls. Compare against the first preview's plan.
        let mut state = 42_u64;
        let mut next = || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            state >> 32
        };
        let (mut better, mut fewer_rolls, mut less_scrap, mut fewer_tails) = (0, 0, 0, 0);
        for case in 0..200 {
            let mut items = vec![];
            for _ in 0..(3 + next() % 8) {
                items.extend(std::iter::repeat_n(
                    50 * (1 + next() % 40),
                    1 + (next() % 40) as usize,
                ));
            }
            items.sort_unstable_by(|a, b| b.cmp(a));
            let stock: &[u64] = if case % 2 == 0 {
                &[]
            } else {
                &[2500, 1550, 700]
            };
            let baseline = initial_plan(&items, 5000, 150, stock);
            let plan = solve(&items, 5000, 150, stock);
            let before = score(&baseline, stock.len(), 150);
            let after = score(&plan, stock.len(), 150);
            assert!(after <= before, "case {case}: {before:?} -> {after:?}");
            better += usize::from(after < before);
            fewer_rolls += usize::from(after.rolls < before.rolls);
            less_scrap += usize::from(after.scrap < before.scrap);
            fewer_tails += usize::from(after.tails < before.tails);
            let mut actual = vec![];
            for (i, b) in plan.iter().enumerate() {
                assert_eq!(b.capacity, *stock.get(i).unwrap_or(&5000));
                assert_eq!(b.items.iter().sum::<u64>() + b.remainder, b.capacity);
                actual.extend_from_slice(&b.items);
            }
            actual.sort_unstable_by(|a, b| b.cmp(a));
            assert_eq!(actual, items);
        }
        println!("Batch improved {better}/200, fewer rolls {fewer_rolls}, less scrap {less_scrap}, fewer tails {fewer_tails}");
        assert!(better > 0);
    }

    #[test]
    fn conservation() {
        let mut improved = 0;
        for seed in 1..=500 {
            let mut items: Vec<_> = (0..seed % 40 + 1)
                .map(|i| 1 + (seed * 13 + i * 17) % 100)
                .collect();
            items.sort_unstable_by(|a, b| b.cmp(a));
            let stock = [125, 80, 50, 10];
            let bins = solve(&items, 100, 15, &stock);
            let before = score(&initial_plan(&items, 100, 15, &stock), stock.len(), 15);
            let after = score(&bins, stock.len(), 15);
            assert!(after <= before, "seed {seed}: {after:?} vs {before:?}");
            improved += usize::from(after < before);
            let mut actual = vec![];
            for (i, b) in bins.iter().enumerate() {
                assert_eq!(b.capacity, *stock.get(i).unwrap_or(&100));
                assert_eq!(b.items.iter().sum::<u64>() + b.remainder, b.capacity);
                actual.extend_from_slice(&b.items);
            }
            actual.sort_unstable_by(|a, b| b.cmp(a));
            assert_eq!(items, actual);
        }
        println!("Improved {improved}/500 plans");
    }
}
