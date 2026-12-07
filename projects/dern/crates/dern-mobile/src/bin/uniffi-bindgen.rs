//! Writes the Kotlin bindings for `dern-mobile`: run with
//! `cargo run -p dern-mobile --features bindgen --bin uniffi-bindgen -- generate ...`.

fn main() {
    uniffi::uniffi_bindgen_main();
}
