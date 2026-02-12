//! Build script: compile vendored REBOUND C library via `cc`.

fn main() {
    let exclude = ["display.c", "glad.c", "server.c", "communication_mpi.c"];

    let mut build = cc::Build::new();
    build.include("vendor/rebound").opt_level(2).warnings(false);

    for entry in std::fs::read_dir("vendor/rebound").expect("vendor/rebound directory") {
        let entry = entry.expect("directory entry");
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "c") {
            let file_name = path.file_name().unwrap().to_str().unwrap();
            if !exclude.contains(&file_name) {
                build.file(&path);
            }
        }
    }

    build.compile("rebound");
    println!("cargo:rerun-if-changed=vendor/rebound/");
}
