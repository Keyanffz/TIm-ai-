use std::process::ExitCode;

use tim_ai::error::{self, Stop};

#[tokio::main]
async fn main() -> ExitCode {
    match tim_ai::cli::main().await {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            if let Some(stop) = e.downcast_ref::<Stop>() {
                println!("{}", stop.message);
            } else {
                eprintln!("galat: {e:#}");
            }
            ExitCode::from(error::exit_code(&e))
        }
    }
}
