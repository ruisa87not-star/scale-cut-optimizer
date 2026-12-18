# Scale Cut Optimizer · Rust Preview 4

這是 Windows x64 開發預覽版，版本號為 `2.0.0-alpha.4`。[v1.7.0 正式版](../README.md#下載)仍可獨立使用。

Tauri 2 沿用 [React 介面](../desktop-react-cpp/src) 和 Excel 報表。一般排料、固定節距及端段對接都在 Rust 中執行。只有選用的原版對照測試需要 C++ 排料引擎。

## Build on Windows

Install the following prerequisites before building from the repository root.

- Windows x64 with Microsoft Edge WebView2 Runtime
- Visual Studio 2022 Build Tools in the default location, with Desktop development with C++ and the Windows SDK for MSVC linking
- Stable Rust for `x86_64-pc-windows-msvc` with Cargo
- Node.js 24 and Corepack with pnpm 10.11.0

```powershell
.\rust-preview\build.cmd
```

The script installs the locked frontend dependencies, builds the shared UI, runs the Rust tests and builds the executable. The output is `rust-preview\Scale Cut Optimizer - Rust Preview 4.exe`. The first build needs network access for dependencies.

## 如何選擇裁切方案

特殊節距模式優先選擇新卷數較少的方案。卷數相同時，先比較端段補位與短尾料的總長，再比較碎料數量、既有餘料使用量及餘料分布。這個順序有時會為了少開一卷而留下更多碎料。

小訂單會用動態規劃一起搜尋對接順序和每卷分配。搜尋上限為 32 件、8 段庫存、10,000 個數量組合及 1,200 萬次組合比較。超出任一上限時，改用多種對接順序與排料策略比較。大型訂單不保證全域最優或一定優於舊版。

## 回測

以下 5 組是 Preview 3 曾多開新卷的模擬訂單。兩版的節距均為 50，可回收門檻為 150，庫存餘料為 900 與 650 各一段。

| 測試編號 | 新卷長度 | 兩版新卷數 | v1.7.0 碎料 | Preview 4 碎料 |
| --- | ---: | ---: | ---: | ---: |
| 4 | 1,500 | 3 | 450 | 200 |
| 8 | 2,000 | 5 | 750 | 550 |
| 14 | 2,000 | 4 | 570 | 420 |
| 16 | 1,500 | 3 | 350 | 250 |
| 18 | 2,500 | 3 | 730 | 580 |
| 合計 | | 18 | 2,850 | 2,000 |

在 643 件範例和 36 組模擬訂單的本機對照中，沒有一組增加新卷。第 2 組少開 1 卷，碎料增加 50。第 26 組少開 2 卷，碎料增加 250。這些數字只代表該批測試。

完成首次建置後，在倉庫根目錄執行以下指令即可單獨驗證 5 組訂單。

```powershell
.\rust-preview\compile.cmd test --release --locked reduce_scrap_without_extra_rolls
```

若要重跑 37 組對照，先編譯原版引擎，再執行選用測試。原版搜尋有時間限制，結果可能因電腦負載而異。

```powershell
.\desktop-react-cpp\native\build-native.cmd
.\rust-preview\compile.cmd test --release --locked compare_cpp -- --ignored --nocapture
```
