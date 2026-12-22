//! CLI remains a console application so `--query`, `--sizes` and benchmarks can be piped.
//! Core starts the service with CREATE_NO_WINDOW (no idle console allocation).

fn main() -> anyhow::Result<()> {
    // Core starts it without a console: what it says goes to the log. Its commands print.
    if std::env::args().nth(1).is_none_or(|first| first == "--parent") {
        glaze_desktop::init_logging();
    }
    glaze_telemetry::init(glaze_telemetry::Process::Index);
    glaze_index::service::cli(std::env::args().skip(1).collect())
}
