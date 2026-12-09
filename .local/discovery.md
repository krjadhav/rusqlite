# After “Table full,” the same file took 318 more rows

On a fresh database, I inserted ascending even IDs until the engine refused one. It accepted 384 rows and rejected ID 768 with `Error: Table full.` I closed the file, reopened it, and tried odd IDs. Another 318 rows fit. The file had 100 data pages before the second pass and 100 afterward. Changing just the order of the first batch also changed how many rows the file could eventually hold.

| Order of even IDs | Rows at first refusal | Leaf pages | Odd IDs accepted afterward | Final rows |
| --- | ---: | ---: | ---: | ---: |
| Ascending | 384 | 54 | 318 | 702 |
| Descending | 384 | 54 | 318 | 702 |
| Stride 53 | 634 | 71 | 289 | 923 |

Each run offered the same 1,009 even IDs from 0 through 2,016, with identical username and email values. The stride run visited ID `2 × ((53 × i) mod 1009)` at step `i`, starting at zero. I located the first refusal in each sequence, replayed through that refusal in a fresh file, then offered all 1,009 odd IDs from 1 through 2,017 in ascending order. A final reopen and ordered scan checked every accepted ID against the insert replies.

A leaf has room for 13 rows. When an ascending insert brings its count to 14, the tree divides the rows seven and seven. Subsequent ascending IDs go to the right, leaving six unused slots in the leaf on the left. By the first refusal, the ascending run had 53 such leaves and one full leaf. The odd IDs could reach all 53, filling exactly 53 × 6 slots. A retry with a larger even ID would keep landing in the full rightmost leaf.

The stride run exposes a second cost. Its 71 leaves left 29 pages for internal nodes, compared with 46 internal pages in the ascending run. Once the odd inserts filled every leaf, those 17 extra leaves accounted for the entire 221-row difference. These counts describe three deterministic workloads under the current split rules. They measure neither a universal row limit nor the average capacity under random insertion.

Reproduce the table with `cargo test --locked full_table_can_fill_other_leaves -- --nocapture`. The test reads the page count from `.dbinfo` and counts leaves in `.btree`, so the explanation can be checked through the same CLI that reported the refusal.

## v3.1.0 — asymmetric split

The prototype accepted 702 ascending even IDs before the first refusal, up from 384 (+318, or 82.8%). Both versions used 54 leaves. Keeping the previous 13 rows together filled all 54 leaves by the first refusal.

The measurements below stop at the first refused even ID. File size includes the 4,096-byte header page. The final column counts subsequent successful odd inserts from the same backfill pass used in round 1.

| Split policy | Workload | Rows accepted | Leaves used | Internal pages | File size (bytes) | Odd backfill |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| v3.0.1 | Ascending | 384 | 54 | 46 | 413,696 | 318 |
| Prototype | Ascending | 702 | 54 | 46 | 413,696 | 0 |
| v3.0.1 | Descending | 384 | 54 | 46 | 413,696 | 318 |
| Prototype | Descending | 384 | 54 | 46 | 413,696 | 318 |
| v3.0.1 | Stride 53 | 634 | 71 | 29 | 413,696 | 289 |
| Prototype | Stride 53 | 628 | 70 | 29 | 409,600 | 295 |

Stride 53 starts with 20 ascending even IDs (0, 106, …, 2014) before wrapping to 102. Insert 14 therefore splits the root leaf 13/1. At first refusal, the prototype had used 99 data pages. The remaining page could not accommodate that split cascade. Later backfill could use it, bringing the file to 413,696 bytes and the total to 923 rows, the same final count as v3.0.1. Backfill added the 71st leaf and filled all 71 leaves to 13 rows each.

## v3.2.0 — quickbalance branches and descending edges

| Workload | v3.1.0 rows at first refusal | v3.2.0 rows at first refusal | v3.2.0 leaves | v3.2.0 internal pages | Odd backfill |
| --- | ---: | ---: | ---: | ---: | ---: |
| Ascending | 702 | 949 | 73 | 27 | 0 |
| Descending | 384 | 949 | 73 | 27 | 0 |
| Stride 53 | 628 | 628 | 70 | 29 | 295 |

Both monotonic runs filled 73 leaves with 13 rows each. At four children per branch, those leaves need at least 19 parents, then 5 grandparents, then 2 branches under 1 root. The measured tree meets that minimum of 27 internal pages. The next insert needs a 74th leaf and would exceed the 100-data-page cap. The hypothesized 81 leaves would need 21 + 6 + 2 + 1 = 30 internal pages, or 111 data pages in total.

Stride 53 again reached its first refusal with 99 pages. Odd backfill used the remaining page and brought the total to 923 rows. In each workload, reopening validated the tree and an ordered scan matched every accepted key.

## v3.2.1 — unary-branch load safety

Quickbalance cascades create the new shape: when a rightmost branch split pushes a fifth child up, the new right sibling owns exactly one child and zero keys. Descending cascades mirror this on the left edge. The shape is transient in count — a later leaf split under a unary branch gives it a key — but at the 949-row pack point two unary branches persist on disk, so the loader must treat them as a first-class input.

