//! Manual check for the dynamic YouTube video-edge probe:
//! `cargo run -p manka-core --example video-probe`.

#[tokio::main]
async fn main() {
    let targets = manka_core::probe::youtube_video_targets(8).await;
    println!("targets: {targets:?}");
    if targets.is_empty() {
        println!("no rr*.googlevideo.com hosts found");
        return;
    }
    let results = manka_core::probe::check_sites(&targets, 1, 8, 4).await;
    for r in results {
        println!(
            "{} ok={}/{} status={:?} ms={} err={:?}",
            r.url, r.ok, r.total, r.status, r.avg_ms, r.error
        );
    }
}
