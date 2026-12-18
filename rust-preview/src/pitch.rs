use crate::{
    metrics,
    solver::{self, Bin, Priority},
    Order, Request,
};
use serde_json::{json, Value};
#[path = "pitch_small.rs"]
mod small;
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
};

fn physical(o: &Order, p: u64) -> u64 {
    if o.start == 0 {
        o.length
    } else {
        o.length - o.start - o.end + 2 * p
    }
}

fn validate(r: &Request) -> Result<(), String> {
    let p = r.segment_size;
    if r.capacity % p != 0 {
        return Err("Pitch-mode roll length must be a multiple of the pitch.".into());
    }
    if r.offcuts.iter().any(|x| x % p != 0) {
        return Err("Pitch-mode offcuts must be multiples of the pitch.".into());
    }
    for o in &r.orders {
        if o.start == 0 && o.end == 0 {
            if o.length % p != 0 {
                return Err("Non-pitch order needs a special start/end specification.".into());
            }
        } else if o.start == 0
            || o.end == 0
            || o.start >= p
            || o.end >= p
            || o.length < o.start + o.end
            || (o.length - o.start - o.end) % p != 0
        {
            return Err("Special specification must satisfy length - start - end = a whole number of pitches.".into());
        }
        if physical(o, p) > r.capacity {
            return Err("成品加上兩端補位後超過新卷長度。".into());
        }
    }
    Ok(())
}

// Keep order IDs until rendering. Equal physical lengths can have different ends.
#[derive(Clone)]
struct Chain {
    ids: Vec<usize>,
    size: u64,
}

// Each compatible extension replaces two exposed ends with one internal pitch.
// Searching backwards changes the order of assembly, never the product orientation.
fn chains(r: &Request, limit: u64, backward: bool, short: bool, balance: bool) -> Vec<Chain> {
    let p = r.segment_size;
    let mut left: Vec<_> = r.orders.iter().map(|o| o.quantity).collect();
    let mut result = vec![];
    let mut starts = BTreeSet::new();
    let mut links: BTreeMap<u64, BTreeSet<(u64, usize)>> = BTreeMap::new();
    let entry = |o: &Order| if backward { o.end } else { o.start };
    let exit = |o: &Order| if backward { o.start } else { o.end };
    for (i, o) in r.orders.iter().enumerate() {
        if o.start == 0 {
            continue;
        }
        let key = (physical(o, p), i);
        starts.insert(key);
        links.entry(entry(o)).or_default().insert(key);
    }
    while let Some(&(size, first)) = starts.last() {
        let mut chain = Chain { ids: vec![], size };
        let mut i = first;
        loop {
            let o = &r.orders[i];
            chain.ids.push(i);
            left[i] -= 1;
            if left[i] == 0 {
                let key = (physical(o, p), i);
                starts.remove(&key);
                links.get_mut(&entry(o)).unwrap().remove(&key);
            }
            if chain.size >= limit {
                break;
            }
            let Some(options) = links.get(&(p - exit(o))) else {
                break;
            };
            let mut fits = options.range(..=(limit - chain.size + p, usize::MAX));
            let Some(&(length, next)) = (if short { fits.next() } else { fits.next_back() }) else {
                break;
            };
            // Reserve a scarce complement for the interior of a later chain
            // when it could only be the final piece of this one.
            if balance
                && i == first
                && next != i
                && left[i] >= left[next]
                && exit(&r.orders[next]) + entry(o) == p
                && chain.size + length + size - 2 * p > limit
            {
                break;
            }
            i = next;
            chain.size += length - p;
        }
        if backward {
            chain.ids.reverse();
        }
        result.push(chain);
    }
    result
}

// Never trade an extra new roll for a smaller amount of scrap.
type Rank = (usize, u64, usize, Reverse<u64>, u64, VecKey);
type VecKey = (usize, Vec<Reverse<u64>>);
struct Plan {
    bins: Vec<Bin>,
    chains: Vec<Chain>,
    edge: u64,
    rank: Rank,
}

