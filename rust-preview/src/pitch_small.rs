//! Joint sequencing and packing for small pitch orders.
use super::*;

// A state is a mixed-radix encoding of the number of pieces of each type.
// For each multiset and final product, retain the shortest physical sequence.
// A shorter sequence never increases scrap: a new short tail costs at most
// the length saved in edge fillers. Future joins depend only on the last end.
struct Recipe {
    used: u64,
    product: u64,
    chains: usize,
    ids: Vec<usize>,
}

fn recipes(r: &Request, stride: &[usize], states: usize) -> Vec<Recipe> {
    let p = r.segment_size;
    let n = r.orders.len();
    let mut paths = vec![vec![(u64::MAX, 0usize); n]; states];
    let mut recipes = Vec::with_capacity(states);
    recipes.push(Recipe {
        used: 0,
        product: 0,
        chains: 0,
        ids: vec![],
    });
    for code in 1..states {
        for (i, o) in r.orders.iter().enumerate() {
            if code / stride[i] % (o.quantity + 1) == 0 {
                continue;
            }
            let prev = code - stride[i];
            let size = physical(o, p);
            paths[code][i] = if prev == 0 {
                (size, 0)
            } else {
                paths[prev]
                    .iter()
                    .enumerate()
                    .filter(|(_, x)| x.0 != u64::MAX)
                    .map(|(j, &(len, _))| {
                        let saving = if r.orders[j].end + o.start == p { p } else { 0 };
                        (len + size - saving, j)
                    })
                    .min()
                    .unwrap()
            };
        }
        let (mut i, &(used, _)) = paths[code]
            .iter()
            .enumerate()
            .min_by_key(|(_, v)| v.0)
            .unwrap();
        let mut ids = vec![];
        let mut state = code;
        let mut product = 0;
        let mut chains = 0;
        while state != 0 {
            ids.push(i);
            let o = &r.orders[i];
            product += o.length;
            let j = paths[state][i].1;
            state -= stride[i];
            if o.start != 0 && (state == 0 || r.orders[j].end + o.start != p) {
                chains += 1
            }
            i = j;
        }
        ids.reverse();
        recipes.push(Recipe {
            used,
            product,
            chains,
            ids,
        });
    }
    recipes
}

type Cost = (usize, u64, usize, Reverse<u64>, u64, usize, Reverse<u64>);

fn add(mut cost: Cost, recipe: &Recipe, cap: u64, threshold: u64, new: bool) -> Cost {
    if recipe.used == 0 {
        return cost;
    }
    let rem = cap - recipe.used;
    cost.1 += recipe.used - recipe.product;
    cost.2 += recipe.chains;
    if new {
        cost.0 += 1;
        cost.4 += rem
    } else {
        cost.3 .0 += recipe.used
    }
    if rem > 0 && rem < threshold {
        cost.1 += rem;
        cost.2 += 1
    } else if rem > 0 {
        cost.5 += 1;
        cost.6 .0 = cost.6 .0.max(rem)
    }
    cost
}

fn unpack(r: &Request, recipe: &Recipe, capacity: u64, chains: &mut Vec<Chain>) -> Bin {
    let mut items = vec![];
    let mut end = 0;
    for &id in &recipe.ids {
        let o = &r.orders[id];
        let size = physical(o, r.segment_size);
        if o.start == 0 {
            items.push(size);
        } else if end + o.start == r.segment_size {
            let chain = chains.last_mut().unwrap();
            chain.ids.push(id);
            chain.size += size - r.segment_size;
            *items.last_mut().unwrap() = chain.size;
        } else {
            items.push(size);
            chains.push(Chain {
                ids: vec![id],
                size,
            });
        }
        end = o.end;
    }
    Bin {
        capacity,
        remainder: capacity - recipe.used,
        items,
    }
}

pub(super) fn solve(r: &Request, stock: &[u64]) -> Option<Plan> {
    // Bound memory and the number of recipe comparisons before allocating.
    if stock.len() > 8 || r.orders.iter().map(|o| o.quantity).sum::<usize>() > 32 {
        return None;
    }
    let mut stride = vec![];
    let mut states = 1;
    let mut transitions = stock.len() + 1;
    for o in &r.orders {
        stride.push(states);
        states *= o.quantity + 1;
        transitions *= (o.quantity + 1) * (o.quantity + 2) / 2;
        if states > 10_000 || transitions > 12_000_000 {
            return None;
        }
    }
    let recipes = recipes(r, &stride, states);
    let mut costs = vec![Cost::default(); states * (stock.len() + 1)];
    let mut choices = vec![vec![0; states]; stock.len() + 1];
    let mut subsets = Vec::new();
    for code in 1..states {
        subsets.clear();
        subsets.push(0);
        for (o, &step) in r.orders.iter().zip(&stride) {
            let count = code / step % (o.quantity + 1);
            let base = subsets.len();
            for k in 1..=count {
                for i in 0..base {
                    subsets.push(subsets[i] + k * step)
                }
            }
        }
        // First solve with unlimited new rolls. Each further layer can use
        // one additional offcut, or skip it by selecting the empty recipe.
        for layer in 0..=stock.len() {
            let new = layer == 0;
            let cap = if new { r.capacity } else { stock[layer - 1] };
            let mut best = None;
            for &part in &subsets {
                if (new && part == 0) || recipes[part].used > cap {
                    continue;
                }
                let prev = if new { 0 } else { layer - 1 };
                let cost = add(
                    costs[prev * states + code - part],
                    &recipes[part],
                    cap,
                    r.threshold,
                    new,
                );
                if best.is_none_or(|old| cost < old) {
                    best = Some(cost);
                    choices[layer][code] = part;
                }
            }
            costs[layer * states + code] = best.unwrap();
        }
    }
    let mut code = states - 1;
    let mut bins = vec![];
    let mut chains = vec![];
    let mut edge = 0;
    let mut layer = stock.len();
    while layer > 0 || code > 0 {
        let part = choices[layer][code];
        let cap = if layer == 0 {
            r.capacity
        } else {
            layer -= 1;
            stock[layer]
        };
        let recipe = &recipes[part];
        bins.push(unpack(r, recipe, cap, &mut chains));
        edge += recipe.used - recipe.product;
        code -= part;
    }
    bins[..stock.len()].reverse();
    let rank = rank(&bins, stock.len(), r.threshold, edge, chains.len());
    Some(Plan {
        bins,
        chains,
        edge,
        rank,
    })
}
