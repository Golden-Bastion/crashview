//! No Bevy needed. Try the whole capture -> next-launch flow on desktop:
//!
//!   cargo run --example std_only -- panic     # records a panic and dies
//!   cargo run --example std_only              # prints the report from the crash
//!   cargo run --example std_only              # runs fine now (report archived)

fn main() {
    let cfg = crashview::Config::new("crashview-demo", "0.0.0")
        .data_dir(std::env::temp_dir().join("crashview-demo"));

    if let Some(report) = crashview::init(cfg) {
        println!("PREVIOUS RUN CRASHED ({:?})\n", report.kind());
        println!("{}", report.text());
        println!("report file: {}", report.path().display());
        report.acknowledge().expect("archive report");
        return;
    }

    crashview::log_line("starting up");
    crashview::log_line("loading pretend assets");
    if std::env::args().any(|a| a == "panic") {
        panic!("demo panic: asset 'rogue.png' has the wrong size");
    }
    crashview::mark_healthy();
    println!("ran fine");
}
