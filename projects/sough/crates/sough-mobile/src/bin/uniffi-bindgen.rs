//! Writes the Kotlin bindings for `sough-mobile`: run with
//! `cargo run -p sough-mobile --features bindgen --bin uniffi-bindgen -- generate ...`.

fn main() {
    uniffi::uniffi_bindgen_main();
}
