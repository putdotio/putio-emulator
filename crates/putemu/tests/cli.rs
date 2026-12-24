use std::process::{Command, Output};

fn putemu(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_putemu"))
        .args(args)
        .output()
        .expect("putemu should start")
}

#[test]
fn prints_its_version() {
    let output = putemu(&["--version"]);
    assert!(output.status.success());
    assert_eq!(output.stdout, b"putemu 0.0.0\n");
}

#[test]
fn refuses_commands_it_does_not_have() {
    let output = putemu(&["start"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
}
