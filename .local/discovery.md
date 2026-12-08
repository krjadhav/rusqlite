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