fn rank(bins: &[Bin], stock: usize, threshold: u64, edge: u64, n: usize) -> Rank {
    let s = solver::score(bins, stock, threshold);
    let mut tails: Vec<_> = bins
        .iter()
        .filter(|b| !b.items.is_empty() && b.remainder > 0 && b.remainder >= threshold)
        .map(|b| Reverse(b.remainder))
        .collect();
    tails.sort_unstable();
    (
        s.rolls,
        s.scrap + edge,
        s.scraps + n,
        s.consumed,
        s.new_tail,
        (tails.len(), tails),
    )
}

// Move a complete chain or ordinary piece out of a short-tail roll when
// both resulting tails can be reused. Never split a pitch sequence.
fn repair(bins: &mut [Bin], threshold: u64) {
    let mut available = BTreeSet::new();
    for (i, b) in bins.iter().enumerate() {
        if b.remainder >= threshold {
            available.insert((b.remainder, i));
        }
    }
    for i in 0..bins.len() {
        let rem = bins[i].remainder;
        if rem == 0 || rem >= threshold || bins[i].items.len() < 2 {
            continue;
        }
        for pos in 0..bins[i].items.len() {
            let k = bins[i].items[pos];
            if rem + k < threshold {
                continue;
            }
            let Some(&(space, j)) = available
                .range((k, 0)..=(k, usize::MAX))
                .next()
                .or_else(|| available.range((k.saturating_add(threshold), 0)..).next())
            else {
                continue;
            };
            available.remove(&(space, j));
            bins[i].items.remove(pos);
            bins[i].remainder += k;
            bins[j].items.push(k);
            bins[j].remainder -= k;
            available.insert((bins[i].remainder, i));
            if space > k {
                available.insert((space - k, j));
            }
            break;
        }
    }
}

// For small batches, try alternative assignments (including leaving a short
// offcut unused). Limit the number of new rolls to the best-fit solution.
struct Search {
    cap: u64,
    threshold: u64,
    stock: usize,
    max_bins: usize,
    remaining: usize,
    best: Option<(Rank, Vec<Bin>)>,
}
impl Search {
    fn place(&mut self, items: &[u64], bins: &mut Vec<Bin>) {
        if self.remaining == 0 {
            return;
        }
        self.remaining -= 1;
        let Some((&k, rest)) = items.split_first() else {
            let key = rank(bins, self.stock, self.threshold, 0, 0);
            if self.best.as_ref().is_none_or(|(prev, _)| key < *prev) {
                self.best = Some((key, bins.clone()));
            }
            return;
        };
        for i in 0..bins.len() {
            let room = bins[i].remainder;
            if room < k
                || (i >= self.stock && bins[self.stock..i].iter().any(|b| b.remainder == room))
            {
                continue;
            }
            bins[i].remainder -= k;
            bins[i].items.push(k);
            self.place(rest, bins);
            bins[i].items.pop();
            bins[i].remainder += k;
            if self.remaining == 0 {
                return;
            }
        }
        if bins.len() < self.max_bins {
            bins.push(Bin {
                capacity: self.cap,
                remainder: self.cap - k,
                items: vec![k],
            });
            self.place(rest, bins);
            bins.pop();
        }
    }
}

