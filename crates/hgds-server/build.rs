//! rust-embed puts the files of `web/dist` into the binary, but Cargo does not
//! see files that are added or removed there (a new build has new hashed names).
//! This makes Cargo build the crate again whenever the folder changes.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../web/dist");
}
