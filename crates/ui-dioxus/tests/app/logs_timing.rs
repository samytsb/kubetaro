//! Timings of the log buffer of the Logs tab, at the largest buffer the app keeps (the
//! ring of 10 000 lines and 16 MB). Ignored by default; run in a release build:
//!
//! ```text
//! cargo test --offline --locked --release --test app logs_timing:: -- --ignored --nocapture
//! ```
//!
//! It prints: 100 000 lines appended in batches of 500 (as the host sends them), each
//! with its level read once and the counts, the level list and the matches of the search
//! kept as they arrive (the ring drops 90 000 of them on the way); a change of the
//! level filter; a keystroke of the search, ASCII and not, on 10 000 short lines and on
//! a full 16 MB ring of long lines (the walk of the buffer that a change of the search
//! costs, in the input handler); the matches the keys move through; the window of lines
//! drawn, one row per line and with Wrap on (the top of every line shown computed from
//! its columns). Each stays under its bound in a release build.

use std::time::{Duration, Instant};

use kd_api::detail::{LogLine, LogRing};
use kd_api::{Kind, ObjectKey};
use kd_ui_dioxus::logs::{LINE_HEIGHT, LevelFilter, LogBuffer, WrapGeometry, line_window, target};

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1_000.0
}

/// A line of a service, with errors, warnings and a stack trace now and then.
fn text(seq: u64) -> String {
    match seq % 50 {
        7 => format!("ERROR payment {seq} failed: upstream timeout after 30s"),
        8 => "java.lang.IllegalStateException: pool exhausted".to_string(),
        9 | 10 => format!("\tat com.example.checkout.Pool.take(Pool.java:{seq})"),
        13 | 29 => format!("WARN heap usage {}Mi of 512Mi", 300 + seq % 200),
        31 => format!("{{\"level\":\"error\",\"msg\":\"échec du paiement {seq}\"}}"),
        _ => format!(
            "2026-11-18T08:41:02.118Z INFO GET /api/v1/orders/{seq} 200 {}ms",
            seq % 90 + 3
        ),
    }
}

fn lines(range: std::ops::Range<u64>, pad: usize) -> Vec<LogLine> {
    range
        .map(|seq| {
            let mut text = text(seq);
            text.push_str(&" lorem-ipsum".repeat(pad));
            LogLine {
                seq,
                at: Some(1_794_991_266_000 + i64::try_from(seq).unwrap_or(0)),
                text,
                truncated: false,
                pod: None,
            }
        })
        .collect()
}

/// Times `run`, the best of `rounds` (the first warms the caches).
fn best(rounds: usize, mut run: impl FnMut()) -> Duration {
    (0..rounds)
        .map(|_| {
            let started = Instant::now();
            run();
            started.elapsed()
        })
        .min()
        .unwrap_or_default()
}