fn optimise(r: &Request, stock: &[u64]) -> Plan {
    let p = r.segment_size;
    let mut plain = vec![];
    let mut special = 0;
    for o in &r.orders {
        if o.start == 0 {
            plain.extend(std::iter::repeat_n(o.length, o.quantity))
        } else {
            special += o.length * o.quantity as u64
        }
    }
    let mut best = small::solve(r, stock);
    let available = stock.iter().sum::<u64>();
    let products = special + plain.iter().sum::<u64>();
    let mut seen = BTreeSet::new();
    let mut limits = vec![r.capacity];
    limits.extend(stock.iter().copied().filter(|&x| x < r.capacity).take(8));
    for k in 1..=12 {
        if k * p < r.capacity {
            limits.push(r.capacity - k * p)
        }
    }
    limits.push(p);
    let big = r.orders.iter().map(|o| o.quantity).sum::<usize>() + stock.len() > 5000;
    if big {
        limits.truncate(3)
    }
    for limit in limits {
        for (backward, short, balance) in [
            (false, false, true),
            (false, false, false),
            (true, false, false),
            (false, true, false),
            (true, true, false),
        ] {
            let blocks = chains(r, limit, backward, short, balance);
            let edge = blocks.iter().map(|b| b.size).sum::<u64>() - special;
            let lower_bound = (products + edge)
                .saturating_sub(available)
                .div_ceil(r.capacity) as usize;
            if best
                .as_ref()
                .is_some_and(|b| (lower_bound, edge) > (b.rank.0, b.rank.1))
            {
                continue;
            }
            let mut sizes: Vec<_> = blocks.iter().map(|c| c.size).collect();
            sizes.sort_unstable();
            if !seen.insert(sizes.clone()) {
                continue;
            }
            sizes.extend_from_slice(&plain);
            sizes.sort_unstable_by(|a, b| b.cmp(a));
            let mut consider = |mut bins: Vec<Bin>| {
                repair(&mut bins[stock.len()..], r.threshold);
                solver::concentrate(&mut bins, stock.len(), r.capacity);
                let key = rank(&bins, stock.len(), r.threshold, edge, blocks.len());
                if best.as_ref().is_none_or(|b| key < b.rank) {
                    best = Some(Plan {
                        bins,
                        chains: blocks.clone(),
                        edge,
                        rank: key,
                    });
                }
            };
            let greedy = solver::best_fit(&sizes, r.capacity, stock);
            if sizes.len() <= 24 && stock.len() <= 8 {
                let mut search = Search {
                    cap: r.capacity,
                    threshold: r.threshold,
                    stock: stock.len(),
                    max_bins: greedy.len(),
                    remaining: 20_000,
                    best: None,
                };
                let mut bins = solver::best_fit(&[], r.capacity, stock);
                search.place(&sizes, &mut bins);
                if let Some((_, bins)) = search.best {
                    consider(bins)
                }
            }
            consider(greedy);
            for priority in [
                Priority::Longest,
                Priority::RemainingDemand,
                Priority::Shortest,
            ] {
                consider(solver::fill(&sizes, r.capacity, stock, priority));
            }
        }
    }
    best.unwrap()
}

#[derive(Default)]
struct Details {
    full: u64,
    pairs: BTreeMap<(u64, u64), usize>,
    singles: BTreeMap<u64, usize>,
}
impl Details {
    fn pairs(&self) -> Vec<Value> {
        self.pairs
            .iter()
            .map(|(&(l, r), &n)| json!({"left":l,"right":r,"count":n}))
            .collect()
    }
    fn count(&self) -> usize {
        self.pairs.values().sum()
    }
    fn add(&mut self, other: &Self) {
        self.full += other.full;
        for (&(l, r), &n) in &other.pairs {
            *self.pairs.entry((l.min(r), l.max(r))).or_default() += n
        }
        for (&v, &n) in &other.singles {
            *self.singles.entry(v).or_default() += n
        }
    }
}

