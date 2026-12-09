//! Opt-in hashing microbenchmark, gated so the default build and test runs
//! never compile it:
//!
//! ```sh
//! cargo bench --locked --features hash-bench --bench hash_microbench
//! ```
//!
//! Measures crc32c (the current per-page checksum) against xxh3-64 on 4 KiB
//! pages, 10 M iterations each, and reports ns/byte, GiB/s, and an estimated
//! cycles/byte at the M3 Max's ~4.06 GHz boost clock.

#[cfg(feature = "hash-bench")]
fn main() {
    use std::hint::black_box;
    use std::time::Instant;
    use xxhash_rust::xxh3::xxh3_64;

    const PAGE: usize = 4096;
    const ITERS: u32 = 10_000_000;
    const BOOST_GHZ: f64 = 4.06;

    let mut page = [0u8; PAGE];
    for (i, byte) in page.iter_mut().enumerate() {
        *byte = (i as u8).wrapping_mul(31).wrapping_add(7);
    }
    let total_bytes = (PAGE as u64 * ITERS as u64) as f64;

    let report = |name: &str, elapsed: std::time::Duration| {
        let ns_per_byte = elapsed.as_nanos() as f64 / total_bytes;
        let gib_per_s = total_bytes / elapsed.as_secs_f64() / (1 << 30) as f64;
        let cycles_per_byte = ns_per_byte * BOOST_GHZ;
        println!(
            "{name:<8} {:>8.2} ns/byte  {gib_per_s:>7.2} GiB/s  ~{cycles_per_byte:.3} cycles/byte (at {BOOST_GHZ} GHz)",
            ns_per_byte * 1.0,
        );
    };

    // Warm up both paths so first-touch effects land outside the timers.
    black_box(crc32c::crc32c(black_box(&page)));
    black_box(xxh3_64(black_box(&page)));

    let start = Instant::now();
    let mut acc = 0u32;
    for _ in 0..ITERS {
        acc = acc.wrapping_add(crc32c::crc32c(black_box(&page)));
    }
    let crc_elapsed = start.elapsed();
    black_box(acc);

    let start = Instant::now();
    let mut acc = 0u64;
    for _ in 0..ITERS {
        acc = acc.wrapping_add(xxh3_64(black_box(&page)));
    }
    let xxh_elapsed = start.elapsed();
    black_box(acc);

    println!("hash microbench: {PAGE}-byte pages, {ITERS} iterations each");
    report("crc32c", crc_elapsed);
    report("xxh3-64", xxh_elapsed);
}

#[cfg(not(feature = "hash-bench"))]
fn main() {
    eprintln!("enable the `hash-bench` feature to run this benchmark");
}