#[test]
#[ignore = "timing: run in a release build with --ignored --nocapture"]
fn the_log_buffer_stays_incremental_at_its_largest() {
    let pod = ObjectKey::namespaced(Kind::Pod, "checkout", "checkout-api-0");
    let app = target(&pod, "app", false);

    // 100 000 lines in batches of 500, the search and the Error filter kept on the way.
    let mut buffer = LogBuffer::default();
    buffer.set_view(LevelFilter::Error, "timeout");
    let started = Instant::now();
    for batch in 0..200_u64 {
        buffer.apply_lines(1, &app, lines(batch * 500 + 1..batch * 500 + 501, 0), 0);
    }
    let append = started.elapsed();
    let counts = buffer.counts();
    println!(
        "append 100 000 lines (levels, counts, filter and search lists): {:.1} ms, {:.2} µs a line; held {}, dropped {}, errors {}, warnings {}",
        millis(append),
        append.as_secs_f64() * 1e6 / 100_000.0,
        buffer.len(),
        buffer.dropped,
        counts.error,
        counts.warn
    );
    assert_eq!(buffer.len(), kd_api::detail::LOG_RING_MAX_LINES);
    assert!(append < Duration::from_millis(1_000), "{append:?}");

    let filter = best(5, || {
        buffer.set_view(LevelFilter::All, "timeout");
        buffer.set_view(LevelFilter::Error, "timeout");
    }) / 2;
    println!(
        "change of the level filter, 10 000 lines: {:.2} ms",
        millis(filter)
    );
    let ascii = best(5, || {
        buffer.set_view(LevelFilter::All, "timeou");
        buffer.set_view(LevelFilter::All, "timeout");
    }) / 2;
    let accents = best(5, || {
        buffer.set_view(LevelFilter::All, "éche");
        buffer.set_view(LevelFilter::All, "échec");
    }) / 2;
    println!(
        "a keystroke of the search, 10 000 short lines: ASCII {:.2} ms, non-ASCII {:.2} ms ({} matches)",
        millis(ascii),
        millis(accents),
        buffer.match_count()
    );
    let nav = best(5, || {
        let _ = buffer.nav_lines();
    });
    let window = best(5, || {
        let window = line_window(buffer.shown_count(), 120_000.0, 560.0, LINE_HEIGHT);
        let drawn = buffer.shown_lines(window.start, window.len).count();
        assert!(drawn > 0);
    });
    // With Wrap on, every render lays the shown lines out from their columns.
    let geometry = WrapGeometry::new(1_014.0, 7.418);
    let wrapped = best(5, || {
        let layout = buffer.row_layout(geometry);
        let window = layout.window(120_000.0, 560.0);
        let drawn = buffer.shown_lines(window.start, window.len).count();
        assert!(drawn > 0);
    });
    println!(
        "the matches the keys move through: {:.3} ms; the window drawn: {:.3} ms, with Wrap on {:.3} ms",
        millis(nav),
        millis(window),
        millis(wrapped)
    );
    assert!(filter < Duration::from_millis(30), "{filter:?}");
    assert!(ascii < Duration::from_millis(30), "{ascii:?}");
    assert!(accents < Duration::from_millis(30), "{accents:?}");
    assert!(window < Duration::from_millis(2), "{window:?}");
    assert!(wrapped < Duration::from_millis(2), "{wrapped:?}");

    // The 16 MB ring full of long lines (about 1.6 kB each).
    let mut long = LogBuffer::with_ring(LogRing::with_caps(
        kd_api::detail::LOG_RING_MAX_LINES,
        kd_api::detail::LOG_RING_MAX_BYTES,
    ));
    let started = Instant::now();
    for batch in 0..30_u64 {
        long.apply_lines(1, &app, lines(batch * 500 + 1..batch * 500 + 501, 130), 0);
    }
    let append = started.elapsed();
    let ascii = best(3, || {
        long.set_view(LevelFilter::All, "timeou");
        long.set_view(LevelFilter::All, "timeout");
    }) / 2;
    let accents = best(3, || {
        long.set_view(LevelFilter::All, "éche");
        long.set_view(LevelFilter::All, "échec");
    }) / 2;
    println!(
        "16 MB ring of long lines ({} lines, {} bytes; 15 000 appended in {:.1} ms): a keystroke of the search ASCII {:.1} ms, non-ASCII {:.1} ms",
        long.len(),
        long.lines.bytes(),
        millis(append),
        millis(ascii),
        millis(accents)
    );
    assert!(ascii < Duration::from_millis(100), "{ascii:?}");
    assert!(accents < Duration::from_millis(100), "{accents:?}");

    // The worst case of a non-ASCII search: every long line holds an accent, so none is
    // rejected as ASCII and each is compared character by character.
    let mut french = LogBuffer::with_ring(LogRing::with_caps(
        kd_api::detail::LOG_RING_MAX_LINES,
        kd_api::detail::LOG_RING_MAX_BYTES,
    ));
    for batch in 0..30_u64 {
        let mut batch_lines = lines(batch * 500 + 1..batch * 500 + 501, 0);
        for line in &mut batch_lines {
            line.text.push_str(&" requête refusée".repeat(100));
        }
        french.apply_lines(1, &app, batch_lines, 0);
    }
    let accents = best(3, || {
        french.set_view(LevelFilter::All, "éche");
        french.set_view(LevelFilter::All, "échec");
    }) / 2;
    println!(
        "16 MB ring where every line has an accent ({} lines): a non-ASCII keystroke {:.1} ms",
        french.len(),
        millis(accents)
    );
    assert!(accents < Duration::from_millis(250), "{accents:?}");
}