The decoder derives a branch's child count from its key count: n keys mean n slot children plus the rightmost pointer. Tests now pin the adversarial cases around that rule:

- A zero-key branch whose dead slot area carries two extra child pointers loads only as unary; the pages those pointers reference fail the reachability check (`unreachable page`).
- A one-key branch storing a hidden third pointer in the next slot is rejected the same way, and an out-of-range child reference fails with `invalid child reference`.
- A zero-key root never reaches the tree walk: the decoder rejects it as `invalid branch size`. The write path cannot produce one either — a fresh root is only created with two children, verified against the persisted root page of the packed tree.
- A genuine unary branch produced by 949 ascending inserts reopens, scans back all 949 rows in order, and shows both unary branches in `.btree`.

The byte-flip probe took the persisted unary branch page (page 89 of the packed file) and flipped one bit at each of the first 128 byte offsets, twice per offset: once raw, where all 128 flips die at the per-page checksum, and once re-sealed with a valid CRC32C so the mutation reaches the decoder. Of the 128 resealed flips, 14 were rejected cleanly and 114 still loaded — those landed in slot bytes the decoder ignores for a zero-key branch. Total: 256 probes, 0 panics, 0 crashes, and every rejected file was left byte-identical on disk.

## v3.3.0 — SQLite differential

I fed the same three workloads to real SQLite (rusqlite 0.31, bundled SQLite, 4,096-byte pages) under the same storage budget. Our engine caps a file at one header page plus 100 data pages; SQLite's page 1 doubles as the schema root, so the matching budget is `PRAGMA page_count <= 101`. Each run polls `page_count` after every insert and un-counts the insert that first exceeds the cap. The first 1,009 keys replay the identical sequences from `full_table_can_fill_other_leaves` (same `u`/`e` payloads); since SQLite never came close to the budget on them, each run then extends the same pattern over successive 2,018-wide key bands until the budget bites.

| Workload | Our first refusal | SQLite rows at ≤101 pages | Δ | Likely driver |
| --- | ---: | ---: | ---: | --- |
| Ascending | 949 | 34,350 | +33,401 | Cell size: ~10-byte cells vs our fixed 293-byte cell |
| Descending | 949 | 32,968 | +32,019 | Cell size, plus ~5% slack from `balance_nonroot` splits |
| Stride 53 | 628 | 31,433 | +30,805 | Cell size, plus ~10% redistribution slack |

The identical 1,009-key sequences use 5 SQLite pages. At the budget, SQLite's tree is flat: one internal root over 99–100 leaves, with 347–365 rows in the fullest leaf against our 13. Fill factor, measured by `dbstat` as used bytes over page bytes across leaves: 99.8% ascending, 94.8% descending, 90.3% stride 53. Our slot fill at first refusal is 100% (73 × 13) on both monotonic runs and 69% (628 of 70 × 13) on stride 53.

Two readings. On capacity the comparison is not close and cannot be: the fixed 293-byte cell caps every leaf at 13 rows, so SQLite holds roughly 28× more of these rows in the same 100 pages regardless of balance logic. On balance logic the picture is mixed. SQLite's append fast path reaches 99.8% byte fill on ascending, matching our 100% slot fill; on descending its generic `balance_nonroot` leaves ~5% slack where our descending quickbalance packs leaves completely; on scattered inserts SQLite redistributes across neighbours and still keeps 90% byte fill where our quickbalance strands 31% of leaf slots. The capacity gap is a format decision, not a balancing one; the stride gap is the one place both effects stack against us.

Reproduce with `cargo test --locked differential -- --nocapture`. The test runs on every build (0.2 s) and asserts the invariants: the identical 1,009 rows always fit, SQLite accepts strictly more rows than our first refusal on every workload, and the budget cap holds.

## v3.5.0 — lazy page loading

Opening a 900-row database dropped from 167 µs to 27 µs (SQLite: 49 µs) because `Pager::open` now reads only the header page and CRC-verifies each data page on first touch, and `TableReader` decodes leaves as a scan reaches them instead of building a `Vec<Row>` up front. The split: reads go through the lazy `TableReader`; writes keep an eager `Table::load_from` because the balancer reserves split cascades against resident nodes — and insert did not collapse (115 µs vs 125 µs at 900 rows, noise). The honest cost shows in `scan`: the old 21× "win" was an artifact of scanning pre-decoded rows, and the like-for-like lazy scan lands at SQLite parity (36.7 vs 34.3 µs); open + full scan still improved ~169 µs → ~64 µs, and a 10-row partial scan of the 900-row DB beats SQLite 33 µs to 51 µs. Lifting the reader-side 100-page cap changed no existing test — first-refusal counts are byte-identical — confirming the cap only ever bounded the eager slurp's memory footprint, never correctness. Numbers: `.local/perf_baseline_v3_5.md`.