fn render(
    r: &Request,
    b: &Bin,
    by_size: &mut BTreeMap<u64, Vec<Chain>>,
    total: &mut Details,
) -> Value {
    let p = r.segment_size;
    let mut d = Details::default();
    let mut items = vec![];
    let mut layout = vec![];
    let mut sequences = vec![];
    let mut edge = 0;
    for &size in &b.items {
        if let Some(chain) = by_size.get_mut(&size).and_then(Vec::pop) {
            let start = r.orders[chain.ids[0]].start;
            let end = r.orders[*chain.ids.last().unwrap()].end;
            for v in [start, end] {
                *d.singles.entry(v).or_default() += 1
            }
            let (left, right) = (p - start, p - end);
            edge += left + right;
            layout.push(json!({"kind":"edgeScrap","length":left}));
            let from = items.len();
            for &id in &chain.ids {
                let o = &r.orders[id];
                items.push(o.length);
                d.full += (o.length - o.start - o.end) / p;
                layout.push(json!({"kind":"product","length":o.length}));
            }
            for w in chain.ids.windows(2) {
                let pair = (r.orders[w[0]].end, r.orders[w[1]].start);
                debug_assert_eq!(pair.0 + pair.1, p);
                *d.pairs.entry(pair).or_default() += 1;
            }
            layout.push(json!({"kind":"edgeScrap","length":right}));
            sequences.push(json!({"items":&items[from..],"leftScrap":left,"rightScrap":right,"edgeScrap":left+right}));
        } else {
            items.push(size);
            d.full += size / p;
            layout.push(json!({"kind":"product","length":size}));
        }
    }
    total.add(&d);
    let used = b.capacity - b.remainder;
    let singles: Vec<_> = d
        .singles
        .iter()
        .map(|(v, n)| json!({"value":v,"count":n}))
        .collect();
    json!({"capacity":b.capacity,"used":used,"remainder":b.remainder,"productLength":used-edge,
        "edgeScrap":edge,"pairedSections":d.count(),"regularSections":used/p-d.count() as u64,
        "fullSections":d.full,"pairDetails":d.pairs(),"singleDetails":singles,"items":items,
        "sequenceDetails":sequences,"layoutSegments":layout})
}

fn summary(plan: &Plan, n: usize, t: u64) -> Value {
    let mut s = metrics(&plan.bins, n, t);
    s["deadScrapLength"] = json!(plan.rank.1);
    s["deadScrapCount"] = json!(plan.rank.2);
    s
}

