//! Prints the OpenAPI document this binary serves, so `server/openapi.json`
//! can be regenerated with:
//!
//! ```sh
//! cargo run -q -p mem2 --bin openapi > server/openapi.json
//! ```
//!
//! A test (`http::tests::the_committed_openapi_matches_the_generated_one`)
//! fails when the committed file and the generated document drift apart.

fn main() {
    let spec = mem2::http::openapi_spec();
    println!(
        "{}",
        serde_json::to_string_pretty(&spec).expect("the generated spec serialises")
    );
}
