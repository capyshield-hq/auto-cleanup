mod cli;

fn main() {
    if let Err(error) = cli::run() {
        eprintln!("capyclean: {error:#}");
        std::process::exit(1);
    }
}
