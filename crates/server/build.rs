// New files in the UI build must be re-embedded.
fn main() {
    println!("cargo:rerun-if-changed=../../web/build");
}
