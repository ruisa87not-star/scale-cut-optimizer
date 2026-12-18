#![windows_subsystem = "windows"]
mod pitch;
mod solver;
use serde::Deserialize;
use serde_json::{json, Value};
use solver::{score, solve, Bin};

#[derive(Deserialize)]
struct Order {
    length: u64,
    quantity: usize,
    #[serde(default)]
    start: u64,
    #[serde(default)]
    end: u64,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Request {
    capacity: u64,
    threshold: u64,
    segment_size: u64,
    orders: Vec<Order>,
    offcuts: Vec<u64>,
}

fn metrics(plan: &[Bin], stock: usize, threshold: u64) -> Value {
    let s = score(plan, stock, threshold);
    let used = plan[..stock].iter().filter(|b| !b.items.is_empty()).count();
    let reusable: u64 = plan
        .iter()
        .filter(|b| !b.items.is_empty() && b.remainder >= threshold)
        .map(|b| b.remainder)
        .sum();
    json!({"newRolls":s.rolls,"newRemainder":s.new_tail,"deadScrapLength":s.scrap,
        "deadScrapCount":s.scraps,"recoverableRemainder":reusable,"offcutConsumed":s.consumed.0,
        "offcutsUsed":used,"recoverableRemainderCount":s.tails,"largestRecoverableRemainder":s.largest.0})
}

fn bin(b: &Bin) -> Value {
    json!({"capacity":b.capacity,"remainder":b.remainder,"used":b.capacity-b.remainder,"items":b.items})
}

fn calculate(r: Request) -> Result<Value, String> {
    let valid = |n: u64| (1..=10_000_000_000).contains(&n);
    if !valid(r.capacity)
        || !valid(r.segment_size)
        || r.orders.is_empty()
        || r.offcuts.iter().any(|&x| !valid(x))
        || r.offcuts.len() > 100_000
    {
        return Err("請檢查新卷、節距及餘料長度。".into());
    }
    let mut items = Vec::new();
    for o in &r.orders {
        if !valid(o.length)
            || o.quantity == 0
            || o.quantity > 100_000 - items.len()
            || o.start > o.length
            || o.end > o.length
        {
            return Err("請檢查訂單規格，試用版最多支援 100,000 件。".into());
        }
        items.extend(std::iter::repeat_n(o.length, o.quantity));
    }
    if r.orders.iter().any(|o| o.start != 0 || o.end != 0) {
        return pitch::calculate(&r);
    }
    if items.iter().any(|&x| x > r.capacity) {
        return Err("An order length exceeds the new roll length.".into());
    }
    items.sort_unstable_by(|a, b| b.cmp(a));
    let count = r.offcuts.len();
    let plan = solve(&items, r.capacity, r.threshold, &r.offcuts);
    let mut summary = metrics(&plan, count, r.threshold);
    summary["baseline"] = if count == 0 {
        summary.clone()
    } else {
        metrics(&solve(&items, r.capacity, r.threshold, &[]), 0, r.threshold)
    };
    summary["orderLength"] = json!(items.iter().sum::<u64>());
    summary["itemCount"] = json!(items.len());
    summary["moves"] = json!(0);
    summary["swaps"] = json!(0);
    Ok(
        json!({"summary":summary,"newBins":plan[count..].iter().map(bin).collect::<Vec<_>>(),
        "offcuts":plan[..count].iter().map(bin).collect::<Vec<_>>()}),
    )
}

#[tauri::command]
async fn optimise(request: Request) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || calculate(request))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn save_workbook(request: tauri::ipc::Request<'_>) -> Result<Value, String> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("Invalid workbook".into());
    };
    let file = rfd::AsyncFileDialog::new()
        .add_filter("Excel", &["xlsx"])
        .set_file_name("cutting-stock-report.xlsx")
        .save_file()
        .await;
    let Some(file) = file else {
        return Ok(json!({"canceled":true}));
    };
    file.write(bytes).await.map_err(|e| e.to_string())?;
    Ok(json!({"canceled":false,"filePath":file.path()}))
}

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![optimise, save_workbook])
        .run(tauri::generate_context!())
        .expect("Tauri startup failed");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compare_offcuts() {
        for stock in [vec![600, 400], vec![800, 200], vec![1000, 300, 100]] {
            let r = Request {
                capacity: 1000,
                threshold: 150,
                segment_size: 50,
                orders: vec![
                    Order {
                        length: 600,
                        quantity: 3,
                        start: 0,
                        end: 0,
                    },
                    Order {
                        length: 400,
                        quantity: 3,
                        start: 0,
                        end: 0,
                    },
                ],
                offcuts: stock,
            };
            let expected = if r.offcuts == [800, 200] { 3 } else { 2 };
            let rust = calculate(r).unwrap();
            assert_eq!(rust["summary"]["newRolls"], expected);
            assert_eq!(rust["summary"]["baseline"]["newRolls"], 3);
            assert_eq!(rust["summary"]["orderLength"], 3000);
        }
    }
    #[test]
    fn sections() {
        let req = serde_json::from_value(json!({"capacity":5000,"threshold":150,"segmentSize":50,
            "orders":[{"length":160,"quantity":3,"start":30,"end":30},
                      {"length":940,"quantity":3,"start":20,"end":20}],"offcuts":[]}))
        .unwrap();
        let result = calculate(req).unwrap();
        assert_eq!(result["summary"]["sectionMode"], true);
        assert_eq!(result["summary"]["itemCount"], 6);
    }
}
