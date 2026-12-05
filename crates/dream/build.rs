//! Rebuild when anything in `web/` changes, so the embedded assets stay
//! current (a directory path makes cargo scan every file under it).

fn main() {
    println!("cargo:rerun-if-changed=../../web");
}
