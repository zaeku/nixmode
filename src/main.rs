use std::io::Read;
use std::process::ExitCode;

const USAGE: &str = "usage: nixmode types | nixmode exec  (program on stdin)";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["types"] => {
            print!("{}", nixmode::TYPES);
            ExitCode::SUCCESS
        }
        ["exec"] => {
            let mut code = String::new();
            if let Err(e) = std::io::stdin().read_to_string(&mut code) {
                eprintln!("nixmode: reading stdin: {e}");
                return ExitCode::FAILURE;
            }
            let limits = nixmode::Limits {
                cache: nixmode::Cache::from_env(),
                ..Default::default()
            };
            match nixmode::exec(&code, &limits) {
                Ok(json) => {
                    println!("{json}");
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("nixmode: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}
