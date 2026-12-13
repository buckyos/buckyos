use log::error;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("check-feed") {
        std::process::exit(aicc::check_feed_command(&args[1..]));
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("create AICC runtime");
    if let Err(error) = runtime.block_on(aicc::run_service()) {
        error!("AICC service exited with error: {error:#}");
        std::process::exit(1);
    }
}
