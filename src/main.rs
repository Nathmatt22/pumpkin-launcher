use std::process::Command;

fn main() {
    let status = Command::new("/bin/bash")
        .arg("start.sh")
        .status()
        .expect("failed to start start.sh");
    std::process::exit(status.code().unwrap_or(1));
}
