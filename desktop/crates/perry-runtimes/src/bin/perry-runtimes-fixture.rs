//! A stand-in CLI for the process tests, the same program on Linux and Windows.
//!
//! Run as `<copy>` with `<copy>.fixture.json` beside it, it acts as a login-status CLI.
//! Otherwise its first argument names one behavior the tests need.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use perry_platform::child_process::{exit_zero_on_termination, ignore_termination, kill_group_leader};

fn write_marker(marker: &Path, text: &str) {
    let temporary = PathBuf::from(format!("{}.tmp", marker.display()));
    std::fs::write(&temporary, text).unwrap();
    std::fs::rename(&temporary, marker).unwrap();
}

fn sleep_seconds(seconds: f64) {
    std::thread::sleep(Duration::from_secs_f64(seconds));
}

fn zeros(out: &mut dyn Write, count: usize) {
    out.write_all(&vec![0u8; count]).unwrap();
}

fn login_cli(config: &serde_json::Value) -> ! {
    std::fs::write(config["marker"].as_str().unwrap(), "launched\n").unwrap();
    sleep_seconds(config["delaySeconds"].as_f64().unwrap_or(0.0));
    let stdout = config["stdout"].as_str().unwrap_or("");
    let stderr = config["stderr"].as_str().unwrap_or("");
    if !stdout.is_empty() {
        println!("{stdout}");
    }
    if !stderr.is_empty() {
        eprintln!("{stderr}");
    }
    if config["waitsForCancellation"].as_bool().unwrap_or(false) {
        exit_zero_on_termination();
        loop {
            sleep_seconds(0.01);
        }
    }
    std::process::exit(config["exitCode"].as_i64().unwrap_or(0) as i32)
}

fn main() {
    let me = std::env::current_exe().unwrap();
    let config = PathBuf::from(format!("{}.fixture.json", me.display()));
    if let Ok(data) = std::fs::read(&config) {
        login_cli(&serde_json::from_slice(&data).unwrap());
    }
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let argument = |index: usize| arguments[index].clone();
    match arguments.first().map(String::as_str) {
        Some("sleep") => sleep_seconds(argument(1).parse().unwrap()),
        Some("false") => std::process::exit(1),
        Some("hold") => {
            while !Path::new(&argument(1)).exists() {
                sleep_seconds(0.01);
            }
        }
        Some("trap-exit-zero-then-mark") => {
            exit_zero_on_termination();
            write_marker(Path::new(&argument(1)), &std::process::id().to_string());
            sleep_seconds(30.0);
        }
        Some("trap-exit-zero-and-loop") => {
            exit_zero_on_termination();
            loop {
                sleep_seconds(1.0);
            }
        }
        Some("orphan-output") => {
            #[expect(clippy::zombie_processes, reason = "the orphan must outlive this process and hold its stdout")]
            let _orphan = Command::new(&me).args(["hold", &argument(1)]).stdin(Stdio::null()).spawn().unwrap();
            print!("parent-finished");
            std::io::stdout().flush().unwrap();
        }
        Some("streams") => {
            let mut stdout = std::io::stdout().lock();
            zeros(&mut stdout, argument(1).parse().unwrap());
            stdout.write_all(argument(2).as_bytes()).unwrap();
            stdout.flush().unwrap();
            let mut stderr = std::io::stderr().lock();
            zeros(&mut stderr, argument(3).parse().unwrap());
            stderr.write_all(argument(4).as_bytes()).unwrap();
            stderr.flush().unwrap();
        }
        Some("invalid-utf8") => std::io::stdout().write_all(&[0xFF]).unwrap(),
        Some("pid-then-sleep") => {
            write_marker(Path::new(&argument(1)), &std::process::id().to_string());
            sleep_seconds(30.0);
        }
        Some("print-pid-and-group") => {
            let pid = std::process::id();
            let group = kill_group_leader(pid).unwrap().map_or_else(|| "none".to_owned(), |group| group.to_string());
            println!("{pid}\n{group}");
        }
        Some("spawn-descendant") => {
            let mut child = Command::new(&me)
                .args(["descendant", &argument(1), &std::process::id().to_string(), &argument(2)])
                .stdin(Stdio::null())
                .spawn()
                .unwrap();
            let _ = child.wait();
        }
        Some("descendant") => {
            if argument(3) == "1" {
                ignore_termination();
            }
            write_marker(Path::new(&argument(1)), &format!("{} {}", argument(2), std::process::id()));
            sleep_seconds(30.0);
        }
        other => panic!("unknown fixture command {other:?}"),
    }
}
