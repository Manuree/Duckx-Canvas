fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("mcp")
        && !args.iter().any(|a| matches!(a.as_str(), "-h" | "--help"))
    {
        let result = duckx_cli::mcp::parse_mcp_args(&args[1..])
            .and_then(duckx_cli::mcp::run_mcp_stdio);
        if let Err(err) = result {
            eprintln!("error: {}", err.message);
            std::process::exit(err.exit_code());
        }
        return;
    }

    let wants_json = args.iter().any(|a| a == "--json");
    match duckx_cli::run_args_structured(&args) {
        Ok(output) => {
            if !output.is_empty() {
                println!("{output}");
            }
        }
        Err(err) => {
            if wants_json {
                let payload = serde_json::json!({
                    "ok": false,
                    "error": err,
                });
                eprintln!("{payload}");
            } else {
                eprintln!("error: {}", err.message);
            }
            std::process::exit(err.exit_code());
        }
    }
}
