//! Print the generated `schemas/document.schema.json` to stdout.
//!
//! Run `cargo run -p tutor-schema --example print_document_schema` and write
//! the output over `schemas/document.schema.json` whenever the instructional
//! document types change; `tests/document.rs` fails while the two drift apart.

fn main() {
    println!(
        "{}",
        serde_json::to_string_pretty(&tutor_schema::document_json_schema())
            .expect("generated schema serializes")
    );
}
