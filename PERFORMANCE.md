# MonkeyRoam 0.18.0 performance

The search test asks a specific question. Once the index is in memory, how long does it take to find a single invoice by name, drive and extension? Two separate disk measurements show how long it takes to scan a folder and reload its saved index.

## Test setup

- [Public 0.18.0 source](https://github.com/SapeEpik/MonkeyRoam-Windows/tree/v0.18.0), optimized Rust test binary, x64 MSVC with the static C runtime.
- Windows 10 Pro x64, AMD Ryzen 7 3700X, 64 GB RAM.
- 11 consecutive runs with one test thread. Each row represents a new process. All runs are included. The median is the sixth sorted value in each column.

**Lookup.** The [search test](src/index_tests.rs) builds 1,000 virtual folders with 1,000 generated PDF names each. The timer starts after packing the index. It measures the query `D: invoice-0999-0999 ext:pdf`. The test verifies that the only result is `Invoice-0999-0999.pdf`. No PDF contents are read. Broad queries with many matches can take a different amount of time.

**Scan and reload.** The disk test creates 10,000 empty text files in a fresh temporary folder. It times reading the folder into the index, then saves the index and separately times loading it back. It checks both counts and tests a lookup after reloading. File creation and saving are outside the timers. The operating system can cache recently written data, so these results describe warm conditions.

These measurements exclude typing, drawing results and application startup. They do not predict ARM64 performance, network latency or battery life.

## Results in milliseconds

| Run | Lookup · 1M names | Scan · 10K files | Reload · 10K files |
| ---: | ---: | ---: | ---: |
| 1 | 2.2558 | 83.0466 | 10.4965 |
| 2 | 3.1215 | 57.6326 | 12.3245 |
| 3 | 2.2312 | 42.5852 | 9.0598 |
| 4 | 2.9143 | 16.6851 | 9.9494 |
| 5 | 3.8033 | 11.928 | 8.4392 |
| 6 | 3.7256 | 12.1874 | 9.6808 |
| 7 | 2.0061 | 11.2432 | 9.9196 |
| 8 | 2.3512 | 11.2984 | 9.8392 |
| 9 | 1.8112 | 10.318 | 10.6243 |
| 10 | 1.7318 | 18.4632 | 10.1896 |
| 11 | 3.055 | 12.5435 | 12.4794 |
| **Median** | **2.35** | **12.54** | **9.95** |

Scan times varied the most, from 10.32 to 83.05 ms. The first three runs were the slowest. We kept them in the median and did not isolate the cause of the variation.

## Repeat on Windows

Use the [build prerequisites](README.md#build-from-source) and a checkout of `v0.18.0`. In a fresh Developer PowerShell session at the repository root, run the following. The environment variable selects the larger disk test. The tests create and clean up their own sample data.

```powershell
$env:ORBIT_INDEX_BENCH = "1"
$env:RUSTFLAGS = "-C target-feature=+crt-static"
1..11 | ForEach-Object {
    cargo test --release --locked --bin Orbit -- packed_million_names disk_scan_and_restore --test-threads=1 --nocapture
    if ($LASTEXITCODE -ne 0) { throw "Benchmark failed on run $_" }
}
```

Record `unique query` from the million-name test and `scan` and `cache load` from the disk test. The disk test also prints its own separate, smaller query time. Use the individual timers for comparisons because the overall test duration includes setup and cleanup.