pub fn calculate(r: &Request) -> Result<Value, String> {
    validate(r)?;
    let p = r.segment_size;
    let n = r.offcuts.len();
    let plan = optimise(r, &r.offcuts);
    let mut s = summary(&plan, n, r.threshold);
    s["baseline"] = if n == 0 {
        s.clone()
    } else {
        summary(&optimise(r, &[]), 0, r.threshold)
    };
    s["orderLength"] = json!(r
        .orders
        .iter()
        .map(|o| o.length * o.quantity as u64)
        .sum::<u64>());
    s["itemCount"] = json!(r.orders.iter().map(|o| o.quantity).sum::<usize>());
    s["moves"] = json!(0);
    s["swaps"] = json!(0);
    s["sectionMode"] = json!(true);
    let mut by_size = BTreeMap::<_, Vec<_>>::new();
    for chain in plan.chains {
        by_size.entry(chain.size).or_default().push(chain)
    }
    let mut d = Details::default();
    let mut stock: Vec<_> = plan
        .bins
        .iter()
        .map(|b| render(r, b, &mut by_size, &mut d))
        .collect();
    let new = stock.split_off(n);
    let singles: Vec<_> = d
        .singles
        .iter()
        .map(|(&v, &n)| json!({"value":v,"count":n,"waste":(p-v)*n as u64}))
        .collect();
    debug_assert_eq!(
        plan.edge,
        d.singles
            .iter()
            .map(|(&v, &n)| (p - v) * n as u64)
            .sum::<u64>()
    );
    let section = json!({"segmentSize":p,"fullSections":d.full,"pairedSections":d.count(),
        "singleSections":d.singles.values().sum::<usize>(),"pairingSavings":p*d.count() as u64,
        "pairs":d.pairs(),"unpaired":singles});
    Ok(
        json!({"summary":s,"sectionPlan":section,"newBins":new,"productBins":new,"offcuts":stock,"productOffcuts":stock}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn request(
        rows: &[(u64, usize, u64, u64)],
        capacity: u64,
        offcuts: Vec<u64>,
    ) -> Request {
        Request {
            capacity,
            threshold: 150,
            segment_size: 50,
            offcuts,
            orders: rows
                .iter()
                .map(|&(length, quantity, start, end)| Order {
                    length,
                    quantity,
                    start,
                    end,
                })
                .collect(),
        }
    }
    pub(super) fn example() -> Request {
        request(
            &[
                (1350, 63, 0, 0),
                (1100, 63, 0, 0),
                (1050, 56, 0, 0),
                (1000, 135, 0, 0),
                (940, 75, 20, 20),
                (950, 75, 0, 0),
                (780, 13, 40, 40),
                (750, 12, 0, 0),
                (700, 12, 0, 0),
                (600, 13, 0, 0),
                (160, 63, 30, 30),
                (150, 63, 0, 0),
            ],
            5000,
            vec![],
        )
    }
    #[test]
    fn documented_order() {
        let out = calculate(&example()).unwrap();
        verify(&example(), &out);
        if let Ok(path) = std::env::var("PITCH_TEST_OUTPUT") {
            std::fs::write(path, out.to_string()).unwrap();
        }
        println!("{}", out["summary"]);
        assert_eq!(out["summary"]["itemCount"], 643);
        assert_eq!(out["summary"]["deadScrapLength"], 1330);
        assert_eq!(out["summary"]["newRolls"], 110);
        assert_eq!(out["sectionPlan"]["pairedSections"], 119);
    }

    pub(super) fn verify(r: &Request, out: &Value) {
        let p = r.segment_size;
        let mut expected = vec![];
        for o in &r.orders {
            expected.extend(std::iter::repeat_n(o.length, o.quantity));
        }
        let mut actual = vec![];
        let (mut scrap, mut joins) = (0, 0);
        let stock = out["offcuts"].as_array().unwrap();
        assert_eq!(stock.len(), r.offcuts.len());
        for (i, b) in stock
            .iter()
            .chain(out["newBins"].as_array().unwrap())
            .enumerate()
        {
            let cap = *r.offcuts.get(i).unwrap_or(&r.capacity);
            let mut used = 0;
            let mut edge = 0;
            let mut items = vec![];
            for seg in b["layoutSegments"].as_array().unwrap() {
                let n = seg["length"].as_u64().unwrap();
                used += n;
                if seg["kind"] == "product" {
                    items.push(n)
                } else {
                    edge += n
                }
            }
            assert_eq!(b["items"], json!(items));
            actual.extend(items);
            assert_eq!(b["capacity"], cap);
            assert_eq!(b["used"], used);
            assert_eq!(b["remainder"], cap - used);
            assert_eq!(b["edgeScrap"], edge);
            assert_eq!(b["productLength"], used - edge);
            assert_eq!(used % p, 0);
            if used > 0 && cap - used < r.threshold {
                scrap += cap - used
            }
            scrap += edge;
            for seq in b["sequenceDetails"].as_array().unwrap() {
                let mut prev = seq["leftScrap"].as_u64().unwrap();
                let list = seq["items"].as_array().unwrap();
                for length in list {
                    let o = r
                        .orders
                        .iter()
                        .find(|o| o.length == length.as_u64().unwrap() && o.start + prev == p)
                        .unwrap();
                    prev = o.end;
                }
                assert_eq!(seq["rightScrap"], p - prev);
                joins += list.len() - 1;
            }
        }
        actual.sort_unstable();
        expected.sort_unstable();
        assert_eq!(actual, expected);
        assert_eq!(out["summary"]["deadScrapLength"], scrap);
        assert_eq!(out["sectionPlan"]["pairedSections"], joins);
    }
    #[test]
    fn alternate_pitch_and_invalid_inputs() {
        let mut r = request(
            &[(130, 4, 10, 40), (110, 4, 40, 70), (80, 2, 0, 0)],
            800,
            vec![320, 80],
        );
        r.segment_size = 80;
        let out = calculate(&r).unwrap();
        verify(&r, &out);
        assert!(out["sectionPlan"]["pairedSections"].as_u64().unwrap() > 0);
        r.offcuts.push(75);
        assert!(calculate(&r).is_err());
        r.offcuts.clear();
        r.capacity = 799;
        assert!(calculate(&r).is_err());
        r.capacity = 800;
        r.orders[0].end = 0;
        assert!(calculate(&r).is_err());
        r.orders[0].end = 39;
        assert!(calculate(&r).is_err());
        r.orders[0].end = 40;
        r.orders[2].length = 81;
        assert!(calculate(&r).is_err());
    }
}

#[cfg(test)]
mod comparisons {
    use super::*;
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    fn cpp(r: &Request) -> Value {
        let mut input = format!(
            "{} {} {} {}\n",
            r.capacity,
            r.threshold,
            r.segment_size,
            r.orders.len()
        );
        for o in &r.orders {
            input.push_str(&format!(
                "{} {} {} {}\n",
                o.length, o.quantity, o.start, o.end
            ));
        }
        input.push_str(&format!("{}\n", r.offcuts.len()));
        for x in &r.offcuts {
            input.push_str(&format!("{x}\n"));
        }
        let mut child =
            Command::new("../desktop-react-cpp/native/build/Release/cutting_optimizer.exe")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        serde_json::from_slice(&out.stdout).unwrap()
    }
    fn generated(seed: u64) -> Request {
        let mut rows = vec![];
        for i in 0..3 + seed % 3 {
            let start = 10 * (1 + (seed + i) % 4);
            let end = 10 * (1 + (seed * 3 + 2 * i + 1) % 4);
            let length = 50 * (2 + (seed * 7 + i * 5) % 13) + start + end;
            rows.push((length, 1 + ((seed * 5 + 3 * i) % 6) as usize, start, end));
        }
        rows.push((250, 3, 0, 0));
        super::tests::request(
            &rows,
            1500 + 500 * (seed % 3),
            if seed % 2 == 0 {
                vec![]
            } else {
                vec![900, 650]
            },
        )
    }

    #[test]
    fn reduce_scrap_without_extra_rolls() {
        for (id, limit, scrap) in [
            (4, 3, 200),
            (8, 5, 550),
            (14, 4, 420),
            (16, 3, 250),
            (18, 3, 580),
        ] {
            let r = generated(id - 1);
            let out = calculate(&r).unwrap();
            super::tests::verify(&r, &out);
            assert!(
                out["summary"]["newRolls"].as_u64().unwrap() <= limit,
                "case {id}"
            );
            assert!(
                out["summary"]["deadScrapLength"].as_u64().unwrap() <= scrap,
                "case {id}"
            );
            if let Ok(dir) = std::env::var("PITCH_CASE_DIR") {
                let orders:Vec<_>=r.orders.iter().map(|o|json!({"length":o.length,"quantity":o.quantity,"start":o.start,"end":o.end})).collect();
                let snapshot = json!({"orders":orders,"capacity":r.capacity,"segmentSize":r.segment_size,"offcuts":r.offcuts,"threshold":r.threshold,"result":out});
                std::fs::write(
                    std::path::Path::new(&dir).join(format!("case-{id}.json")),
                    snapshot.to_string(),
                )
                .unwrap();
            }
        }
    }
    #[test]
    #[ignore = "Optional comparison with the separately built original executable"]
    fn compare_cpp() {
        let mut cases = vec![super::tests::example()];
        cases.extend((0..36).map(generated));

        let mut stats = [0; 3];
        for (i, r) in cases.iter().enumerate() {
            let old = cpp(r);
            let new = calculate(r).unwrap();
            super::tests::verify(r, &new);
            let key = |v: &Value| {
                let s = &v["summary"];
                let get = |k: &str| s[k].as_u64().unwrap();
                (
                    get("deadScrapLength"),
                    get("deadScrapCount"),
                    Reverse(get("offcutConsumed")),
                    get("newRolls"),
                    get("newRemainder"),
                    get("recoverableRemainderCount"),
                    Reverse(get("largestRecoverableRemainder")),
                )
            };
            let (a, b) = (key(&old), key(&new));
            assert!(b.3 <= a.3, "extra roll in case {i}");
            println!("{i} C++ {a:?} Rust {b:?}");
            stats[if b < a {
                0
            } else if b == a {
                1
            } else {
                2
            }] += 1;
            assert_eq!(old["summary"]["orderLength"], new["summary"]["orderLength"]);
        }
        println!("better tied worse {stats:?}");
    }
}
