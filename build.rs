use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    // This resource file is self-contained. No external C preprocessor is needed.
    if env::args_os().len() > 1 {
        print!("{}", fs::read_to_string("resources.rc").unwrap());
        return;
    }
    println!("cargo:rerun-if-changed=resources.rc");
    println!("cargo:rerun-if-changed=res/ls-tools.ico");
    let dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let gnu = env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu");
    let dest = dir.join(if gnu { "app.o" } else { "app.res" });
    let status = if gnu {
        Command::new("windres")
            .args(["-c", "65001", "-J", "rc", "-O", "coff"])
            .arg(format!(
                "--preprocessor={}",
                env::current_exe().unwrap().display()
            ))
            .arg("resources.rc")
            .arg(&dest)
            .status()
    } else {
        Command::new("rc.exe")
            .args(["/nologo", "/c65001", "/fo"])
            .arg(&dest)
            .arg("resources.rc")
            .status()
    };
    match status {
        Ok(s) if s.success() => println!("cargo:rustc-link-arg={}", dest.display()),
        Ok(s) => panic!("Unable to compile Windows resources: {s}"),
        Err(e) => println!(
            "cargo:warning=Windows resource compiler unavailable ({e}), using default EXE icon"
        ),
    }
}
