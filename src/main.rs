use clap::Parser;
fn main() {
    if let Err(error) = dellctl::cli::run(dellctl::cli::Cli::parse()) {
        eprintln!("dellctl: {error:#}");
        std::process::exit(1);
    }
}
